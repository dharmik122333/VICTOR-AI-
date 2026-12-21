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
}
