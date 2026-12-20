//! Local user memory & one-phrase routines engine (`~/.freefall/memory.json`).
//!
//! Pure OS-neutral module so it is unit-tested on any OS. Runs in <1 ms with
//! zero AI calls before requests ever touch the brain WebSocket.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoutineStep {
    OpenApp { name: String },
    OpenUrl { url: String },
    KeyChord { keys: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryFile {
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub routines: BTreeMap<String, Vec<RoutineStep>>,
}

impl Default for MemoryFile {
    fn default() -> Self {
        let mut aliases = BTreeMap::new();
        aliases.insert("my editor".into(), "code".into());
        aliases.insert("browser".into(), "chrome".into());
        aliases.insert("docs".into(), "https://github.com/dharmik122333/VICTOR-AI-".into());

        let mut routines = BTreeMap::new();
        routines.insert(
            "coding mode".into(),
            vec![
                RoutineStep::OpenApp { name: "code".into() },
                RoutineStep::OpenUrl {
                    url: "https://github.com".into(),
                },
                RoutineStep::KeyChord {
                    keys: "win+right".into(),
                },
            ],
        );
        routines.insert(
            "study mode".into(),
            vec![
                RoutineStep::OpenUrl {
                    url: "https://www.youtube.com/results?search_query=lofi+beats".into(),
                },
                RoutineStep::KeyChord { keys: "win+up".into() },
            ],
        );
        routines.insert(
            "desktop clean".into(),
            vec![RoutineStep::KeyChord { keys: "win+d".into() }],
        );
        routines.insert(
            "take screenshot".into(),
            vec![RoutineStep::KeyChord {
                keys: "win+shift+s".into(),
            }],
        );
        Self { aliases, routines }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryAction {
    RunSteps { label: String, steps: Vec<RoutineStep> },
    Saved { alias: String, target: String },
    Removed { alias: String },
}

pub fn memory_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("memory.json")
}

pub fn load_or_init_memory(path: &Path) -> MemoryFile {
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(parsed) = serde_json::from_str::<MemoryFile>(&raw)
    {
        return parsed;
    }
    let def = MemoryFile::default();
    let _ = save_memory(path, &def);
    def
}

pub fn save_memory(path: &Path, mem: &MemoryFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create memory dir: {e}"))?;
    }
    let text = serde_json::to_string_pretty(mem).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("write memory.json: {e}"))
}

fn normalize_phrase(text: &str) -> String {
    let mut s = text.trim().to_ascii_lowercase();
    for prefix in ["hey victor,", "hey victor ", "victor,", "victor ", "please "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start().to_string();
        }
    }
    s.trim_end_matches(['.', '!', '?']).trim().to_string()
}

fn target_to_step(target: &str) -> RoutineStep {
    let t = target.trim();
    if t.starts_with("http://") || t.starts_with("https://") {
        RoutineStep::OpenUrl { url: t.to_string() }
    } else {
        RoutineStep::OpenApp { name: t.to_string() }
    }
}

/// Match inline memory commands (`remember X is Y`, `forget X`, `open <alias>`)
/// or saved one-phrase routines (`coding mode`, `study mode`, etc.).
pub fn handle_memory_command(text: &str, mem: &mut MemoryFile) -> Option<MemoryAction> {
    let norm = normalize_phrase(text);
    if norm.is_empty() {
        return None;
    }

    if let Some(rest) = norm.strip_prefix("remember ") {
        if let Some((alias, target)) = rest.split_once(" is ") {
            let k = alias.trim().to_string();
            let v = target.trim().to_string();
            if !k.is_empty() && !v.is_empty() && k.len() <= 48 && v.len() <= 240 {
                // Keep original target casing for URLs/paths by slicing from trimmed input if possible.
                let orig_target = text
                    .split_once(" is ")
                    .or_else(|| text.split_once(" IS "))
                    .map(|(_, rhs)| rhs.trim().trim_end_matches(['.', '!']).to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(v);
                mem.aliases.insert(k.clone(), orig_target.clone());
                return Some(MemoryAction::Saved {
                    alias: k,
                    target: orig_target,
                });
            }
        }
        return None;
    }

    if let Some(alias) = norm.strip_prefix("forget ") {
        let k = alias.trim();
        if mem.aliases.remove(k).is_some() {
            return Some(MemoryAction::Removed { alias: k.to_string() });
        }
        return None;
    }

    if let Some(steps) = mem.routines.get(&norm) {
        return Some(MemoryAction::RunSteps {
            label: norm,
            steps: steps.clone(),
        });
    }

    if let Some(rest) = norm.strip_prefix("open ") {
        let key = rest.trim();
        if let Some(target) = mem.aliases.get(key) {
            return Some(MemoryAction::RunSteps {
                label: format!("open {key}"),
                steps: vec![target_to_step(target)],
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remember_open_routine_and_forget_work_locally() {
        let mut mem = MemoryFile::default();
        assert_eq!(
            handle_memory_command("Hey Victor, remember my site is https://example.com", &mut mem),
            Some(MemoryAction::Saved {
                alias: "my site".into(),
                target: "https://example.com".into()
            })
        );
        assert_eq!(
            handle_memory_command("open my site", &mut mem),
            Some(MemoryAction::RunSteps {
                label: "open my site".into(),
                steps: vec![RoutineStep::OpenUrl {
                    url: "https://example.com".into()
                }]
            })
        );
        let coding = handle_memory_command("coding mode", &mut mem).unwrap();
        assert!(matches!(coding, MemoryAction::RunSteps { label, .. } if label == "coding mode"));
        assert_eq!(
            handle_memory_command("forget my site", &mut mem),
            Some(MemoryAction::Removed {
                alias: "my site".into()
            })
        );
        assert_eq!(handle_memory_command("open my site", &mut mem), None);
    }
}
