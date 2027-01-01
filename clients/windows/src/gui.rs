//! Pure OS-neutral state, 0.5 s confirm-pill grace timer, settings/config
//! persistence, history store, and `SessionUi` bridge for the Windows GUI.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freefall_client_core::backend::SessionUi;
use freefall_client_core::protocol::{
    ConfirmReply, ConfirmRequest, ErrorEvent, LabelUpdated, LiveActivity, LiveState, LiveTranscript, Mode, SafetyEvent,
    SessionCreated, TaskUpdated,
};
use serde::{Deserialize, Serialize};

pub const CONFIRM_GRACE_SECS: f64 = 0.5;
pub const MAX_HISTORY: usize = 200;

pub const PLANNER_PRESETS: &[&str] = &[
    "gemini:gemini-3.5-flash-lite",
    "gemini:gemini-3.1-flash-lite",
    "gemini:gemini-4-hydrogen",
    "openrouter:nvidia/nemotron-3.5-super-vl:free",
    "openrouter:anthropic/claude-haiku-5.5",
    "ollama:qwen2.5vl:7b",
    "openai:gpt-6-luna",
    "anthropic:claude-sonnet-4-6",
    "chatgpt:",
];

pub const LIVE_PRESETS: &[&str] = &[
    "gemini-live:gemini-4-live",
    "gemini-live:gemini-3.8-live",
    "gemini-live:gemini-3-flash-live",
    "gemini-live:gemini-live-1",
    "openai-realtime:gpt-realtime",
];

pub const STT_PRESETS: &[&str] = &[
    "off",
    "openai:gpt-4o-mini-transcribe",
    "parakeet:v3",
];

/// Compare dotted versions like `v0.4.0` > `0.3.0`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse::<u32>().ok())
            .take(4)
            .collect()
    };
    let a = parse(current);
    let b = parse(latest);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    for i in 0..a.len().max(b.len()) {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        if bv != av {
            return bv > av;
        }
    }
    false
}

#[derive(Debug, Clone)]
pub struct ConfirmPrompt {
    pub confirm_id: String,
    pub summary: String,
    pub countdown_s: f64,
    pub shown_at: Instant,
}

impl ConfirmPrompt {
    pub fn from_request(req: &ConfirmRequest) -> Self {
        Self {
            confirm_id: req.confirm_id.clone(),
            summary: req.summary.clone(),
            countdown_s: req.countdown_s.max(1.0),
            shown_at: Instant::now(),
        }
    }

    pub fn elapsed_s(&self) -> f64 {
        self.shown_at.elapsed().as_secs_f64()
    }

    pub fn remaining_s(&self) -> f64 {
        (self.countdown_s - self.elapsed_s()).max(0.0)
    }

    pub fn expired(&self) -> bool {
        self.elapsed_s() >= self.countdown_s
    }

    /// 0.5 s anti-accidental-click grace window (matching macOS `ConfirmPillTests`).
    pub fn can_approve(&self) -> bool {
        self.shown_at.elapsed() >= Duration::from_secs_f64(CONFIRM_GRACE_SECS)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuiSettings {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub private_app: Option<String>,
    #[serde(default)]
    pub drive_consent: bool,
    #[serde(default = "default_true")]
    pub drawings_visible: bool,
    #[serde(default = "default_true")]
    pub speak_live: bool,
    #[serde(default = "default_true")]
    pub confirmations: bool,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default = "default_live_provider")]
    pub live_provider: String,
    #[serde(default = "default_decider")]
    pub decider: String,
    #[serde(default = "default_stt")]
    pub stt: String,
    #[serde(default)]
    pub onboarded: bool,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default)]
    pub auto_wake_on_speech: bool,
    #[serde(default = "default_true")]
    pub main_voice_only: bool,
    #[serde(default)]
    pub voice_preview_enabled: bool,
    #[serde(default = "default_app_name")]
    pub app_name: String,
    #[serde(default)]
    pub custom_logo_path: Option<String>,
    #[serde(default = "default_orb_theme")]
    pub orb_theme: String,
    #[serde(default = "default_orb_element")]
    pub orb_element: String,
    #[serde(default = "default_orb_size")]
    pub orb_size: i32,
    #[serde(default = "default_orb_opacity")]
    pub orb_opacity: u8,
    #[serde(default)]
    pub orb_x: Option<i32>,
    #[serde(default)]
    pub orb_y: Option<i32>,
    #[serde(default = "default_true")]
    pub memory_enabled: bool,
    #[serde(default = "default_true")]
    pub screen_awareness: bool,
    #[serde(default)]
    pub excluded_apps: Vec<String>,
    #[serde(default = "default_voice_personality")]
    pub voice_personality: String,
    #[serde(default = "default_voice_name")]
    pub voice_name: String,
    #[serde(default = "default_sound_pack")]
    pub sound_pack: String,
    #[serde(default)]
    pub api_base_url: String,
}

fn default_app_name() -> String {
    "Victor".into()
}
fn default_orb_theme() -> String {
    "doom".into()
}
fn default_orb_element() -> String {
    "doom".into()
}
fn default_orb_size() -> i32 {
    96
}
fn default_orb_opacity() -> u8 {
    92
}
fn default_voice_personality() -> String {
    "doom".into()
}
fn default_voice_name() -> String {
    "Charon".into()
}
fn default_sound_pack() -> String {
    "doom".into()
}

pub const ORB_THEMES: &[(&str, (u8, u8, u8))] = &[
    ("doom", (34, 197, 94)),     // #22c55e emerald
    ("cyan", (34, 211, 238)),    // #22d3ee arc cyan
    ("crimson", (239, 68, 68)),  // #ef4444 crimson
    ("gold", (250, 204, 21)),    // #facc15 stark gold
    ("violet", (167, 139, 250)), // #a78bfa neural violet
];

pub const VOICE_PERSONALITIES: &[&str] = &["doom", "professional", "friendly", "calm", "energetic", "concise"];
pub const VOICE_NAMES: &[&str] = &["Charon", "Fenrir", "Orus", "Puck", "Aoede", "Kore"];

pub fn theme_rgb(theme: &str) -> (u8, u8, u8) {
    ORB_THEMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(theme.trim()))
        .map_or((34, 197, 94), |(_, rgb)| *rgb)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrbMood {
    Idle,
    Listening,
    Thinking,
    Processing,
    Speaking,
    Executing,
    Success,
    Warning,
    Error,
    Paused,
}

impl OrbMood {
    pub fn color_rgb(self, theme: &str) -> (f32, f32, f32) {
        let (tr, tg, tb) = theme_rgb(theme);
        match self {
            OrbMood::Idle | OrbMood::Listening | OrbMood::Speaking | OrbMood::Executing => {
                (tr as f32, tg as f32, tb as f32)
            }
            OrbMood::Thinking | OrbMood::Processing => (56.0, 189.0, 248.0), // cyan neural ring
            OrbMood::Success => (74.0, 222.0, 128.0),                        // bright confirm green
            OrbMood::Warning => (251.0, 191.0, 36.0),                        // amber
            OrbMood::Error => (239.0, 68.0, 68.0),                           // red
            OrbMood::Paused => (148.0, 163.0, 184.0),                        // muted slate
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OrbMood::Idle => "Idle",
            OrbMood::Listening => "Listening",
            OrbMood::Thinking => "Thinking",
            OrbMood::Processing => "Processing",
            OrbMood::Speaking => "Speaking",
            OrbMood::Executing => "Executing",
            OrbMood::Success => "Done",
            OrbMood::Warning => "Warning",
            OrbMood::Error => "Error",
            OrbMood::Paused => "Paused",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApiProfile {
    pub name: String,
    pub provider: String,
    #[serde(default)]
    pub live_provider: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub env_var: String,
}

pub fn profiles_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("api-profiles.json")
}

pub fn load_profiles_from(path: &Path) -> Vec<ApiProfile> {
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(list) = serde_json::from_str::<Vec<ApiProfile>>(&raw)
        && !list.is_empty()
    {
        return list;
    }
    vec![
        ApiProfile {
            name: "Gemini Free".into(),
            provider: "gemini:gemini-3.5-flash-lite".into(),
            live_provider: "gemini-live:gemini-4-live".into(),
            base_url: String::new(),
            env_var: "GEMINI_API_KEY".into(),
        },
        ApiProfile {
            name: "Ollama Local".into(),
            provider: "ollama:qwen2.5vl:7b".into(),
            live_provider: String::new(),
            base_url: "http://127.0.0.1:11434".into(),
            env_var: String::new(),
        },
    ]
}

pub fn save_profiles_to(path: &Path, profiles: &[ApiProfile]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create profiles dir: {e}"))?;
    }
    let text = serde_json::to_string_pretty(profiles).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("write api-profiles.json: {e}"))
}

pub fn upsert_profile(profiles: &mut Vec<ApiProfile>, prof: ApiProfile) {
    if let Some(existing) = profiles.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&prof.name)) {
        *existing = prof;
    } else {
        profiles.push(prof);
    }
}

pub fn delete_profile(profiles: &mut Vec<ApiProfile>, name: &str) -> bool {
    let before = profiles.len();
    profiles.retain(|p| !p.name.eq_ignore_ascii_case(name));
    profiles.len() != before
}

fn default_true() -> bool {
    true
}
fn default_provider() -> String {
    "gemini:gemini-3.5-flash-lite".into()
}
fn default_live_provider() -> String {
    "gemini-live:gemini-4-live".into()
}
fn default_decider() -> String {
    "local".into()
}
fn default_stt() -> String {
    "off".into()
}

/// Environment variable expected by Victor Brain for a `<vendor>:<model>` spec.
pub fn api_key_env_for_provider(spec: &str) -> Option<&'static str> {
    let vendor = spec.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
    match vendor.as_str() {
        "gemini" | "google" | "gemini-live" | "gemini-duplex" | "gemini-computer-use" => Some("GEMINI_API_KEY"),
        "openrouter" => Some("OPENROUTER_API_KEY"),
        "openai" | "openai-responses" | "openai-realtime" | "realtime" => Some("OPENAI_API_KEY"),
        "anthropic" | "claude" => Some("ANTHROPIC_API_KEY"),
        "deepseek" => Some("DEEPSEEK_API_KEY"),
        "vercel" => Some("AI_GATEWAY_API_KEY"),
        "qwen" | "qwen-omni" | "dashscope" => Some("DASHSCOPE_API_KEY"),
        _ => None,
    }
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            mode: "dry-run".into(),
            private_app: None,
            drive_consent: false,
            drawings_visible: true,
            speak_live: true,
            confirmations: true,
            provider: default_provider(),
            live_provider: default_live_provider(),
            decider: default_decider(),
            stt: default_stt(),
            onboarded: false,
            launch_at_startup: false,
            auto_wake_on_speech: false,
            main_voice_only: true,
            voice_preview_enabled: false,
            app_name: default_app_name(),
            custom_logo_path: None,
            orb_theme: default_orb_theme(),
            orb_element: default_orb_element(),
            orb_size: default_orb_size(),
            orb_opacity: default_orb_opacity(),
            orb_x: None,
            orb_y: None,
            memory_enabled: true,
            screen_awareness: true,
            excluded_apps: Vec::new(),
            voice_personality: default_voice_personality(),
            voice_name: default_voice_name(),
            sound_pack: default_sound_pack(),
            api_base_url: String::new(),
        }
    }
}

impl GuiSettings {
    pub fn parsed_mode(&self) -> Mode {
        Mode::parse(&self.mode).unwrap_or(Mode::DryRun)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryItem {
    pub timestamp: String,
    pub request: String,
    pub mode: String,
    pub target: Option<String>,
    pub status: String,
    pub reply: String,
}

pub fn home_dir() -> PathBuf {
    if let Ok(p) = std::env::var("USERPROFILE")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(p) = std::env::var("HOME")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    PathBuf::from(".")
}

pub fn gui_settings_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("windows-gui.json")
}

pub fn gui_history_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("windows-history.json")
}

pub fn brain_config_path(home: &Path) -> PathBuf {
    home.join(".config").join("freefall").join("config.toml")
}

pub fn load_settings_from(path: &Path) -> GuiSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return GuiSettings::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_settings_to(path: &Path, settings: &GuiSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create settings dir: {e}"))?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("write settings: {e}"))
}

/// Sync selected provider/decider/stt cleanly to `~/.config/freefall/config.toml`
/// without overwriting unrelated keys a user edited by hand.
pub fn write_brain_toml_fields(path: &Path, settings: &GuiSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
    }
    let existing = fs::read_to_string(path).unwrap_or_default();
    let mut kept: Vec<String> = existing
        .lines()
        .filter(|ln| {
            let t = ln.trim_start();
            !(t.starts_with("provider =")
                || t.starts_with("live_provider =")
                || t.starts_with("decider =")
                || t.starts_with("stt =")
                || t.starts_with("drive_allowed =")
                || t.starts_with("confirmations ="))
        })
        .map(String::from)
        .collect();
    let esc = |s: &str| serde_json::to_string(s.trim()).unwrap_or_else(|_| "\"\"".into());
    if !settings.provider.trim().is_empty() {
        kept.push(format!("provider = {}", esc(&settings.provider)));
    }
    if !settings.live_provider.trim().is_empty() {
        kept.push(format!("live_provider = {}", esc(&settings.live_provider)));
    }
    if !settings.decider.trim().is_empty() {
        kept.push(format!("decider = {}", esc(&settings.decider)));
    }
    if !settings.stt.trim().is_empty() {
        kept.push(format!("stt = {}", esc(&settings.stt)));
    }
    kept.push(format!("drive_allowed = {}", settings.drive_consent));
    kept.push(format!("confirmations = {}", settings.confirmations));
    let out = kept.join("\n") + "\n";
    fs::write(path, out).map_err(|e| format!("write config.toml: {e}"))
}

pub fn load_history_from(path: &Path) -> Vec<HistoryItem> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn append_history_to(path: &Path, item: HistoryItem) -> Result<Vec<HistoryItem>, String> {
    let mut items = load_history_from(path);
    items.insert(0, item);
    if items.len() > MAX_HISTORY {
        items.truncate(MAX_HISTORY);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create history dir: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("write history: {e}"))?;
    Ok(items)
}

#[derive(Debug, Clone)]
pub enum GuiCommand {
    Submit {
        text: String,
        mode: Mode,
        private_app: Option<String>,
    },
    SetMic(bool),
    ToggleLive {
        on: bool,
        provider: Option<String>,
        speak: bool,
    },
    ClearDrawings,
    SetDrawPaused(bool),
    SetDrawVisible(bool),
    SetSpeakLive(bool),
    ConfigureSession {
        mode: Mode,
        private_app: Option<String>,
        drive_consent: bool,
        drawings_visible: bool,
        speak_live: bool,
        confirmations: bool,
    },
    StopAll,
    Quit,
}

#[derive(Debug, Clone)]
pub enum GuiEvent {
    SessionCreated(SessionCreated),
    Label(LabelUpdated),
    Say(String),
    Error(ErrorEvent),
    Task(TaskUpdated),
    Safety(SafetyEvent),
    Confirm(ConfirmPrompt),
    LiveState(LiveState),
    LiveTranscript(LiveTranscript),
    LiveActivity(LiveActivity),
    FrameHold(bool),
    Status(String),
    AsyncNote {
        key_status: Option<String>,
        log: String,
    },
}

pub struct GuiSessionBridge {
    events_tx: Sender<GuiEvent>,
    confirm_replies: Arc<Mutex<VecDeque<ConfirmReply>>>,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl GuiSessionBridge {
    pub fn new(
        events_tx: Sender<GuiEvent>,
        confirm_replies: Arc<Mutex<VecDeque<ConfirmReply>>>,
        notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self {
            events_tx,
            confirm_replies,
            notify,
        }
    }

    fn emit(&self, ev: GuiEvent) {
        let _ = self.events_tx.send(ev);
        if let Some(n) = &self.notify {
            n();
        }
    }
}

impl SessionUi for GuiSessionBridge {
    fn confirm_request(&mut self, req: &ConfirmRequest) {
        self.emit(GuiEvent::Confirm(ConfirmPrompt::from_request(req)));
    }

    fn poll_confirm_reply(&mut self) -> Option<ConfirmReply> {
        self.confirm_replies
            .lock()
            .ok()
            .and_then(|mut q| q.pop_front())
    }

    fn on_label(&mut self, label: &LabelUpdated) {
        self.emit(GuiEvent::Label(label.clone()));
    }

    fn on_say(&mut self, text: &str) {
        self.emit(GuiEvent::Say(text.to_string()));
    }

    fn on_error(&mut self, err: &ErrorEvent) {
        self.emit(GuiEvent::Error(err.clone()));
    }

    fn on_task(&mut self, task: &TaskUpdated) {
        self.emit(GuiEvent::Task(task.clone()));
    }

    fn on_safety(&mut self, ev: &SafetyEvent) {
        self.emit(GuiEvent::Safety(ev.clone()));
    }

    fn on_live_state(&mut self, state: &LiveState) {
        self.emit(GuiEvent::LiveState(state.clone()));
    }

    fn on_live_transcript(&mut self, tr: &LiveTranscript) {
        self.emit(GuiEvent::LiveTranscript(tr.clone()));
    }

    fn on_live_activity(&mut self, act: &LiveActivity) {
        self.emit(GuiEvent::LiveActivity(act.clone()));
    }

    fn on_frame_hold(&mut self, held: bool) {
        self.emit(GuiEvent::FrameHold(held));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_prompt_blocks_approval_during_initial_grace_period() {
        let prompt = ConfirmPrompt {
            confirm_id: "c1".into(),
            summary: "click Send".into(),
            countdown_s: 10.0,
            shown_at: Instant::now(),
        };
        assert!(!prompt.can_approve());
        let older = ConfirmPrompt {
            shown_at: Instant::now() - Duration::from_millis(600),
            ..prompt
        };
        assert!(older.can_approve());
        assert!(!older.expired());
    }

    #[test]
    fn settings_and_history_roundtrip_and_preserve_other_toml_lines() {
        let tmp = std::env::temp_dir().join(format!("freefall-gui-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let spath = tmp.join("gui.json");
        let s = GuiSettings {
            mode: "guide".into(),
            private_app: Some("notepad".into()),
            onboarded: true,
            ..Default::default()
        };
        save_settings_to(&spath, &s).unwrap();
        assert_eq!(load_settings_from(&spath), s);

        let toml = tmp.join("config.toml");
        fs::write(&toml, "max_turns = 18\nprovider = \"old\"\n").unwrap();
        write_brain_toml_fields(&toml, &s).unwrap();
        let updated = fs::read_to_string(&toml).unwrap();
        assert!(updated.contains("max_turns = 18"));
        assert!(updated.contains("provider = \"gemini:gemini-3.5-flash-lite\""));
        assert!(updated.contains("live_provider = \"gemini-live:gemini-4-live\""));
        assert!(updated.contains("drive_allowed = false"));
        assert!(updated.contains("confirmations = true"));
        assert!(!updated.contains("\"old\""));
        assert_eq!(api_key_env_for_provider("gemini:gemini-3.5-flash-lite"), Some("GEMINI_API_KEY"));
        assert_eq!(api_key_env_for_provider("openrouter:foo"), Some("OPENROUTER_API_KEY"));
        assert_eq!(api_key_env_for_provider("ollama:qwen2.5vl"), None);
        assert!(is_newer_version("0.3.0", "v0.3.1"));
        assert!(is_newer_version("0.3.0", "v0.4.0"));
        assert!(!is_newer_version("0.3.0", "v0.3.0"));
        assert!(!is_newer_version("0.3.0", "v0.2.9"));

        let ppath = tmp.join("api-profiles.json");
        let mut profs = load_profiles_from(&ppath);
        assert!(profs.len() >= 2);
        upsert_profile(
            &mut profs,
            ApiProfile {
                name: "OpenRouter Free".into(),
                provider: "openrouter:nvidia/nemotron-3.5-super-vl:free".into(),
                live_provider: String::new(),
                base_url: String::new(),
                env_var: "OPENROUTER_API_KEY".into(),
            },
        );
        save_profiles_to(&ppath, &profs).unwrap();
        assert_eq!(load_profiles_from(&ppath).len(), profs.len());
        assert!(delete_profile(&mut profs, "OpenRouter Free"));
        assert_eq!(theme_rgb("doom"), (34, 197, 94));
        assert_eq!(OrbMood::Error.color_rgb("doom"), (239.0, 68.0, 68.0));

        let hpath = tmp.join("history.json");
        let list = append_history_to(
            &hpath,
            HistoryItem {
                timestamp: "12:00:00".into(),
                request: "open notepad".into(),
                mode: "dry-run".into(),
                target: None,
                status: "done".into(),
                reply: "ok".into(),
            },
        )
        .unwrap();
        assert_eq!(list.len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
