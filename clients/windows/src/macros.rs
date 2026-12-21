//! Local voice-activated macro recording & replay (`~/.freefall/macros.json`).
//!
//! Records user commands deterministically and replays them with 0 API calls.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MacroStore {
    #[serde(default)]
    pub macros: BTreeMap<String, Vec<String>>,
}

pub fn macros_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("macros.json")
}

pub fn load_macros(path: &Path) -> MacroStore {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<MacroStore>(&s).ok())
        .unwrap_or_default()
}

pub fn save_macros(path: &Path, store: &MacroStore) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create macros dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write macros.json: {e}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroCommand {
    StartRecording(String),
    StopRecording,
    Run(String),
    Delete(String),
    List,
}

pub fn parse_macro_command(text: &str) -> Option<MacroCommand> {
    let mut s = text.trim().to_ascii_lowercase();
    for p in ["hey victor,", "hey victor ", "victor,", "victor ", "please "] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.trim_start().to_string();
        }
    }
    let s = s.trim_end_matches(['.', '!', '?']).trim();

    if matches!(s, "watch me do this" | "watch this" | "start watching") {
        return Some(MacroCommand::StartRecording("watched workflow".to_string()));
    }
    if let Some(name) = s
        .strip_prefix("start recording macro ")
        .or_else(|| s.strip_prefix("watch and learn "))
    {
        let k = name.trim();
        if !k.is_empty() {
            return Some(MacroCommand::StartRecording(k.to_string()));
        }
    }
    if matches!(s, "stop recording" | "stop recording macro" | "save macro" | "done watching" | "stop watching") {
        return Some(MacroCommand::StopRecording);
    }
    if let Some(name) = s.strip_prefix("run macro ").or_else(|| s.strip_prefix("play macro ")) {
        let k = name.trim();
        if !k.is_empty() {
            return Some(MacroCommand::Run(k.to_string()));
        }
    }
    if let Some(name) = s.strip_prefix("delete macro ") {
        let k = name.trim();
        if !k.is_empty() {
            return Some(MacroCommand::Delete(k.to_string()));
        }
    }
    if matches!(s, "list macros" | "show macros") {
        return Some(MacroCommand::List);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macro_lifecycle_commands() {
        assert_eq!(
            parse_macro_command("Victor, start recording macro coding setup"),
            Some(MacroCommand::StartRecording("coding setup".into()))
        );
        assert_eq!(parse_macro_command("stop recording"), Some(MacroCommand::StopRecording));
        assert_eq!(
            parse_macro_command("run macro coding setup"),
            Some(MacroCommand::Run("coding setup".into()))
        );
        assert_eq!(parse_macro_command("list macros"), Some(MacroCommand::List));
        assert_eq!(
            parse_macro_command("delete macro coding setup"),
            Some(MacroCommand::Delete("coding setup".into()))
        );
    }
}
