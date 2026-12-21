//! LAN-first cross-device clipboard sync config & guardrails (`~/.freefall/clip_sync.json`).
//!
//! Strictly local-LAN (loopback / RFC1918) using standard UDP sockets with zero
//! external dependencies, disabled by default until explicitly enabled, and
//! auto-skips password manager windows.

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const SENSITIVE_APPS: &[&str] = &["keepass", "1password", "bitwarden", "lastpass", "dashlane", "proton pass"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipSyncConfig {
    pub enabled: bool,
    pub peer_addr: String, // e.g. "192.168.1.25:47890"
    pub port: u16,
    pub pair_key: String,
}

impl Default for ClipSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            peer_addr: String::new(),
            port: 47_890,
            pair_key: String::new(),
        }
    }
}

pub fn clip_sync_path(home: &Path) -> PathBuf {
    home.join(".freefall").join("clip_sync.json")
}

pub fn load_clip_sync(path: &Path) -> ClipSyncConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<ClipSyncConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_clip_sync(path: &Path, cfg: &ClipSyncConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create clip_sync dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write clip_sync.json: {e}"))
}

pub fn is_sensitive_app(window_title_or_app: &str) -> bool {
    let low = window_title_or_app.to_ascii_lowercase();
    SENSITIVE_APPS.iter().any(|s| low.contains(s))
}

pub fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback() || o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
        }
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn enforces_lan_only_and_skips_password_managers() {
        assert!(is_lan_ip(IpAddr::from_str("127.0.0.1").unwrap()));
        assert!(is_lan_ip(IpAddr::from_str("192.168.1.42").unwrap()));
        assert!(is_lan_ip(IpAddr::from_str("10.0.0.5").unwrap()));
        assert!(!is_lan_ip(IpAddr::from_str("8.8.8.8").unwrap()));
        assert!(is_sensitive_app("1Password - Vault"));
        assert!(is_sensitive_app("Bitwarden"));
        assert!(!is_sensitive_app("Google Chrome"));
    }
}
