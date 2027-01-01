//! Context Reminders: persistent reminders triggered when a matching app or
//! document window becomes active (`~/.freefall/context_reminders.json`).
//!
//! Limitation note: document matching relies on the active window title
//! (e.g., `"notes.md - Notepad"`). Apps that omit the document name from their
//! title bar automatically fall back to `app_match` only.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextReminder {
    pub id: u32,
    /// Case-insensitive substring matched against the active app/exe or window title.
    pub app_match: String,
    /// Optional case-insensitive substring matched against the window title for document context.
    #[serde(default)]
    pub doc_match: Option<String>,
    /// Reminder message shown locally when activated.
    pub message: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ContextRemindersFile {
    #[serde(default = "default_next_id")]
    pub next_id: u32,
    #[serde(default)]
    pub reminders: Vec<ContextReminder>,
}

fn default_next_id() -> u32 {
    1
}

pub fn context_reminders_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("context_reminders.json")
}

pub fn load_context_reminders(path: &Path) -> ContextRemindersFile {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<ContextRemindersFile>(&s).ok())
        .unwrap_or_default()
}

pub fn save_context_reminders(path: &Path, file: &ContextRemindersFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create reminders dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write context_reminders.json: {e}"))
}

impl ContextRemindersFile {
    pub fn add(
        &mut self,
        app_match: &str,
        doc_match: Option<&str>,
        message: &str,
    ) -> Result<ContextReminder, String> {
        let app = app_match.trim().to_ascii_lowercase();
        let msg = message.trim();
        if app.is_empty() || app.len() > 80 {
            return Err("app match must be 1-80 characters".into());
        }
        if msg.is_empty() || msg.len() > 240 {
            return Err("reminder message must be 1-240 characters".into());
        }
        let doc = doc_match
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty() && d.len() <= 120);
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        let rem = ContextReminder {
            id,
            app_match: app,
            doc_match: doc,
            message: msg.to_string(),
            enabled: true,
        };
        self.reminders.push(rem.clone());
        Ok(rem)
    }

    pub fn set_enabled(&mut self, id: u32, enabled: bool) -> bool {
        if let Some(r) = self.reminders.iter_mut().find(|r| r.id == id) {
            r.enabled = enabled;
            true
        } else {
            false
        }
    }

    pub fn edit_message(&mut self, id: u32, message: &str) -> Result<bool, String> {
        let msg = message.trim();
        if msg.is_empty() || msg.len() > 240 {
            return Err("reminder message must be 1-240 characters".into());
        }
        if let Some(r) = self.reminders.iter_mut().find(|r| r.id == id) {
            r.message = msg.to_string();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn delete(&mut self, id: u32) -> bool {
        let before = self.reminders.len();
        self.reminders.retain(|r| r.id != id);
        self.reminders.len() != before
    }
}

/// Tracks active reminder IDs so each reminder fires only once per focus activation.
#[derive(Debug, Default)]
pub struct ContextWatcher {
    active_ids: BTreeSet<u32>,
}

impl ContextWatcher {
    /// Evaluate current foreground `app_name` (exe name) and `window_title`.
    /// Returns only the newly activated reminders (deduplicated while focus remains).
    pub fn on_focus(&mut self, app_name: &str, window_title: &str, store: &ContextRemindersFile) -> Vec<ContextReminder> {
        let app_low = app_name.trim().to_ascii_lowercase();
        let title_low = window_title.trim().to_ascii_lowercase();
        let mut current = BTreeSet::new();
        let mut fired = Vec::new();

        for r in &store.reminders {
            if !r.enabled {
                continue;
            }
            let app_hit = !r.app_match.is_empty()
                && (app_low.contains(&r.app_match) || title_low.contains(&r.app_match));
            if !app_hit {
                continue;
            }
            let doc_hit = match &r.doc_match {
                Some(doc) if !doc.is_empty() => title_low.contains(doc),
                _ => true,
            };
            if doc_hit {
                current.insert(r.id);
                if !self.active_ids.contains(&r.id) {
                    fired.push(r.clone());
                }
            }
        }
        self.active_ids = current;
        fired
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextReminderCommand {
    Add {
        app_match: String,
        doc_match: Option<String>,
        message: String,
    },
    Enable(u32),
    Disable(u32),
    Edit {
        id: u32,
        message: String,
    },
    Delete(u32),
    List,
}

fn strip_polite(text: &str) -> String {
    let mut s = text.trim().to_string();
    for p in ["hey victor,", "hey victor ", "victor,", "victor ", "please "] {
        if s.len() >= p.len() && s[..p.len()].eq_ignore_ascii_case(p) {
            s = s[p.len()..].trim_start().to_string();
        }
    }
    s.trim_end_matches(['.', '!', '?']).trim().to_string()
}

/// Parse context reminder commands:
/// - `remind when opening chrome: check pull requests`
/// - `remind when opening notepad / notes.md: review action items`
/// - `enable reminder 1` / `disable reminder 1`
/// - `edit reminder 1: new text`
/// - `delete reminder 1`
/// - `list reminders`
pub fn parse_context_reminder_command(text: &str) -> Option<ContextReminderCommand> {
    let s = strip_polite(text);
    let low = s.to_ascii_lowercase();
    if matches!(low.as_str(), "list reminders" | "show reminders" | "context reminders") {
        return Some(ContextReminderCommand::List);
    }
    for prefix in ["remind when opening ", "context reminder "] {
        if low.starts_with(prefix) {
            let rest = &s[prefix.len()..];
            let (target, msg) = rest.split_once(':')?;
            let (app, doc) = match target.split_once('/') {
                Some((a, d)) => (a.trim().to_string(), Some(d.trim().to_string())),
                None => (target.trim().to_string(), None),
            };
            if !app.is_empty() && !msg.trim().is_empty() {
                return Some(ContextReminderCommand::Add {
                    app_match: app,
                    doc_match: doc,
                    message: msg.trim().to_string(),
                });
            }
        }
    }
    if let Some(rest) = low.strip_prefix("enable reminder ")
        && let Ok(id) = rest.trim().parse::<u32>()
    {
        return Some(ContextReminderCommand::Enable(id));
    }
    if let Some(rest) = low.strip_prefix("disable reminder ")
        && let Ok(id) = rest.trim().parse::<u32>()
    {
        return Some(ContextReminderCommand::Disable(id));
    }
    if let Some(rest) = low
        .strip_prefix("delete reminder ")
        .or_else(|| low.strip_prefix("remove reminder "))
        && let Ok(id) = rest.trim().parse::<u32>()
    {
        return Some(ContextReminderCommand::Delete(id));
    }
    if low.starts_with("edit reminder ") {
        let rest = &s["edit reminder ".len()..];
        let (id_s, msg) = rest.split_once(':')?;
        if let Ok(id) = id_s.trim().parse::<u32>()
            && !msg.trim().is_empty()
        {
            return Some(ContextReminderCommand::Edit {
                id,
                message: msg.trim().to_string(),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_per_activation_and_supports_enable_edit_delete() {
        let mut store = ContextRemindersFile::default();
        let r = store.add("notepad", Some("notes.md"), "Check tasks").unwrap();
        let mut watcher = ContextWatcher::default();

        // First focus matches and fires once.
        assert_eq!(watcher.on_focus("notepad.exe", "notes.md - Notepad", &store).len(), 1);
        // Repeated poll while still active is deduplicated.
        assert!(watcher.on_focus("notepad.exe", "notes.md - Notepad", &store).is_empty());
        // Leaving clears active state.
        assert!(watcher.on_focus("chrome.exe", "Google Chrome", &store).is_empty());
        // Re-entering fires again.
        assert_eq!(watcher.on_focus("notepad.exe", "notes.md - Notepad", &store).len(), 1);

        // Disable stops firing.
        assert!(store.set_enabled(r.id, false));
        assert!(watcher.on_focus("chrome.exe", "Google Chrome", &store).is_empty());
        assert!(watcher.on_focus("notepad.exe", "notes.md - Notepad", &store).is_empty());

        assert!(store.edit_message(r.id, "Updated reminder").unwrap());
        assert!(store.delete(r.id));
        assert!(store.reminders.is_empty());
    }

    #[test]
    fn parses_context_reminder_commands() {
        assert_eq!(
            parse_context_reminder_command("remind when opening notepad / todo.txt: check deadlines"),
            Some(ContextReminderCommand::Add {
                app_match: "notepad".into(),
                doc_match: Some("todo.txt".into()),
                message: "check deadlines".into(),
            })
        );
        assert_eq!(
            parse_context_reminder_command("disable reminder 3"),
            Some(ContextReminderCommand::Disable(3))
        );
        assert_eq!(
            parse_context_reminder_command("edit reminder 3: call Alex"),
            Some(ContextReminderCommand::Edit {
                id: 3,
                message: "call Alex".into(),
            })
        );
        assert_eq!(parse_context_reminder_command("list reminders"), Some(ContextReminderCommand::List));
    }
}
