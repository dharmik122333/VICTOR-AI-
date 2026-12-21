//! Subtle UI sound design packs (`doom`, `arc`, `minimal`, `off`) using pure
//! Win32 `Beep` on a background thread (zero external dependencies, never blocks UI).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundPack {
    Doom,
    Arc,
    Minimal,
    Off,
}

impl SoundPack {
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "arc" | "cyber" => Self::Arc,
            "minimal" | "glass" => Self::Minimal,
            "off" | "mute" | "none" => Self::Off,
            _ => Self::Doom,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Doom => "doom",
            Self::Arc => "arc",
            Self::Minimal => "minimal",
            Self::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfxCue {
    Wake,
    Done,
    Warning,
    Undo,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn Beep(dw_freq: u32, dw_duration: u32) -> i32;
}

/// Play a subtle non-blocking chime for the active sound pack.
pub fn play(pack: SoundPack, cue: SfxCue) {
    if pack == SoundPack::Off {
        return;
    }
    #[cfg(windows)]
    {
        let tones: Vec<(u32, u32)> = match (pack, cue) {
            (SoundPack::Doom, SfxCue::Wake) => vec![(196, 45), (262, 55)],
            (SoundPack::Doom, SfxCue::Done) => vec![(220, 40), (330, 55)],
            (SoundPack::Doom, SfxCue::Warning) => vec![(165, 65), (147, 75)],
            (SoundPack::Doom, SfxCue::Undo) => vec![(294, 35), (220, 45)],
            (SoundPack::Arc, SfxCue::Wake) => vec![(660, 35), (880, 45)],
            (SoundPack::Arc, SfxCue::Done) => vec![(784, 35), (1046, 50)],
            (SoundPack::Arc, SfxCue::Warning) => vec![(440, 55), (370, 60)],
            (SoundPack::Arc, SfxCue::Undo) => vec![(740, 35), (554, 40)],
            (SoundPack::Minimal, SfxCue::Wake) => vec![(523, 30)],
            (SoundPack::Minimal, SfxCue::Done) => vec![(659, 32)],
            (SoundPack::Minimal, SfxCue::Warning) => vec![(349, 45)],
            (SoundPack::Minimal, SfxCue::Undo) => vec![(494, 30)],
            (SoundPack::Off, _) => Vec::new(),
        };
        if !tones.is_empty() {
            std::thread::spawn(move || {
                for (freq, ms) in tones {
                    unsafe {
                        let _ = Beep(freq, ms);
                    }
                }
            });
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (pack, cue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sound_packs() {
        assert_eq!(SoundPack::parse("doom"), SoundPack::Doom);
        assert_eq!(SoundPack::parse("arc"), SoundPack::Arc);
        assert_eq!(SoundPack::parse("minimal"), SoundPack::Minimal);
        assert_eq!(SoundPack::parse("off"), SoundPack::Off);
        assert_eq!(SoundPack::Arc.as_str(), "arc");
    }
}
