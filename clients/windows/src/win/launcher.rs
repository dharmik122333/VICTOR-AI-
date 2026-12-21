//! Windows OS launcher for `open "App or folder"` in Drive mode.
//! Blocks dangerous URI schemes (`file:`, `javascript:`, `vbscript:`, etc.),
//! delegates standard paths/exes/URLs to `ShellExecuteW`, and falls back to
//! `FOLDERID_AppsFolder` (`shell:AppsFolder\<AppID>`) for Microsoft Store / UWP
//! apps (such as WhatsApp) and Start Menu apps.

use std::sync::{Mutex, OnceLock};

use freefall_client_core::backend::OpenLauncher;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder, IApplicationActivationManager,
    IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

const BLOCKED_SCHEMES: &[&str] = &[
    "file:",
    "javascript:",
    "vbscript:",
    "data:",
    "ms-msdt:",
    "search-ms:",
    "cmd:",
    "powershell:",
    "ssh:",
];

pub struct WinLauncher;

fn resolve_alias(target: &str) -> &str {
    match target.trim().to_ascii_lowercase().as_str() {
        "notepad" => "notepad.exe",
        "calculator" | "calc" => "calc.exe",
        "paint" | "mspaint" => "mspaint.exe",
        "explorer" | "file explorer" => "explorer.exe",
        "wordpad" => "write.exe",
        "chrome" | "google chrome" => "chrome.exe",
        "edge" | "microsoft edge" => "msedge.exe",
        "vscode" | "vs code" | "code" => "code",
        "terminal" | "windows terminal" => "wt.exe",
        "settings" | "windows settings" => "ms-settings:",
        "store" | "microsoft store" => "ms-windows-store:",
        "whatsapp" => "whatsapp:",
        _ => target.trim(),
    }
}

fn validate_target(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("bad_command: invalid open target".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if BLOCKED_SCHEMES.iter().any(|s| lower.starts_with(s)) {
        return Err(format!("bad_command: unsafe target scheme blocked ({trimmed})"));
    }
    Ok(resolve_alias(trimmed).to_string())
}

unsafe fn take_pwstr(pw: PWSTR) -> Option<String> {
    unsafe {
        if pw.is_null() {
            return None;
        }
        let s = pw.to_string().ok();
        CoTaskMemFree(Some(pw.0 as *const _));
        s
    }
}

fn appsfolder_cache() -> &'static Mutex<Vec<(String, String)>> {
    static CACHE: OnceLock<Mutex<Vec<(String, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn match_appsfolder_cached(q: &str, entries: &[(String, String)]) -> Option<String> {
    let mut best: Option<(u8, usize, String)> = None;
    for (d_low, app_id) in entries {
        let rank = if d_low == q {
            Some(0u8)
        } else if d_low.starts_with(q) || d_low.split_whitespace().any(|w| w == q) {
            Some(1u8)
        } else if d_low.contains(q) {
            Some(2u8)
        } else {
            None
        };
        if let Some(r) = rank {
            let cand = (r, d_low.len(), app_id.clone());
            if best.as_ref().is_none_or(|b| (cand.0, cand.1) < (b.0, b.1)) {
                best = Some(cand);
            }
        }
    }
    best.map(|(_, _, id)| id)
}

/// Look up an installed desktop or Store app's `AppsFolder` AppID by display name.
/// Results are cached in memory so repeat launches are instant.
fn find_appsfolder_id(query: &str) -> Option<String> {
    let q = query.trim().trim_end_matches(".exe").to_ascii_lowercase();
    if q.is_empty() || q.contains('\\') || q.contains('/') || q.contains(':') {
        return None;
    }
    if let Ok(guard) = appsfolder_cache().lock()
        && !guard.is_empty()
        && let Some(hit) = match_appsfolder_cached(&q, &guard)
    {
        return Some(hit);
    }
    let mut entries = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(folder): Result<IShellItem, _> = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return None;
        };
        let Ok(enumerator): Result<IEnumShellItems, _> = folder.BindToHandler(None, &BHID_EnumItems) else {
            return None;
        };

        let mut items: [Option<IShellItem>; 1] = [None];
        let mut fetched = 0u32;
        while enumerator.Next(&mut items, Some(&mut fetched)).is_ok() && fetched > 0 {
            if let Some(item) = items[0].take()
                && let Ok(disp_pw) = item.GetDisplayName(SIGDN_NORMALDISPLAY)
                && let Some(disp) = take_pwstr(disp_pw)
                && let Ok(id_pw) = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                && let Some(app_id) = take_pwstr(id_pw)
            {
                entries.push((disp.trim().to_ascii_lowercase(), app_id));
            }
            fetched = 0;
        }
    }
    let hit = match_appsfolder_cached(&q, &entries);
    if !entries.is_empty()
        && let Ok(mut guard) = appsfolder_cache().lock()
    {
        *guard = entries;
    }
    hit
}

impl OpenLauncher for WinLauncher {
    fn open_target(&mut self, target: &str) -> Result<(), String> {
        let resolved = validate_target(target)?;
        let wtarget = HSTRING::from(resolved.as_str());
        // SAFETY: ShellExecuteW with "open" verb and validated target string.
        let res = unsafe { ShellExecuteW(None, w!("open"), &wtarget, None, None, SW_SHOWNORMAL) };
        if (res.0 as isize) > 32 {
            return Ok(());
        }
        if let Some(app_id) = find_appsfolder_id(target) {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if let Ok(mgr) =
                    CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)
                {
                    let wid = HSTRING::from(app_id.as_str());
                    if mgr.ActivateApplication(&wid, PCWSTR::null(), AO_NONE).is_ok() {
                        return Ok(());
                    }
                }
            }
            let arg = HSTRING::from(format!("shell:AppsFolder\\{app_id}"));
            let res2 = unsafe { ShellExecuteW(None, w!("open"), w!("explorer.exe"), &arg, None, SW_SHOWNORMAL) };
            if (res2.0 as isize) > 32 {
                return Ok(());
            }
        }
        Err(format!("bad_command: Windows could not open {resolved}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_schemes_and_resolves_aliases() {
        assert_eq!(validate_target("notepad").unwrap(), "notepad.exe");
        assert_eq!(validate_target("WhatsApp").unwrap(), "whatsapp:");
        assert_eq!(validate_target("vscode").unwrap(), "code");
        assert!(validate_target("cmd:calc").is_err());
        assert!(validate_target("powershell:whoami").is_err());
        assert!(validate_target("   ").is_err());
    }
}
