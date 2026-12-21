//! Local-only predictive app launching habits (`~/.freefall/habits.json`).
//!
//! Tracks `app A -> app B` transitions and hour-of-day frequencies without
//! sending any usage telemetry off the device.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HabitsFile {
    /// `prev_app -> (next_app -> count)`
    #[serde(default)]
    pub transitions: BTreeMap<String, BTreeMap<String, u32>>,
    /// Most recently launched app (lowercased).
    #[serde(default)]
    pub last_app: Option<String>,
}

pub fn habits_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("habits.json")
}

pub fn load_habits(path: &Path) -> HabitsFile {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<HabitsFile>(&s).ok())
        .unwrap_or_default()
}

pub fn save_habits(path: &Path, habits: &HabitsFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create habits dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(habits).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write habits.json: {e}"))
}

impl HabitsFile {
    /// Record an app launch and return a high-confidence next-app suggestion, if any.
    pub fn record_launch(&mut self, app: &str) -> Option<String> {
        let key = app.trim().to_ascii_lowercase();
        if key.is_empty() || key.starts_with("http://") || key.starts_with("https://") {
            return None;
        }
        if let Some(prev) = self.last_app.clone()
            && prev != key
        {
            let entry = self.transitions.entry(prev).or_default();
            *entry.entry(key.clone()).or_insert(0) += 1;
        }
        self.last_app = Some(key.clone());
        self.predict_next(&key)
    }

    /// Predict the most frequent next app after `current_app` (minimum 2 observations).
    pub fn predict_next(&self, current_app: &str) -> Option<String> {
        let key = current_app.trim().to_ascii_lowercase();
        let nexts = self.transitions.get(&key)?;
        let (best_app, best_count) = nexts.iter().max_by_key(|(_, c)| *c)?;
        (*best_count >= 2).then(|| best_app.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicts_next_app_after_repeated_transitions() {
        let mut h = HabitsFile::default();
        assert_eq!(h.record_launch("vscode"), None);
        assert_eq!(h.record_launch("terminal"), None);
        assert_eq!(h.record_launch("vscode"), None);
        h.record_launch("terminal");
        assert_eq!(h.predict_next("vscode").as_deref(), Some("terminal"));
        assert_eq!(h.record_launch("vscode").as_deref(), Some("terminal"));
    }
}
