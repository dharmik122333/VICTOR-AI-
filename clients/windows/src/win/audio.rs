//! Windows WASAPI shared-mode microphone capture (`audio_in` @ 24 kHz mono
//! PCM16) and speaker playback (`voice_out`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use freefall_client_core::backend::Audio;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture, eConsole,
    eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::core::GUID;

use crate::audio::{CHUNK_BYTES, MicResampler, PlaybackBuffer};

const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

#[derive(Clone, Copy)]
enum RawFormat {
    F32,
    I16,
    I24,
    I32,
}

unsafe fn detect_format(pwfx: *const WAVEFORMATEX) -> Result<(RawFormat, u32, u16), String> {
    unsafe {
        let fmt = &*pwfx;
        let sample_rate = fmt.nSamplesPerSec;
        let channels = fmt.nChannels;
        let bits = fmt.wBitsPerSample;
        let sf = match fmt.wFormatTag as u32 {
            WAVE_FORMAT_PCM if bits == 16 => RawFormat::I16,
            WAVE_FORMAT_PCM if bits == 24 => RawFormat::I24,
            WAVE_FORMAT_PCM if bits == 32 => RawFormat::I32,
            tag if tag == WAVE_FORMAT_IEEE_FLOAT_TAG as u32 && bits == 32 => RawFormat::F32,
            tag if tag == WAVE_FORMAT_EXTENSIBLE_TAG as u32 => {
                let ext = &*(pwfx as *const WAVEFORMATEXTENSIBLE);
                let sub = ext.SubFormat;
                if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                    RawFormat::F32
                } else if sub == KSDATAFORMAT_SUBTYPE_PCM && bits == 16 {
                    RawFormat::I16
                } else if sub == KSDATAFORMAT_SUBTYPE_PCM && bits == 24 {
                    RawFormat::I24
                } else if sub == KSDATAFORMAT_SUBTYPE_PCM && bits == 32 {
                    RawFormat::I32
                } else {
                    return Err(format!("unsupported WASAPI extensible format: {bits} bits"));
                }
            }
            other => return Err(format!("unsupported WASAPI format tag {other} ({bits} bits)")),
        };
        Ok((sf, sample_rate, channels))
    }
}

static GLOBAL_MIC_LEVEL_BITS: AtomicU32 = AtomicU32::new(0);
static MAIN_VOICE_GATE_ENABLED: AtomicBool = AtomicBool::new(false);
static MAIN_VOICE_MIN_RMS_BITS: AtomicU32 = AtomicU32::new(0x3E61_47AE); // 0.22f32

/// Configure the lock-free real-time main-voice gate applied to Live mic PCM chunks.
pub fn set_main_voice_gate(enabled: bool, min_rms: f32) {
    MAIN_VOICE_GATE_ENABLED.store(enabled, Ordering::Relaxed);
    MAIN_VOICE_MIN_RMS_BITS.store(min_rms.clamp(0.05, 0.70).to_bits(), Ordering::Relaxed);
}

/// Latest lock-free WASAPI mic RMS amplitude (`0.0..=1.0`) for UI orb reactivity.
pub fn global_mic_level() -> f32 {
    f32::from_bits(GLOBAL_MIC_LEVEL_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

/// Compute normalized RMS (`0.0..=1.0`) and zero-crossing rate (`0.0..=1.0`)
/// of little-endian PCM16 mono bytes in a single zero-allocation pass.
pub fn chunk_rms_and_zcr_pcm16(pcm: &[u8]) -> (f32, f32) {
    let samples = pcm.len() / 2;
    if samples == 0 {
        return (0.0, 0.0);
    }
    let mut sum_sq = 0.0f64;
    let mut crossings = 0usize;
    let mut prev_pos: Option<bool> = None;
    for pair in pcm.chunks_exact(2) {
        let raw = i16::from_le_bytes([pair[0], pair[1]]);
        let s = raw as f64 / 32768.0;
        sum_sq += s * s;
        let pos = raw >= 0;
        if let Some(p) = prev_pos
            && p != pos
        {
            crossings += 1;
        }
        prev_pos = Some(pos);
    }
    let rms = (sum_sq / samples as f64).sqrt() as f32;
    let zcr = if samples > 1 {
        crossings as f32 / (samples - 1) as f32
    } else {
        0.0
    };
    (rms, zcr)
}

const GATE_HANG_CHUNKS: u8 = 8;

/// Filter captured PCM16 chunks using adaptive noise-floor + proximity RMS +
/// zero-crossing speech-band check + holdover hysteresis so background chatter,
/// fan hum, and sharp non-speech clicks are muted while your full sentence
/// streams without clipping trailing syllables.
pub fn apply_main_voice_gate(
    chunks: Vec<Vec<u8>>,
    enabled: bool,
    min_rms: f32,
    noise_floor: &mut f32,
    hang_chunks: &mut u8,
) -> Vec<Vec<u8>> {
    if !enabled {
        return chunks;
    }
    let effective_min = (min_rms * 0.45).max(0.02);
    chunks
        .into_iter()
        .map(|chunk| {
            let (rms, zcr) = chunk_rms_and_zcr_pcm16(&chunk);
            let thresh = effective_min.max(*noise_floor * 2.1);
            let speech_band = (0.015..=0.42).contains(&zcr);
            if rms >= thresh && (speech_band || rms >= thresh * 1.8) {
                *hang_chunks = GATE_HANG_CHUNKS;
                chunk
            } else if *hang_chunks > 0 {
                *hang_chunks = hang_chunks.saturating_sub(1);
                chunk
            } else {
                // Track quiet room noise floor slowly and mute background chatter.
                *noise_floor = (*noise_floor * 0.94 + rms * 0.06).clamp(0.004, 0.25);
                vec![0u8; chunk.len()]
            }
        })
        .collect()
}

pub struct WinAudio {
    mic_running: Arc<AtomicBool>,
    mic_level_bits: Arc<AtomicU32>,
    mic_resampler: Arc<Mutex<MicResampler>>,
    mic_error: Arc<Mutex<Option<String>>>,
    mic_thread: Option<JoinHandle<()>>,
    render_running: Arc<AtomicBool>,
    playback: Arc<Mutex<PlaybackBuffer>>,
    render_thread: Option<JoinHandle<()>>,
    gate_noise_floor: f32,
    gate_hang_chunks: u8,
}

impl Default for WinAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl WinAudio {
    pub fn new() -> Self {
        Self {
            mic_running: Arc::new(AtomicBool::new(false)),
            mic_level_bits: Arc::new(AtomicU32::new(0)),
            mic_resampler: Arc::new(Mutex::new(MicResampler::new(48_000, 1))),
            mic_error: Arc::new(Mutex::new(None)),
            mic_thread: None,
            render_running: Arc::new(AtomicBool::new(false)),
            playback: Arc::new(Mutex::new(PlaybackBuffer::default())),
            render_thread: None,
            gate_noise_floor: 0.015,
            gate_hang_chunks: 0,
        }
    }

    fn ensure_render_started(&mut self) {
        if self.render_thread.is_some() {
            return;
        }
        self.render_running.store(true, Ordering::SeqCst);
        let running = Arc::clone(&self.render_running);
        let playback = Arc::clone(&self.playback);
        if let Ok(h) = thread::Builder::new()
            .name("freefall-wasapi-out".into())
            .spawn(move || run_render_thread(running, playback))
        {
            self.render_thread = Some(h);
        }
    }
}

impl Audio for WinAudio {
    fn start_mic(&mut self) -> Result<(), String> {
        if self.mic_thread.is_some() {
            return Ok(());
        }
        if let Ok(mut err) = self.mic_error.lock() {
            *err = None;
        }
        self.mic_running.store(true, Ordering::SeqCst);
        let running = Arc::clone(&self.mic_running);
        let level_bits = Arc::clone(&self.mic_level_bits);
        let resampler = Arc::clone(&self.mic_resampler);
        let mic_error = Arc::clone(&self.mic_error);
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let handle = thread::Builder::new()
            .name("freefall-wasapi-in".into())
            .spawn(move || run_capture_thread(running, level_bits, resampler, mic_error, tx))
            .map_err(|e| format!("wasapi mic thread: {e}"))?;

        match rx.recv() {
            Ok(Ok(())) => {
                self.mic_thread = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err("wasapi mic thread failed before initialization".into())
            }
        }
    }

    fn stop_mic(&mut self) {
        self.mic_running.store(false, Ordering::SeqCst);
        if let Some(h) = self.mic_thread.take() {
            let _ = h.join();
        }
        if let Ok(mut r) = self.mic_resampler.lock() {
            r.flush();
        }
        self.mic_level_bits.store(0, Ordering::Relaxed);
        GLOBAL_MIC_LEVEL_BITS.store(0, Ordering::Relaxed);
    }

    fn drain_mic_pcm(&mut self) -> Vec<Vec<u8>> {
        let chunks = self
            .mic_resampler
            .lock()
            .map(|mut r| r.drain())
            .unwrap_or_default();
        let enabled = MAIN_VOICE_GATE_ENABLED.load(Ordering::Relaxed);
        let min_rms = f32::from_bits(MAIN_VOICE_MIN_RMS_BITS.load(Ordering::Relaxed));
        apply_main_voice_gate(
            chunks,
            enabled,
            min_rms,
            &mut self.gate_noise_floor,
            &mut self.gate_hang_chunks,
        )
    }

    fn mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level_bits.load(Ordering::Relaxed))
    }

    fn play_voice(&mut self, pcm24k: &[u8]) {
        self.ensure_render_started();
        if let Ok(mut pb) = self.playback.lock() {
            pb.push_pcm24k_le(pcm24k);
        }
    }

    fn flush_voice(&mut self) {
        if let Ok(mut pb) = self.playback.lock() {
            pb.flush();
        }
    }

    fn stop(&mut self) {
        self.stop_mic();
        self.flush_voice();
    }
}

impl Drop for WinAudio {
    fn drop(&mut self) {
        self.stop_mic();
        self.render_running.store(false, Ordering::SeqCst);
        if let Some(h) = self.render_thread.take() {
            let _ = h.join();
        }
    }
}

fn run_capture_thread(
    running: Arc<AtomicBool>,
    level_bits: Arc<AtomicU32>,
    resampler: Arc<Mutex<MicResampler>>,
    err_slot: Arc<Mutex<Option<String>>>,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let init = (|| -> Result<(IAudioClient, IAudioCaptureClient, RawFormat, u32, u16), String> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("MMDevEnum: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .map_err(|e| format!("no default microphone: {e}"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_INPROC_SERVER, None)
                .map_err(|e| format!("AudioClient activate: {e}"))?;
            let pwfx = client.GetMixFormat().map_err(|e| format!("GetMixFormat: {e}"))?;
            let fmt_res = detect_format(pwfx);
            let duration_100ns = 1_000_000i64; // 100 ms buffer
            let init_res = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, duration_100ns, 0, pwfx, None);
            CoTaskMemFree(Some(pwfx as *const _));
            init_res.map_err(|e| format!("AudioClient::Initialize: {e}"))?;
            let (sf, rate, ch) = fmt_res?;
            let cap: IAudioCaptureClient = client
                .GetService()
                .map_err(|e| format!("IAudioCaptureClient: {e}"))?;
            client.Start().map_err(|e| format!("AudioClient::Start: {e}"))?;
            Ok((client, cap, sf, rate, ch))
        })();

        let (client, cap, sf, _rate, ch) = match init {
            Ok((client, cap, sf, rate, ch)) => {
                if let Ok(mut r) = resampler.lock() {
                    *r = MicResampler::new(rate, ch);
                }
                let _ = ready.send(Ok(()));
                (client, cap, sf, rate, ch)
            }
            Err(e) => {
                if let Ok(mut slot) = err_slot.lock() {
                    *slot = Some(e.clone());
                }
                let _ = ready.send(Err(e));
                return;
            }
        };

        let mut f32_scratch: Vec<f32> = Vec::new();
        while running.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10));
            loop {
                let Ok(pkt_frames) = cap.GetNextPacketSize() else {
                    break;
                };
                if pkt_frames == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut frames_avail = 0u32;
                let mut flags = 0u32;
                if cap
                    .GetBuffer(&mut data_ptr, &mut frames_avail, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                let n = frames_avail as usize;
                let total = n * ch as usize;
                let silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();
                if let Ok(mut r) = resampler.lock() {
                    if silent {
                        f32_scratch.resize(total, 0.0);
                        f32_scratch[..total].fill(0.0);
                        r.push_f32(&f32_scratch[..total]);
                    } else {
                        match sf {
                            RawFormat::F32 => {
                                let slice = std::slice::from_raw_parts(data_ptr as *const f32, total);
                                r.push_f32(slice);
                            }
                            RawFormat::I16 => {
                                let slice = std::slice::from_raw_parts(data_ptr as *const i16, total);
                                r.push_i16(slice);
                            }
                            RawFormat::I24 => {
                                let raw = std::slice::from_raw_parts(data_ptr, total * 3);
                                f32_scratch.clear();
                                f32_scratch.reserve(total);
                                for chunk in raw.chunks_exact(3) {
                                    let v = ((chunk[0] as i32) << 8 | (chunk[1] as i32) << 16 | (chunk[2] as i32) << 24) >> 8;
                                    f32_scratch.push((v as f32) / 8_388_608.0);
                                }
                                r.push_f32(&f32_scratch);
                            }
                            RawFormat::I32 => {
                                let slice = std::slice::from_raw_parts(data_ptr as *const i32, total);
                                f32_scratch.clear();
                                f32_scratch.extend(slice.iter().map(|&v| (v as f32) / 2_147_483_648.0));
                                r.push_f32(&f32_scratch);
                            }
                        }
                    }
                    // Guard against unbounded queue if session stops polling.
                    while r.chunks.len() > 250 {
                        r.chunks.pop_front();
                    }
                    let bits = r.level().to_bits();
                    level_bits.store(bits, Ordering::Relaxed);
                    GLOBAL_MIC_LEVEL_BITS.store(bits, Ordering::Relaxed);
                }
                let _ = cap.ReleaseBuffer(frames_avail);
            }
        }
        let _ = client.Stop();
        let _ = CHUNK_BYTES;
    }
}

fn run_render_thread(running: Arc<AtomicBool>, playback: Arc<Mutex<PlaybackBuffer>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let init = (|| -> Result<(IAudioClient, IAudioRenderClient, u32, RawFormat, u32, u16), String> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("MMDevEnum: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("no speaker endpoint: {e}"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_INPROC_SERVER, None)
                .map_err(|e| format!("Render AudioClient: {e}"))?;
            let pwfx = client.GetMixFormat().map_err(|e| format!("GetMixFormat: {e}"))?;
            let fmt_res = detect_format(pwfx);
            let init_res = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, pwfx, None);
            CoTaskMemFree(Some(pwfx as *const _));
            init_res.map_err(|e| format!("Render Initialize: {e}"))?;
            let (sf, rate, ch) = fmt_res?;
            let buf_frames = client.GetBufferSize().map_err(|e| format!("GetBufferSize: {e}"))?;
            let render: IAudioRenderClient = client
                .GetService()
                .map_err(|e| format!("IAudioRenderClient: {e}"))?;
            client.Start().map_err(|e| format!("Render Start: {e}"))?;
            Ok((client, render, buf_frames, sf, rate, ch))
        })();

        let Ok((client, render, buf_frames, sf, rate, ch)) = init else {
            return;
        };

        let mut render_f32: Vec<f32> = Vec::new();
        while running.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10));
            let Ok(pad) = client.GetCurrentPadding() else {
                break;
            };
            let free = buf_frames.saturating_sub(pad);
            if free == 0 {
                continue;
            }
            let Ok(data_ptr) = render.GetBuffer(free) else {
                break;
            };
            let total_samples = free as usize * ch as usize;
            let played = if let Ok(mut pb) = playback.lock() {
                match sf {
                    RawFormat::F32 => {
                        let slice = std::slice::from_raw_parts_mut(data_ptr as *mut f32, total_samples);
                        pb.fill_render_f32(slice, rate, ch)
                    }
                    RawFormat::I16 => {
                        let slice = std::slice::from_raw_parts_mut(data_ptr as *mut i16, total_samples);
                        pb.fill_render_i16(slice, rate, ch)
                    }
                    RawFormat::I24 => {
                        render_f32.resize(total_samples, 0.0);
                        let p = pb.fill_render_f32(&mut render_f32, rate, ch);
                        let dst = std::slice::from_raw_parts_mut(data_ptr, total_samples * 3);
                        for (s, out) in render_f32.iter().zip(dst.chunks_exact_mut(3)) {
                            let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                            out[0] = (v & 0xFF) as u8;
                            out[1] = ((v >> 8) & 0xFF) as u8;
                            out[2] = ((v >> 16) & 0xFF) as u8;
                        }
                        p
                    }
                    RawFormat::I32 => {
                        render_f32.resize(total_samples, 0.0);
                        let p = pb.fill_render_f32(&mut render_f32, rate, ch);
                        let dst = std::slice::from_raw_parts_mut(data_ptr as *mut i32, total_samples);
                        for (s, out) in render_f32.iter().zip(dst.iter_mut()) {
                            *out = (s.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                        }
                        p
                    }
                }
            } else {
                0
            };
            let flags = if played == 0 {
                AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
            } else {
                0
            };
            let _ = render.ReleaseBuffer(free, flags);
        }
        let _ = client.Stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_chunk(amp: i16, samples: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(samples * 2);
        for _ in 0..samples {
            out.extend_from_slice(&amp.to_le_bytes());
        }
        out
    }

    #[test]
    fn main_voice_gate_mutes_chatter_and_keeps_holdover_tail() {
        let quiet = tone_chunk(400, 32); // ~0.012 RMS
        let loud = tone_chunk(9000, 32); // ~0.27 RMS
        let mut floor = 0.01;
        let mut hang = 0u8;

        // Quiet background chatter is muted to zeros.
        let out = apply_main_voice_gate(vec![quiet.clone()], true, 0.22, &mut floor, &mut hang);
        assert!(out[0].iter().all(|&b| b == 0));

        // Loud primary voice passes and opens holdover tail.
        let out = apply_main_voice_gate(vec![loud.clone(), quiet.clone()], true, 0.22, &mut floor, &mut hang);
        assert_eq!(out[0], loud);
        assert_eq!(out[1], quiet, "holdover tail prevents clipping trailing syllables");

        // Disabled mode passes every chunk unmodified.
        let out = apply_main_voice_gate(vec![quiet.clone()], false, 0.22, &mut floor, &mut hang);
        assert_eq!(out[0], quiet);
    }
}
