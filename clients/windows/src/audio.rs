//! Pure OS-neutral 24 kHz mono PCM16 resampling and buffering for Windows
//! WASAPI microphone capture (`audio_in`) and voice playback (`voice_out`).

use std::collections::VecDeque;

pub const TARGET_RATE: u32 = 24_000;
pub const CHUNK_FRAMES: usize = 960; // 40 ms at 24 kHz
pub const CHUNK_BYTES: usize = CHUNK_FRAMES * 2;
const MAX_PLAYBACK_SAMPLES: usize = (TARGET_RATE as usize) * 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    I16,
}

/// Converts device mix frames (channel 0) into 24 kHz mono PCM16 LE 40 ms packets.
#[derive(Debug)]
pub struct MicResampler {
    src_rate: u32,
    channels: usize,
    pos: f64,
    prev_sample: Option<f32>,
    pcm_bytes: Vec<u8>,
    pub chunks: VecDeque<Vec<u8>>,
    level: f32,
}

impl MicResampler {
    pub fn new(src_rate: u32, channels: u16) -> Self {
        Self {
            src_rate: src_rate.max(8_000),
            channels: (channels as usize).max(1),
            pos: 0.0,
            prev_sample: None,
            pcm_bytes: Vec::with_capacity(CHUNK_BYTES),
            chunks: VecDeque::new(),
            level: 0.0,
        }
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn push_f32(&mut self, interleaved: &[f32]) {
        let frames = interleaved.len() / self.channels;
        if frames == 0 {
            return;
        }
        let mut mono = Vec::with_capacity(frames);
        let mut sum_sq = 0.0f64;
        for f in 0..frames {
            let s = interleaved[f * self.channels].clamp(-1.0, 1.0);
            sum_sq += (s as f64) * (s as f64);
            mono.push(s);
        }
        let rms = (sum_sq / frames as f64).sqrt() as f32;
        self.level = (self.level * 0.6 + rms * 0.4).clamp(0.0, 1.0);

        let step = self.src_rate as f64 / TARGET_RATE as f64;
        if self.prev_sample.is_none() {
            self.prev_sample = Some(mono[0]);
        }

        // Linear interpolation over `[prev_sample, mono[0], mono[1], ...]`
        // where `prev_sample` sits at index -1.0 relative to `mono`.
        while self.pos < (frames as f64 - 1.0) {
            let s = if self.pos < 0.0 {
                let t = self.pos + 1.0;
                let a = self.prev_sample.unwrap_or(mono[0]);
                a + (mono[0] - a) * (t as f32)
            } else {
                let idx = self.pos.floor() as usize;
                let frac = (self.pos - idx as f64) as f32;
                let a = mono[idx];
                let b = mono.get(idx + 1).copied().unwrap_or(a);
                a + (b - a) * frac
            };
            let sample = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            self.pcm_bytes.extend_from_slice(&sample.to_le_bytes());
            if self.pcm_bytes.len() == CHUNK_BYTES {
                self.chunks
                    .push_back(std::mem::replace(&mut self.pcm_bytes, Vec::with_capacity(CHUNK_BYTES)));
            }
            self.pos += step;
        }
        self.pos -= frames as f64;
        self.prev_sample = mono.last().copied();
    }

    pub fn push_i16(&mut self, interleaved: &[i16]) {
        let f: Vec<f32> = interleaved.iter().map(|&s| s as f32 / 32768.0).collect();
        self.push_f32(&f);
    }

    pub fn flush(&mut self) {
        if !self.pcm_bytes.is_empty() {
            self.chunks
                .push_back(std::mem::replace(&mut self.pcm_bytes, Vec::with_capacity(CHUNK_BYTES)));
        }
        self.level = 0.0;
    }

    pub fn drain(&mut self) -> Vec<Vec<u8>> {
        self.chunks.drain(..).collect()
    }
}

/// Resampling playback buffer from 24 kHz mono PCM16 LE to arbitrary WASAPI render format.
#[derive(Debug, Default)]
pub struct PlaybackBuffer {
    samples: VecDeque<f32>,
    phase: f64,
    last: f32,
}

impl PlaybackBuffer {
    pub fn push_pcm24k_le(&mut self, pcm: &[u8]) {
        for pair in pcm.chunks_exact(2) {
            let v = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
            if self.samples.len() >= MAX_PLAYBACK_SAMPLES {
                self.samples.pop_front();
            }
            self.samples.push_back(v);
        }
    }

    pub fn flush(&mut self) {
        self.samples.clear();
        self.phase = 0.0;
        self.last = 0.0;
    }

    pub fn fill_render_f32(&mut self, out: &mut [f32], dst_rate: u32, dst_channels: u16) -> usize {
        let ch = (dst_channels as usize).max(1);
        let frames = out.len() / ch;
        let step = TARGET_RATE as f64 / dst_rate.max(8_000) as f64;
        let mut played_frames = 0usize;

        for f in 0..frames {
            if self.samples.is_empty() {
                for c in 0..ch {
                    out[f * ch + c] = 0.0;
                }
                self.phase = 0.0;
                continue;
            }
            while self.phase >= 1.0 && !self.samples.is_empty() {
                self.last = self.samples.pop_front().unwrap_or(0.0);
                self.phase -= 1.0;
            }
            let sample = if let Some(&next) = self.samples.front() {
                self.last + (next - self.last) * (self.phase as f32)
            } else {
                self.last
            };
            for c in 0..ch {
                out[f * ch + c] = sample;
            }
            self.phase += step;
            played_frames += 1;
        }
        played_frames
    }

    pub fn fill_render_i16(&mut self, out: &mut [i16], dst_rate: u32, dst_channels: u16) -> usize {
        let mut tmp = vec![0.0f32; out.len()];
        let played = self.fill_render_f32(&mut tmp, dst_rate, dst_channels);
        for (dst, src) in out.iter_mut().zip(tmp.iter()) {
            *dst = (src.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        }
        played
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsamples_48khz_stereo_to_24khz_mono_chunks() {
        let mut r = MicResampler::new(48_000, 2);
        // 48 kHz stereo for 80 ms = 3840 frames = 7680 samples -> ~1920 mono frames at 24 kHz (2 chunks of 960)
        let mut buf = Vec::with_capacity(3840 * 2);
        for i in 0..3840 {
            let left = ((i as f32) * 0.05).sin() * 0.5;
            buf.push(left);
            buf.push(-left); // channel 1 ignored
        }
        r.push_f32(&buf);
        r.flush();
        let chunks = r.drain();
        assert!(!chunks.is_empty());
        assert_eq!(chunks[0].len(), CHUNK_BYTES);
        assert!(r.level() >= 0.0);
    }

    #[test]
    fn playback_buffer_upsamples_and_flushes() {
        let mut pb = PlaybackBuffer::default();
        let mut pcm = Vec::new();
        for i in 0..480 {
            let s = ((i as f32 * 0.1).sin() * 16000.0) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        pb.push_pcm24k_le(&pcm);
        let mut out = vec![0.0f32; 960 * 2]; // 20 ms @ 48 kHz stereo
        let filled = pb.fill_render_f32(&mut out, 48_000, 2);
        assert!(filled > 400);
        assert!((out[0] - out[1]).abs() < 1e-6);
        pb.flush();
        let mut empty = vec![1.0f32; 64];
        assert_eq!(pb.fill_render_f32(&mut empty, 48_000, 2), 0);
        assert!(empty.iter().all(|&s| s == 0.0));
    }
}
