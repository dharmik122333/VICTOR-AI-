//! Smart File Search, Clipboard AI prompt builder, and Window Manager phrase parser.
//!
//! Pure OS-neutral module so all parsing and ranking logic is unit-tested on any OS.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileQuery {
    pub terms: Vec<String>,
    pub extension: Option<String>,
    pub scope: Option<&'static str>, // "desktop" | "downloads" | "documents" | None
    pub recent_days: Option<u64>,
    pub latest_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHit {
    pub path: PathBuf,
    pub modified_secs: u64,
    pub size_bytes: u64,
}

const EXCLUDED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "target",
    "__pycache__",
    "appdata",
    ".ssh",
    ".gnupg",
];

fn strip_polite(text: &str) -> String {
    let mut s = text.trim().to_ascii_lowercase();
    for p in ["hey victor,", "hey victor ", "victor,", "victor ", "please "] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.trim_start().to_string();
        }
    }
    s.trim_end_matches(['.', '!', '?']).trim().to_string()
}

/// Parse natural language file search requests like:
/// - `"find my latest pdf"`
/// - `"find python files on desktop"`
/// - `"show images downloaded this week"`
pub fn parse_file_search(text: &str) -> Option<FileQuery> {
    let s = strip_polite(text);
    let rest = s
        .strip_prefix("find ")
        .or_else(|| s.strip_prefix("search files "))
        .or_else(|| s.strip_prefix("search for "))
        .or_else(|| s.strip_prefix("show "))?;
    // Only treat clearly file-oriented phrases as local file search.
    let file_hint = rest.contains("pdf")
        || rest.contains("file")
        || rest.contains("document")
        || rest.contains("image")
        || rest.contains("png")
        || rest.contains("jpg")
        || rest.contains("python")
        || rest.contains("source")
        || rest.contains("folder")
        || rest.contains("downloaded");
    if !file_hint {
        return None;
    }

    let scope = if rest.contains("desktop") {
        Some("desktop")
    } else if rest.contains("download") {
        Some("downloads")
    } else if rest.contains("document") {
        Some("documents")
    } else {
        None
    };

    let extension = if rest.contains("pdf") {
        Some("pdf".into())
    } else if rest.contains("python") {
        Some("py".into())
    } else if rest.contains("png") {
        Some("png".into())
    } else if rest.contains("jpg") || rest.contains("jpeg") {
        Some("jpg".into())
    } else if rest.contains("rust") {
        Some("rs".into())
    } else if rest.contains("image") {
        Some("img".into())
    } else {
        None
    };

    let recent_days = if rest.contains("today") {
        Some(1)
    } else if rest.contains("this week") {
        Some(7)
    } else if rest.contains("this month") {
        Some(30)
    } else {
        None
    };

    let latest_only = rest.contains("latest") || rest.contains("newest") || rest.contains("most recent");

    let stop_words = [
        "my", "the", "a", "an", "find", "show", "files", "file", "latest", "newest", "most", "recent", "on", "in",
        "from", "desktop", "downloads", "downloaded", "documents", "this", "week", "month", "today", "pdf", "python",
        "rust", "images", "image", "png", "jpg", "jpeg", "source", "for", "containing",
    ];
    let terms: Vec<String> = rest
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| w.len() >= 2 && !stop_words.contains(w))
        .map(String::from)
        .collect();

    Some(FileQuery {
        terms,
        extension,
        scope,
        recent_days,
        latest_only,
    })
}

fn ext_matches(path: &Path, wanted: &str) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if wanted == "img" {
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
    } else {
        ext == wanted
    }
}

pub fn search_files(home: &Path, query: &FileQuery, max_results: usize) -> Vec<FileHit> {
    let roots: Vec<PathBuf> = match query.scope {
        Some("desktop") => vec![home.join("Desktop")],
        Some("downloads") => vec![home.join("Downloads")],
        Some("documents") => vec![home.join("Documents")],
        _ => vec![home.join("Desktop"), home.join("Downloads"), home.join("Documents")],
    };
    let cutoff = query
        .recent_days
        .and_then(|d| SystemTime::now().checked_sub(Duration::from_secs(d * 86_400)));
    let mut hits: Vec<FileHit> = Vec::new();
    let mut scanned = 0usize;
    let max_scan = 4_000usize;

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        walk_dir(&root, 0, 4, query, cutoff, &mut hits, &mut scanned, max_scan);
    }

    hits.sort_by_key(|h| std::cmp::Reverse(h.modified_secs));
    hits.truncate(if query.latest_only { 1 } else { max_results.max(1) });
    hits
}

#[allow(clippy::too_many_arguments)]
fn walk_dir(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    query: &FileQuery,
    cutoff: Option<SystemTime>,
    hits: &mut Vec<FileHit>,
    scanned: &mut usize,
    max_scan: usize,
) {
    if depth > max_depth || *scanned >= max_scan {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *scanned >= max_scan {
            return;
        }
        *scanned += 1;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if path.is_dir() {
            if !EXCLUDED_DIRS.contains(&name.as_str()) {
                walk_dir(&path, depth + 1, max_depth, query, cutoff, hits, scanned, max_scan);
            }
            continue;
        }
        if let Some(ext) = &query.extension
            && !ext_matches(&path, ext)
        {
            continue;
        }
        if !query.terms.is_empty() && !query.terms.iter().all(|t| name.contains(t)) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if let Some(c) = cutoff
            && modified < c
        {
            continue;
        }
        let modified_secs = modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        hits.push(FileHit {
            path,
            modified_secs,
            size_bytes: meta.len(),
        });
    }
}

/// Parse clipboard AI commands and return a focused LLM instruction.
pub fn parse_clipboard_ai(text: &str) -> Option<&'static str> {
    let s = strip_polite(text);
    if s.contains("summarize my clipboard") || s.contains("summarize clipboard") || s == "summarize this" {
        return Some("Summarize this clipboard text concisely in bullet points:");
    }
    if s.contains("rewrite this professionally") || s.contains("rewrite professionally") {
        return Some("Rewrite this text clearly and professionally:");
    }
    if s.contains("explain this code") || s.contains("explain clipboard") {
        return Some("Explain this copied content clearly and briefly:");
    }
    if s.contains("translate this into english") || s.contains("translate clipboard") {
        return Some("Translate this copied text into clear English:");
    }
    if s.contains("fix grammar") {
        return Some("Fix grammar and spelling in this text without changing meaning:");
    }
    if s.contains("make this text shorter") || s.contains("make it shorter") {
        return Some("Shorten this text while keeping the core message:");
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAction {
    MinimizeAll,
    SnapActive(&'static str),
    Center,
    SplitLeft70,
    SplitRight30,
    Maximize,
    NextMonitor,
    SaveLayout(String),
    LoadLayout(String),
}

pub fn parse_window_manager(text: &str) -> Option<WindowAction> {
    let s = strip_polite(text);
    if matches!(s.as_str(), "minimize everything" | "hide everything" | "show desktop") {
        return Some(WindowAction::MinimizeAll);
    }
    if s == "snap left" || s == "put this on the left" {
        return Some(WindowAction::SnapActive("win+left"));
    }
    if s == "snap right" || s == "put this on the right" {
        return Some(WindowAction::SnapActive("win+right"));
    }
    if matches!(s.as_str(), "center window" | "center this window" | "center this") {
        return Some(WindowAction::Center);
    }
    if matches!(s.as_str(), "split 70/30" | "split 70 30" | "wide left") {
        return Some(WindowAction::SplitLeft70);
    }
    if matches!(s.as_str(), "split 30/70" | "split 30 70" | "narrow right") {
        return Some(WindowAction::SplitRight30);
    }
    if matches!(s.as_str(), "maximize window" | "maximize this window" | "maximize this") {
        return Some(WindowAction::Maximize);
    }
    if matches!(s.as_str(), "move to monitor 2" | "next monitor" | "move to next monitor") {
        return Some(WindowAction::NextMonitor);
    }
    if let Some(name) = s.strip_prefix("save layout as ") {
        let k = name.trim();
        if !k.is_empty() {
            return Some(WindowAction::SaveLayout(k.to_string()));
        }
    }
    if let Some(name) = s
        .strip_prefix("load layout ")
        .or_else(|| s.strip_prefix("switch to layout "))
    {
        let k = name.trim();
        if !k.is_empty() {
            return Some(WindowAction::LoadLayout(k.to_string()));
        }
    }
    if let Some(rest) = s.strip_prefix("load ")
        && let Some(name) = rest.strip_suffix(" layout")
    {
        let k = name.trim();
        if !k.is_empty() {
            return Some(WindowAction::LoadLayout(k.to_string()));
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastLocalAction {
    Open(String),
    TypeText(String),
}

/// Match simple, unambiguous single-step commands (`open whatsapp`, `open chrome`,
/// `type hello`) so they execute instantly in Drive mode without waiting for a
/// brain round-trip, screenshot capture, or API quota. Multi-step phrases
/// (`open whatsapp and send hi`) return `None` and go to the AI brain.
pub fn parse_fast_local(text: &str) -> Option<FastLocalAction> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.len() > 240 {
        return None;
    }
    let norm = strip_polite(trimmed);
    let lower_orig = trimmed.to_ascii_lowercase();

    if let Some(rest) = norm.strip_prefix("open ") {
        let target = rest
            .trim()
            .trim_start_matches("the ")
            .trim_start_matches("my ")
            .trim_end_matches(" app")
            .trim_end_matches(" application")
            .trim();
        let bad_words = [
            "and", "then", "to", "in", "into", "on", "with", "for", "from", "at", "say", "send", "type", "search",
            "write", "message", "call",
        ];
        if !target.is_empty()
            && target.len() <= 60
            && target.split_whitespace().count() <= 4
            && !target.contains([',', ';', '?'])
            && !target
                .split_whitespace()
                .any(|w| bad_words.contains(&w))
            && !matches!(target, "tab" | "window" | "it" | "this" | "that" | "new tab")
        {
            return Some(FastLocalAction::Open(target.to_string()));
        }
    }

    if lower_orig.starts_with("type ") || lower_orig.starts_with("write ") {
        let prefix_len = if lower_orig.starts_with("type ") { 5 } else { 6 };
        let body_raw = trimmed[prefix_len..].trim();
        if body_raw.is_empty() {
            return None;
        }
        let quoted = (body_raw.len() >= 2 && body_raw.starts_with('"') && body_raw.ends_with('"'))
            || (body_raw.len() >= 2 && body_raw.starts_with('\'') && body_raw.ends_with('\''));
        if quoted {
            let inner = &body_raw[1..body_raw.len() - 1];
            if !inner.is_empty() {
                return Some(FastLocalAction::TypeText(inner.to_string()));
            }
            return None;
        }
        let b_low = body_raw.to_ascii_lowercase();
        let tasky = b_low.starts_with("a ")
            || b_low.starts_with("an ")
            || b_low.starts_with("the ")
            || b_low.contains(" and ")
            || b_low.contains(" then ")
            || b_low.contains(" to ");
        if !tasky {
            return Some(FastLocalAction::TypeText(body_raw.to_string()));
        }
    }

    None
}

/// Encode a search query component for URLs (`application/x-www-form-urlencoded`).
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for &b in input.trim().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserAction {
    OpenUrl(String),
    KeyChord(&'static str),
}

/// Parse instant browser tab & YouTube/Google search shortcuts (0 LLM calls).
pub fn parse_browser_action(text: &str) -> Option<BrowserAction> {
    let trimmed = text.trim();
    let s = strip_polite(trimmed);
    match s.as_str() {
        "close tab" | "close this tab" => return Some(BrowserAction::KeyChord("ctrl+w")),
        "reopen closed tab" | "reopen tab" | "restore tab" => {
            return Some(BrowserAction::KeyChord("ctrl+shift+t"));
        }
        "new incognito window" | "open incognito" | "incognito window" | "incognito" => {
            return Some(BrowserAction::KeyChord("ctrl+shift+n"));
        }
        "new tab" | "open new tab" | "open a new tab" => return Some(BrowserAction::KeyChord("ctrl+t")),
        _ => {}
    }

    if let Some(rest) = s.strip_prefix("open youtube ") {
        let q = rest.trim();
        if !q.is_empty() {
            return Some(BrowserAction::OpenUrl(format!(
                "https://www.youtube.com/results?search_query={}",
                url_encode(q)
            )));
        }
    }
    if let Some(rest) = s.strip_prefix("play ")
        && let Some(q) = rest.strip_suffix(" on youtube")
    {
        let q = q.trim();
        if !q.is_empty() {
            return Some(BrowserAction::OpenUrl(format!(
                "https://www.youtube.com/results?search_query={}",
                url_encode(q)
            )));
        }
    }
    if let Some(rest) = s.strip_prefix("search youtube for ") {
        let q = rest.trim();
        if !q.is_empty() {
            return Some(BrowserAction::OpenUrl(format!(
                "https://www.youtube.com/results?search_query={}",
                url_encode(q)
            )));
        }
    }
    for prefix in ["search google for ", "google ", "search the web for ", "search web for "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let q = rest.trim();
            if !q.is_empty() {
                return Some(BrowserAction::OpenUrl(format!(
                    "https://www.google.com/search?q={}",
                    url_encode(q)
                )));
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimerAction {
    SetTimer { label: String, secs: u64 },
    SetReminder { label: String, secs: u64 },
    CloseAppIn { app: String, secs: u64 },
    CancelAll,
}

/// Format remaining seconds cleanly (`MM:SS` or `HH:MM:SS`).
pub fn format_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn parse_duration_secs(text: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut matched = false;
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i].trim_matches(|c: char| !c.is_alphanumeric());
        // Compact form: "30s", "10m", "2h", "5mins", "10sec"
        let split_at = tok.find(|c: char| !c.is_ascii_digit()).unwrap_or(tok.len());
        if split_at > 0 && split_at < tok.len() {
            let num: u64 = tok[..split_at].parse().ok()?;
            let unit = &tok[split_at..];
            let mult = match unit {
                "s" | "sec" | "secs" | "second" | "seconds" => 1,
                "m" | "min" | "mins" | "minute" | "minutes" => 60,
                "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
                _ => {
                    i += 1;
                    continue;
                }
            };
            total = total.saturating_add(num.saturating_mul(mult));
            matched = true;
            i += 1;
            continue;
        }
        // Spaced form: "10 minutes", "30 secs", "1 hour"
        if let Ok(num) = tok.parse::<u64>()
            && i + 1 < tokens.len()
        {
            let unit = tokens[i + 1].trim_matches(|c: char| !c.is_alphanumeric());
            let mult = match unit {
                "s" | "sec" | "secs" | "second" | "seconds" => Some(1),
                "m" | "min" | "mins" | "minute" | "minutes" => Some(60),
                "h" | "hr" | "hrs" | "hour" | "hours" => Some(3600),
                _ => None,
            };
            if let Some(m) = mult {
                total = total.saturating_add(num.saturating_mul(m));
                matched = true;
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    (matched && total > 0 && total <= 86_400 * 7).then_some(total)
}

/// Parse local voice/text timer, reminder, and scheduled app-close commands.
pub fn parse_timer_command(text: &str) -> Option<TimerAction> {
    let s = strip_polite(text);
    if matches!(
        s.as_str(),
        "cancel timer" | "stop timer" | "cancel timers" | "clear timers" | "cancel reminders" | "stop all timers"
    ) {
        return Some(TimerAction::CancelAll);
    }

    if let Some(rest) = s.strip_prefix("close ")
        && let Some((app_raw, dur_raw)) = rest.split_once(" in ")
    {
        let app = app_raw.trim().trim_end_matches(" app").trim();
        if !app.is_empty()
            && app.split_whitespace().count() <= 3
            && let Some(secs) = parse_duration_secs(dur_raw)
        {
            return Some(TimerAction::CloseAppIn {
                app: app.to_string(),
                secs,
            });
        }
    }

    if let Some(rest) = s.strip_prefix("remind me to ")
        && let Some((task, dur_raw)) = rest.rsplit_once(" in ")
        && let Some(secs) = parse_duration_secs(dur_raw)
    {
        let label = task.trim();
        if !label.is_empty() {
            return Some(TimerAction::SetReminder {
                label: label.to_string(),
                secs,
            });
        }
    }

    if let Some(rest) = s.strip_prefix("remind me in ")
        && let Some((dur_raw, task)) = rest.split_once(" to ")
        && let Some(secs) = parse_duration_secs(dur_raw)
    {
        let label = task.trim();
        if !label.is_empty() {
            return Some(TimerAction::SetReminder {
                label: label.to_string(),
                secs,
            });
        }
    }

    let is_timer = s.contains("timer") || s.contains("alarm");
    if is_timer
        && let Some(secs) = parse_duration_secs(&s)
    {
        return Some(TimerAction::SetTimer {
            label: "Timer".to_string(),
            secs,
        });
    }

    None
}

/// Detect local full-text document search / re-index requests.
pub fn parse_doc_search(text: &str) -> Option<DocSearchCmd> {
    let s = strip_polite(text);
    if matches!(
        s.as_str(),
        "index my documents" | "index documents" | "reindex documents" | "refresh document index"
    ) {
        return Some(DocSearchCmd::Reindex);
    }
    for prefix in [
        "search docs for ",
        "search documents for ",
        "find file mentioning ",
        "find doc mentioning ",
        "find document mentioning ",
        "search inside files for ",
    ] {
        if let Some(q) = s.strip_prefix(prefix) {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                return Some(DocSearchCmd::Query(trimmed.to_string()));
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocSearchCmd {
    Reindex,
    Query(String),
}

/// Split a multi-action sentence into ordered local command steps when it uses
/// chaining connectors (`" then "`, `" and then "`, `"; "`, `" and "`).
/// Never splits inside quotes or single-task phrases like `"remind me to ..."`.
pub fn split_command_chain(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > 400 {
        return Vec::new();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("remember ") || low.starts_with("remind me ") || low.starts_with("start recording ") {
        return Vec::new();
    }
    let mut normalized = trimmed.to_string();
    for sep in [" and then ", " then ", "; ", " and "] {
        normalized = replace_case_insensitive_outside_quotes(&normalized, sep, "\n");
    }
    let parts: Vec<String> = normalized
        .lines()
        .map(|s| s.trim().trim_end_matches(['.', '!', '?']).trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 && parts.len() <= 6 {
        parts
    } else {
        Vec::new()
    }
}

fn replace_case_insensitive_outside_quotes(input: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_quote = false;
    let bytes = input.as_bytes();
    let n_bytes = needle.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '"' || ch == '\'' {
            in_quote = !in_quote;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_quote
            && i + n_bytes.len() <= bytes.len()
            && input.is_char_boundary(i)
            && input.is_char_boundary(i + n_bytes.len())
            && input[i..i + n_bytes.len()].eq_ignore_ascii_case(needle)
        {
            out.push_str(replacement);
            i += n_bytes.len();
            continue;
        }
        if let Some(c) = input[i..].chars().next() {
            out.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Map an RGB wallpaper dominant color to the closest Victor orb theme name.
pub fn rgb_to_orb_theme(r: u8, g: u8, b: u8) -> &'static str {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    if max_c.saturating_sub(min_c) < 20 {
        return "doom";
    }
    if g >= r && g >= b {
        "doom"
    } else if b >= r && b > g {
        if r > 110 { "violet" } else { "cyan" }
    } else if g > 130 {
        "gold"
    } else {
        "crimson"
    }
}

/// Detect Ghost Protocol / PC Lock phrases.
pub fn is_ghost_protocol(text: &str) -> bool {
    let s = strip_polite(text);
    matches!(
        s.as_str(),
        "ghost protocol" | "stealth mode" | "lock pc" | "lock my pc" | "lock computer" | "panic lock"
    )
}

/// Detect local system telemetry questions answered with 0 API calls.
pub fn is_telemetry_query(text: &str) -> bool {
    let s = strip_polite(text).replace('\'', "");
    matches!(
        s.as_str(),
        "hows my pc"
            | "how is my pc"
            | "pc status"
            | "system status"
            | "system info"
            | "system telemetry"
            | "cpu usage"
            | "ram usage"
            | "memory usage"
            | "battery"
            | "battery status"
            | "check cpu"
            | "check ram"
            | "check battery"
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_searches_files_safely() {
        let q = parse_file_search("Victor, find my latest PDF on desktop").unwrap();
        assert_eq!(q.extension.as_deref(), Some("pdf"));
        assert_eq!(q.scope, Some("desktop"));
        assert!(q.latest_only);

        let tmp = std::env::temp_dir().join(format!("victor-files-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let desk = tmp.join("Desktop");
        fs::create_dir_all(&desk).unwrap();
        fs::write(desk.join("report.pdf"), b"%PDF-1.4").unwrap();
        let skipped = desk.join("node_modules");
        fs::create_dir_all(&skipped).unwrap();
        fs::write(skipped.join("ignore.pdf"), b"skip").unwrap();

        let hits = search_files(&tmp, &q, 5);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("report.pdf"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_clipboard_and_window_commands() {
        assert!(parse_clipboard_ai("Victor, summarize my clipboard").is_some());
        assert!(parse_clipboard_ai("rewrite this professionally").is_some());
        assert!(parse_clipboard_ai("open whatsapp").is_none());
        assert_eq!(parse_window_manager("minimize everything"), Some(WindowAction::MinimizeAll));
        assert_eq!(parse_window_manager("snap left"), Some(WindowAction::SnapActive("win+left")));
        assert_eq!(parse_window_manager("center window"), Some(WindowAction::Center));
        assert_eq!(parse_window_manager("split 70/30"), Some(WindowAction::SplitLeft70));
        assert_eq!(
            parse_window_manager("save layout as coding"),
            Some(WindowAction::SaveLayout("coding".into()))
        );
        assert_eq!(
            parse_window_manager("load study layout"),
            Some(WindowAction::LoadLayout("study".into()))
        );
    }

    #[test]
    fn parses_fast_local_open_and_type_without_hijacking_tasks() {
        assert_eq!(
            parse_fast_local("open whatsapp"),
            Some(FastLocalAction::Open("whatsapp".into()))
        );
        assert_eq!(
            parse_fast_local("Victor, open the notepad app"),
            Some(FastLocalAction::Open("notepad".into()))
        );
        assert_eq!(parse_fast_local("open whatsapp and send hi"), None);
        assert_eq!(parse_fast_local("type hi"), Some(FastLocalAction::TypeText("hi".into())));
        assert_eq!(
            parse_fast_local("type \"Hello World!\""),
            Some(FastLocalAction::TypeText("Hello World!".into()))
        );
        assert_eq!(parse_fast_local("type a reply to Anna"), None);
    }

    #[test]
    fn parses_browser_actions_and_url_encodes_queries() {
        assert_eq!(parse_browser_action("close tab"), Some(BrowserAction::KeyChord("ctrl+w")));
        assert_eq!(
            parse_browser_action("reopen closed tab"),
            Some(BrowserAction::KeyChord("ctrl+shift+t"))
        );
        assert_eq!(
            parse_browser_action("new incognito window"),
            Some(BrowserAction::KeyChord("ctrl+shift+n"))
        );
        assert_eq!(
            parse_browser_action("open YouTube lofi beats"),
            Some(BrowserAction::OpenUrl(
                "https://www.youtube.com/results?search_query=lofi+beats".into()
            ))
        );
        assert_eq!(
            parse_browser_action("search Google for rust async"),
            Some(BrowserAction::OpenUrl(
                "https://www.google.com/search?q=rust+async".into()
            ))
        );
    }

    #[test]
    fn parses_timers_reminders_close_app_and_telemetry() {
        assert_eq!(
            parse_timer_command("set a 10 minute timer"),
            Some(TimerAction::SetTimer {
                label: "Timer".into(),
                secs: 600
            })
        );
        assert_eq!(
            parse_timer_command("timer 30s"),
            Some(TimerAction::SetTimer {
                label: "Timer".into(),
                secs: 30
            })
        );
        assert_eq!(
            parse_timer_command("remind me to drink water in 30 mins"),
            Some(TimerAction::SetReminder {
                label: "drink water".into(),
                secs: 1800
            })
        );
        assert_eq!(
            parse_timer_command("close Chrome in 5 minutes"),
            Some(TimerAction::CloseAppIn {
                app: "chrome".into(),
                secs: 300
            })
        );
        assert_eq!(parse_timer_command("cancel timer"), Some(TimerAction::CancelAll));
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(3661), "01:01:01");
        assert!(is_telemetry_query("how's my PC?"));
        assert!(is_telemetry_query("battery status"));
        assert!(!is_telemetry_query("open chrome"));
    }

    #[test]
    fn splits_command_chains_and_maps_wallpaper_themes() {
        let chain = split_command_chain("open chrome and search google for rust then snap left and set a 30 min timer");
        assert_eq!(chain, vec!["open chrome", "search google for rust", "snap left", "set a 30 min timer"]);
        assert!(split_command_chain("open chrome").is_empty());
        assert!(split_command_chain("remind me to drink water in 30 mins").is_empty());
        assert_eq!(rgb_to_orb_theme(20, 190, 90), "doom");
        assert_eq!(rgb_to_orb_theme(20, 140, 220), "cyan");
        assert_eq!(rgb_to_orb_theme(220, 40, 50), "crimson");
        assert_eq!(rgb_to_orb_theme(230, 180, 30), "gold");
        assert_eq!(rgb_to_orb_theme(160, 50, 220), "violet");
        assert!(is_ghost_protocol("Victor, ghost protocol!"));
        assert!(is_ghost_protocol("lock my pc"));
    }
}
