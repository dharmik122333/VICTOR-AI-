//! Autonomous System Defense helpers: protected Windows process allowlist and
//! Startup-folder baseline diffing (`~/.freefall/startup_baseline.json`).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const PROTECTED_PROCESSES: &[&str] = &[
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "ctfmon.exe",
    "victor ai.exe",
    "freefall-windows.exe",
];

pub fn is_protected_process(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    PROTECTED_PROCESSES.iter().any(|p| *p == low)
}

pub fn startup_baseline_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("startup_baseline.json")
}

pub fn list_startup_items(dir: &Path) -> BTreeSet<String> {
    let mut items = BTreeSet::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return items;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.eq_ignore_ascii_case("desktop.ini") {
            items.insert(name);
        }
    }
    items
}

pub fn load_baseline(path: &Path) -> Option<BTreeSet<String>> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeSet<String>>(&s).ok())
}

pub fn save_baseline(path: &Path, items: &BTreeSet<String>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create defense dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write startup_baseline.json: {e}"))
}

/// Compare current Startup folder entries against baseline; returns newly added names.
pub fn diff_startup(baseline: &BTreeSet<String>, current: &BTreeSet<String>) -> Vec<String> {
    current.difference(baseline).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_core_processes_and_detects_new_startup_items() {
        assert!(is_protected_process("dwm.exe"));
        assert!(is_protected_process("Explorer.exe"));
        assert!(is_protected_process("Victor AI.exe"));
        assert!(!is_protected_process("chrome.exe"));

        let base: BTreeSet<String> = ["Spotify.lnk".into()].into_iter().collect();
        let now: BTreeSet<String> = ["Spotify.lnk".into(), "UnknownHelper.exe".into()].into_iter().collect();
        assert_eq!(diff_startup(&base, &now), vec!["UnknownHelper.exe"]);
    }
}
