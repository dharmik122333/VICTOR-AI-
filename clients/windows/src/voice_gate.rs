//! Main-voice isolation gate: adaptive noise-floor + proximity RMS gate +
//! local voiceprint calibration (`~/.freefall/voiceprint.json`).
//!
//! Pure OS-neutral module so all gating logic is unit-tested on any OS.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoiceProfile {
    /// Minimum RMS amplitude (0.0..1.0) required to pass as the primary speaker.
    pub min_rms: f32,
    /// Calibrated average speaking RMS of the main user.
    pub calibrated_rms: f32,
    /// Multiplier above the rolling background noise floor.
    pub snr_ratio: f32,
    /// Whether main-voice gating is enabled.
    pub enabled: bool,
}

impl Default for VoiceProfile {
    fn default() -> Self {
        Self {
            min_rms: 0.22,
            calibrated_rms: 0.35,
            snr_ratio: 2.2,
            enabled: true,
        }
    }
}

pub fn voiceprint_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("voiceprint.json")
}

pub fn load_voice_profile(path: &Path) -> VoiceProfile {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<VoiceProfile>(&s).ok())
        .unwrap_or_default()
}

pub fn save_voice_profile(path: &Path, profile: &VoiceProfile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create voiceprint dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(profile).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write voiceprint.json: {e}"))
}

/// Rolling adaptive noise-floor tracker that rejects quiet background chatter.
#[derive(Debug, Clone)]
pub struct VoiceGate {
    pub profile: VoiceProfile,
    pub noise_floor: f32,
}

impl VoiceGate {
    pub fn new(profile: VoiceProfile) -> Self {
        Self {
            profile,
            noise_floor: 0.04,
        }
    }

    /// Returns `true` if `level` passes as primary-speaker speech.
    /// Quiet frames slowly update the rolling ambient noise floor.
    pub fn accept(&mut self, level: f32) -> bool {
        let lvl = level.clamp(0.0, 1.0);
        if !self.profile.enabled {
            return lvl >= 0.12;
        }
        let adaptive_thresh = (self.noise_floor * self.profile.snr_ratio).max(self.profile.min_rms);
        if lvl >= adaptive_thresh {
            return true;
        }
        // Slow exponential moving average of ambient room noise.
        self.noise_floor = (self.noise_floor * 0.92 + lvl * 0.08).clamp(0.01, 0.35);
        false
    }

    /// Calibrate the profile from a short burst of the user's speaking RMS samples.
    pub fn calibrate(&mut self, peak_rms: f32) {
        let p = peak_rms.clamp(0.10, 0.95);
        self.profile.calibrated_rms = p;
        self.profile.min_rms = (p * 0.58).clamp(0.14, 0.45);
        self.profile.enabled = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_background_chatter_and_accepts_primary_voice() {
        let mut gate = VoiceGate::new(VoiceProfile::default());
        assert!(!gate.accept(0.08));
        assert!(!gate.accept(0.15));
        assert!(gate.accept(0.32));

        gate.calibrate(0.50);
        assert!(!gate.accept(0.20));
        assert!(gate.accept(0.45));

        gate.profile.enabled = false;
        assert!(gate.accept(0.15));
    }
}
