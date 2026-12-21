//! Multi-App Split-Screen "Focus Arena" state and phrase parser.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusCommand {
    Enter { label: String, minutes: u64 },
    Exit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusSession {
    pub label: String,
    pub saved_hwnd: isize,
    pub saved_rect: [i32; 4], // [x, y, w, h]
}

pub fn parse_focus_command(text: &str) -> Option<FocusCommand> {
    let mut s = text.trim().to_ascii_lowercase();
    for p in ["hey victor,", "hey victor ", "victor,", "victor ", "please "] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.trim_start().to_string();
        }
    }
    let s = s.trim_end_matches(['.', '!', '?']).trim();

    if matches!(s, "exit focus" | "stop focus" | "end focus" | "exit focus arena" | "leave focus") {
        return Some(FocusCommand::Exit);
    }
    if matches!(s, "focus arena" | "doom mode" | "focus mode" | "start focus") {
        return Some(FocusCommand::Enter {
            label: "Focus".into(),
            minutes: 25,
        });
    }
    if let Some(topic) = s.strip_prefix("focus arena for ") {
        let t = topic.trim();
        if !t.is_empty() {
            return Some(FocusCommand::Enter {
                label: t.to_string(),
                minutes: 25,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_focus_arena_enter_and_exit() {
        assert_eq!(
            parse_focus_command("Victor, focus arena for studying"),
            Some(FocusCommand::Enter {
                label: "studying".into(),
                minutes: 25
            })
        );
        assert_eq!(
            parse_focus_command("doom mode"),
            Some(FocusCommand::Enter {
                label: "Focus".into(),
                minutes: 25
            })
        );
        assert_eq!(parse_focus_command("exit focus"), Some(FocusCommand::Exit));
    }
}
