//! Offline local document content index (`~/.freefall/doc_index.json`).
//!
//! Incrementally indexes text, markdown, code, and printable text from Desktop,
//! Downloads, and Documents so users can search *inside* files with 0 API calls.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

const INDEX_EXTS: &[&str] = &[
    "txt", "md", "py", "rs", "js", "ts", "tsx", "jsx", "json", "toml", "yaml", "yml", "html", "css", "csv", "log",
    "xml",
];
const SKIP_DIRS: &[&str] = &[".git", "node_modules", ".venv", "target", "__pycache__", "appdata"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocEntry {
    pub modified_secs: u64,
    pub snippet: String,
    pub lower_text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocIndex {
    #[serde(default)]
    pub entries: BTreeMap<String, DocEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocHit {
    pub path: PathBuf,
    pub snippet: String,
    pub score: usize,
}

pub fn index_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("doc_index.json")
}

pub fn load_index(path: &Path) -> DocIndex {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<DocIndex>(&s).ok())
        .unwrap_or_default()
}

pub fn save_index(path: &Path, idx: &DocIndex) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create doc index dir: {e}"))?;
    }
    let json = serde_json::to_string(idx).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write doc_index.json: {e}"))
}

impl DocIndex {
    /// Incrementally index up to `max_files` files under Desktop/Downloads/Documents.
    pub fn refresh(&mut self, home: &Path, max_files: usize) -> usize {
        let roots = [home.join("Desktop"), home.join("Downloads"), home.join("Documents")];
        let mut updated = 0usize;
        let mut seen = 0usize;
        for root in &roots {
            if !root.is_dir() {
                continue;
            }
            self.walk(root, 0, 3, max_files, &mut seen, &mut updated);
        }
        updated
    }

    fn walk(
        &mut self,
        dir: &Path,
        depth: usize,
        max_depth: usize,
        max_files: usize,
        seen: &mut usize,
        updated: &mut usize,
    ) {
        if depth > max_depth || *seen >= max_files {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if *seen >= max_files {
                return;
            }
            let path = entry.path();
            let name_low = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if path.is_dir() {
                if !SKIP_DIRS.contains(&name_low.as_str()) {
                    self.walk(&path, depth + 1, max_depth, max_files, seen, updated);
                }
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !INDEX_EXTS.contains(&ext.as_str()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() > 512_000 {
                continue;
            }
            *seen += 1;
            let modified_secs = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let key = path.display().to_string();
            if self.entries.get(&key).is_some_and(|e| e.modified_secs == modified_secs) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let text: String = String::from_utf8_lossy(&bytes).chars().take(8_000).collect();
            let snippet: String = text.split_whitespace().take(18).collect::<Vec<_>>().join(" ");
            self.entries.insert(
                key,
                DocEntry {
                    modified_secs,
                    snippet,
                    lower_text: text.to_ascii_lowercase(),
                },
            );
            *updated += 1;
        }
    }

    pub fn search(&self, query: &str, max_results: usize) -> Vec<DocHit> {
        let terms: Vec<String> = query
            .to_ascii_lowercase()
            .split_whitespace()
            .filter(|t| t.len() >= 2)
            .map(String::from)
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (path, entry) in &self.entries {
            let p_low = path.to_ascii_lowercase();
            let mut score = 0usize;
            let mut all_match = true;
            for t in &terms {
                let in_path = p_low.contains(t);
                let in_body = entry.lower_text.matches(t).count();
                if !in_path && in_body == 0 {
                    all_match = false;
                    break;
                }
                score += usize::from(in_path) * 5 + in_body.min(20);
            }
            if all_match {
                hits.push(DocHit {
                    path: PathBuf::from(path),
                    snippet: entry.snippet.clone(),
                    score,
                });
            }
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.score));
        hits.truncate(max_results.max(1));
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_and_searches_document_contents() {
        let tmp = std::env::temp_dir().join(format!("victor-docidx-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let docs = tmp.join("Documents");
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("offer.md"), "Software internship offer details inside.").unwrap();

        let mut idx = DocIndex::default();
        assert_eq!(idx.refresh(&tmp, 50), 1);
        let hits = idx.search("internship offer", 5);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("offer.md"));
        let _ = fs::remove_dir_all(&tmp);
    }
}
