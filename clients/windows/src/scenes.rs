//! Workspace Scenes: named, persisted app launches, window rectangles, and
//! optional audio settings (`~/.freefall/scenes.json`).
//!
//! Pure OS-neutral module so validation, CRUD, persistence, and voice/text
//! command parsing are unit-tested on any OS.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SceneWindowRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl SceneWindowRect {
    pub fn validated(&self) -> Result<Self, String> {
        if self.w < 120 || self.h < 80 || self.w > 16_384 || self.h > 16_384 {
            return Err("invalid window dimensions (width >= 120, height >= 80)".into());
        }
        Ok(self.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SceneApp {
    /// Executable name, alias, Store app display name, or http(s) URL.
    pub target: String,
    /// Optional window title/exe substring used to locate the window for placement.
    #[serde(default)]
    pub window_match: Option<String>,
    /// Optional window rectangle to apply best-effort after launch.
    #[serde(default)]
    pub rect: Option<SceneWindowRect>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SceneAudioSetting {
    Mute,
    Unmute,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WorkspaceScene {
    pub name: String,
    #[serde(default)]
    pub apps: Vec<SceneApp>,
    /// Optional audio change. `None` leaves the user's current audio untouched.
    #[serde(default)]
    pub audio: Option<SceneAudioSetting>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ScenesFile {
    #[serde(default)]
    pub scenes: BTreeMap<String, WorkspaceScene>,
}

pub fn scenes_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("scenes.json")
}

pub fn normalize_scene_name(name: &str) -> Result<String, String> {
    let clean = name.trim().to_ascii_lowercase();
    if clean.is_empty() || clean.len() > 48 {
        return Err("scene name must be 1-48 characters".into());
    }
    if clean.chars().any(char::is_control) {
        return Err("scene name contains invalid control characters".into());
    }
    Ok(clean)
}

pub fn validate_scene_target(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > 240 || t.chars().any(char::is_control) {
        return Err("invalid scene app target".into());
    }
    let low = t.to_ascii_lowercase();
    for blocked in ["javascript:", "vbscript:", "data:", "cmd:", "powershell:", "ms-msdt:"] {
        if low.starts_with(blocked) {
            return Err(format!("blocked unsafe target scheme: {blocked}"));
        }
    }
    Ok(t.to_string())
}

pub fn load_scenes(path: &Path) -> ScenesFile {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<ScenesFile>(&s).ok())
        .unwrap_or_default()
}

pub fn save_scenes(path: &Path, file: &ScenesFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create scenes dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write scenes.json: {e}"))
}

impl ScenesFile {
    pub fn upsert(&mut self, mut scene: WorkspaceScene) -> Result<String, String> {
        let key = normalize_scene_name(&scene.name)?;
        scene.name = key.clone();
        if scene.apps.is_empty() && scene.audio.is_none() {
            return Err("scene must specify at least one app or an audio setting".into());
        }
        let mut validated_apps = Vec::with_capacity(scene.apps.len());
        for app in scene.apps {
            let target = validate_scene_target(&app.target)?;
            let rect = match app.rect {
                Some(r) => Some(r.validated()?),
                None => None,
            };
            validated_apps.push(SceneApp {
                target,
                window_match: app.window_match.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()),
                rect,
            });
        }
        scene.apps = validated_apps;
        self.scenes.insert(key.clone(), scene);
        Ok(key)
    }

    pub fn delete(&mut self, name: &str) -> Result<bool, String> {
        let key = normalize_scene_name(name)?;
        Ok(self.scenes.remove(&key).is_some())
    }

    pub fn get(&self, name: &str) -> Option<&WorkspaceScene> {
        let key = normalize_scene_name(name).ok()?;
        self.scenes.get(&key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneCommand {
    Create {
        name: String,
        apps: Vec<String>,
        audio: Option<SceneAudioSetting>,
    },
    Edit {
        name: String,
        apps: Vec<String>,
        audio: Option<SceneAudioSetting>,
    },
    Delete(String),
    List,
    Restore(String),
}

fn parse_scene_spec(raw: &str) -> (Vec<String>, Option<SceneAudioSetting>) {
    let mut apps = Vec::new();
    let mut audio = None;
    for part in raw.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        match p.to_ascii_lowercase().as_str() {
            "mute" | "audio:mute" => audio = Some(SceneAudioSetting::Mute),
            "unmute" | "audio:unmute" => audio = Some(SceneAudioSetting::Unmute),
            _ => apps.push(p.to_string()),
        }
    }
    (apps, audio)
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

/// Parse scene commands:
/// - `create scene coding: code, chrome, mute`
/// - `edit scene coding: code, terminal`
/// - `delete scene coding`
/// - `list scenes`
/// - `restore scene coding` / `load scene coding` / `start scene coding`
pub fn parse_scene_command(text: &str) -> Option<SceneCommand> {
    let s = strip_polite(text);
    let low = s.to_ascii_lowercase();
    if matches!(low.as_str(), "list scenes" | "show scenes" | "scenes") {
        return Some(SceneCommand::List);
    }
    for prefix in ["create scene ", "save scene "] {
        if low.starts_with(prefix) {
            let rest = &s[prefix.len()..];
            let (name, spec) = rest.split_once(':')?;
            let (apps, audio) = parse_scene_spec(spec);
            return Some(SceneCommand::Create {
                name: name.trim().to_string(),
                apps,
                audio,
            });
        }
    }
    for prefix in ["edit scene ", "update scene "] {
        if low.starts_with(prefix) {
            let rest = &s[prefix.len()..];
            let (name, spec) = rest.split_once(':')?;
            let (apps, audio) = parse_scene_spec(spec);
            return Some(SceneCommand::Edit {
                name: name.trim().to_string(),
                apps,
                audio,
            });
        }
    }
    if low.starts_with("delete scene ") || low.starts_with("remove scene ") {
        let name = s["delete scene ".len()..].trim();
        if !name.is_empty() {
            return Some(SceneCommand::Delete(name.to_string()));
        }
    }
    for prefix in ["restore scene ", "load scene ", "start scene ", "switch to scene "] {
        if low.starts_with(prefix) {
            let name = s[prefix.len()..].trim();
            if !name.is_empty() {
                return Some(SceneCommand::Restore(name.to_string()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_validation_and_persistence_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("victor-scenes-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let path = scenes_path(&tmp);

        let mut file = ScenesFile::default();
        assert!(file
            .upsert(WorkspaceScene {
                name: "empty".into(),
                apps: vec![],
                audio: None,
            })
            .is_err());
        assert!(file
            .upsert(WorkspaceScene {
                name: "bad".into(),
                apps: vec![SceneApp {
                    target: "powershell:whoami".into(),
                    window_match: None,
                    rect: None,
                }],
                audio: None,
            })
            .is_err());

        let key = file
            .upsert(WorkspaceScene {
                name: "Coding".into(),
                apps: vec![SceneApp {
                    target: "code".into(),
                    window_match: Some("Visual Studio Code".into()),
                    rect: Some(SceneWindowRect {
                        x: 0,
                        y: 0,
                        w: 1200,
                        h: 800,
                    }),
                }],
                audio: Some(SceneAudioSetting::Mute),
            })
            .unwrap();
        assert_eq!(key, "coding");
        save_scenes(&path, &file).unwrap();

        let loaded = load_scenes(&path);
        assert_eq!(loaded.get("coding").unwrap().audio, Some(SceneAudioSetting::Mute));
        assert_eq!(loaded.get("coding").unwrap().apps.len(), 1);

        let mut edited = loaded;
        assert!(edited.delete("coding").unwrap());
        assert!(edited.get("coding").is_none());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_scene_commands() {
        assert_eq!(
            parse_scene_command("Victor, create scene coding: code, chrome, mute"),
            Some(SceneCommand::Create {
                name: "coding".into(),
                apps: vec!["code".into(), "chrome".into()],
                audio: Some(SceneAudioSetting::Mute),
            })
        );
        assert_eq!(
            parse_scene_command("edit scene coding: code, terminal"),
            Some(SceneCommand::Edit {
                name: "coding".into(),
                apps: vec!["code".into(), "terminal".into()],
                audio: None,
            })
        );
        assert_eq!(
            parse_scene_command("restore scene coding"),
            Some(SceneCommand::Restore("coding".into()))
        );
        assert_eq!(
            parse_scene_command("delete scene coding"),
            Some(SceneCommand::Delete("coding".into()))
        );
        assert_eq!(parse_scene_command("list scenes"), Some(SceneCommand::List));
    }
}
