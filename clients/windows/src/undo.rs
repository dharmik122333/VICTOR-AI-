//! Local "Time Machine" Action Undo ring buffer.
//!
//! Records reversible actions (window moves, focus arena, tab closes, clipboard
//! changes) so `"undo that"` restores the previous state locally with 0 API calls.

use std::collections::VecDeque;

const MAX_UNDO: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    WindowRect {
        hwnd_raw: isize,
        left: i32,
        top: i32,
        width: i32,
        height: i32,
    },
    TabClosed,
    ClipboardText(String),
    FocusExit {
        hwnd_raw: isize,
        left: i32,
        top: i32,
        width: i32,
        height: i32,
    },
}

#[derive(Debug, Default)]
pub struct UndoStack {
    entries: VecDeque<UndoAction>,
}

impl UndoStack {
    pub fn push(&mut self, action: UndoAction) {
        if self.entries.len() >= MAX_UNDO {
            self.entries.pop_front();
        }
        self.entries.push_back(action);
    }

    pub fn pop(&mut self) -> Option<UndoAction> {
        self.entries.pop_back()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub fn is_undo_command(text: &str) -> bool {
    let mut s = text.trim().to_ascii_lowercase();
    for p in ["hey victor,", "hey victor ", "victor,", "victor ", "please "] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.trim_start().to_string();
        }
    }
    let s = s.trim_end_matches(['.', '!', '?']).trim();
    matches!(s, "undo" | "undo that" | "undo last" | "undo last action" | "revert that")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_caps_and_pops_in_lifo_order() {
        let mut stack = UndoStack::default();
        assert!(stack.is_empty());
        for i in 0..35 {
            stack.push(UndoAction::ClipboardText(format!("clip-{i}")));
        }
        assert_eq!(stack.len(), MAX_UNDO);
        assert_eq!(stack.pop(), Some(UndoAction::ClipboardText("clip-34".into())));
        assert!(is_undo_command("Victor, undo that!"));
        assert!(is_undo_command("undo last action"));
        assert!(!is_undo_command("open chrome"));
    }
}
