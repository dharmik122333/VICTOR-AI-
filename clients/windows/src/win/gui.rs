//! Native Windows Desktop GUI (`FreefallApp` equivalent):
//! - System Tray icon (`Shell_NotifyIconW`) + global hotkey (`Ctrl+Shift+Space`)
//! - Floating `CommandBox` (Prompt, Push-to-Talk mic, Live toggle, Mode & Target picker)
//! - Floating `ConfirmPill` (non-activating, 0.5 s grace lock, live countdown, Esc deny)
//! - Settings / Onboarding & History window (provider/decider/stt, Drive consent, replay)

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use freefall_client_core::backend::{Backends, OpenLauncher};
use freefall_client_core::owner;
use freefall_client_core::privacy::{CaptureScope, TargetBinding, private_display};
use freefall_client_core::protocol::{ConfirmReply, Mode};
use freefall_client_core::runner::FAKE_TARGET;
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DeleteDC, DeleteObject, DrawTextW, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    FF_SWISS, FW_NORMAL, FW_SEMIBOLD, FillRect, FrameRect, GdiFlush, GetDC, HBRUSH, HFONT, OUT_DEFAULT_PRECIS, ReleaseDC,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, ReleaseCapture,
    SetCapture, UnregisterHotKey, VK_RETURN,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_GETLBTEXT, CB_GETLBTEXTLEN,
    CB_RESETCONTENT, CB_SETCURSEL, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DispatchMessageW, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GetCursorPos,
    GetDlgItem, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GWLP_USERDATA, HICON, HWND_TOPMOST, ICON_BIG, ICON_SMALL,
    IDI_APPLICATION, IsDialogMessageW, IsWindowVisible, KillTimer, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT,
    LB_SETCURSEL, LoadIconW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PostMessageW, PostQuitMessage,
    RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETICON, WM_TIMER, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::brain;
use crate::clip_sync::{self, ClipSyncConfig};
use crate::context_reminders::{self, ContextReminderCommand, ContextRemindersFile, ContextWatcher};
use crate::defense;
use crate::doc_index::{self, DocIndex};
use crate::features::{self, BrowserAction, DocSearchCmd, FastLocalAction, TimerAction, WindowAction};
use crate::focus::{self, FocusCommand, FocusSession};
use crate::gui::{
    ConfirmPrompt, GuiCommand, GuiEvent, GuiSessionBridge, GuiSettings, HistoryItem, LIVE_PRESETS, OrbMood,
    PLANNER_PRESETS, STT_PRESETS, api_key_env_for_provider, append_history_to, brain_config_path,
    gui_history_path, gui_settings_path, home_dir, is_newer_version, load_history_from, load_settings_from,
    save_settings_to, write_brain_toml_fields,
};
use crate::habits::{self, HabitsFile};
use crate::macros::{self, MacroCommand, MacroStore};
use crate::memory::{self, MemoryAction, MemoryFile, RoutineStep};
use crate::scenes::{self, SceneApp, SceneAudioSetting, SceneCommand, ScenesFile, WorkspaceScene};
use crate::sfx::{self, SfxCue, SoundPack};
use crate::undo::{self, UndoAction, UndoStack};
use crate::voice_gate::{self, VoiceGate};
use crate::win;
use crate::win::audio::{WinAudio, global_mic_level, set_main_voice_gate};
use crate::win::launcher::WinLauncher;
use crate::win::monitor::Monitor;
use crate::win::overlay::WinOverlayWindow;
use crate::win::probe;

const WM_APP_TRAY: u32 = WM_APP + 10;
const WM_APP_WORKER_EVENT: u32 = WM_APP + 11;
const HOTKEY_TOGGLE_ID: i32 = 1;
const TRAY_UID: u32 = 1;
const CONFIRM_TICK_TIMER: usize = 201;
const ORB_PULSE_TIMER: usize = 202;
const CAPTION_HIDE_TIMER: usize = 203;
const ACTIVE_TIMER_TICK: usize = 204;
const TELEMETRY_TIMER: usize = 205;
const WM_DROPFILES_MSG: u32 = 0x0233;
const ORB_SIZE: i32 = 96;
const CAPTION_W: i32 = 420;
const CAPTION_H: i32 = 34;
const LOGO_64_BGRA: &[u8] = include_bytes!("../../assets/victor_logo_64.bgra");
const LOGO_16_BGRA: &[u8] = include_bytes!("../../assets/victor_logo_16.bgra");

// Control IDs
const IDC_PROMPT_EDIT: isize = 1001;
const IDC_SEND_BTN: isize = 1002;
const IDC_MIC_BTN: isize = 1003;
const IDC_LIVE_BTN: isize = 1004;
const IDC_MODE_COMBO: isize = 1005;
const IDC_TARGET_COMBO: isize = 1006;
const IDC_CLEAR_BTN: isize = 1007;
const IDC_STOP_BTN: isize = 1008;
const IDC_SETTINGS_BTN: isize = 1009;
const IDC_HISTORY_BTN: isize = 1010;
const IDC_LOG_VIEW: isize = 1011;
const IDC_STATUS_LBL: isize = 1012;

const IDC_CONFIRM_TEXT: isize = 1101;
const IDC_CONFIRM_APPROVE: isize = 1102;
const IDC_CONFIRM_DENY: isize = 1103;
const IDC_CONFIRM_TIMER_LBL: isize = 1104;

const IDC_SET_PROVIDER: isize = 1201;
const IDC_SET_DECIDER: isize = 1202;
const IDC_SET_STT: isize = 1203;
const IDC_SET_DRIVE_CHK: isize = 1204;
const IDC_SET_DRAWVIS_CHK: isize = 1205;
const IDC_SET_SPEAK_CHK: isize = 1206;
const IDC_SET_SAVE_BTN: isize = 1207;
const IDC_HIST_LIST: isize = 1208;
const IDC_HIST_REPLAY_BTN: isize = 1209;
const IDC_SET_CONFIRM_CHK: isize = 1214;
const IDC_SET_LIVE_PROVIDER: isize = 1215;
const IDC_SET_APIKEY: isize = 1216;
const IDC_SET_GETKEY_BTN: isize = 1219;
const IDC_SET_SHORTCUT_BTN: isize = 1220;
const IDC_SET_KEYSTATUS: isize = 1221;
const IDC_SET_TESTKEY_BTN: isize = 1222;
const IDC_SET_UPDATE_BTN: isize = 1223;
const IDC_SET_VOICE_BTN: isize = 1224;
const IDC_SET_STARTUP_CHK: isize = 1225;
const IDC_SET_WAKE_CHK: isize = 1226;
const IDC_SET_OLLAMA_BTN: isize = 1227;
const IDC_SET_MEMORY_BTN: isize = 1228;
const IDC_CAPTION_TEXT: isize = 1301;

// Tray Menu IDs
const IDM_OPEN: usize = 2001;
const IDM_LIVE: usize = 2002;
const IDM_MODE_DRY: usize = 2003;
const IDM_MODE_BG: usize = 2004;
const IDM_MODE_DRIVE: usize = 2005;
const IDM_MODE_GUIDE: usize = 2006;
const IDM_CLEAR_DRAW: usize = 2007;
const IDM_PAUSE_DRAW: usize = 2008;
const IDM_DRAW_VIS: usize = 2009;
const IDM_SPEAK_LIVE: usize = 2010;
const IDM_SETTINGS: usize = 2011;
const IDM_STOP: usize = 2012;
const IDM_QUIT: usize = 2013;
const IDM_TOGGLE_BAR: usize = 2014;
const IDM_CLIPBOARD_SUM: usize = 2015;
const IDM_MEMORY: usize = 2016;
const IDM_UPLOAD_LOGO: usize = 2017;
const IDM_RESET_ORB: usize = 2018;
const IDM_THEME_DOOM: usize = 2019;
const IDM_THEME_CYAN: usize = 2020;
const IDM_THEME_CRIMSON: usize = 2021;
const IDM_THEME_GOLD: usize = 2022;
const IDM_THEME_VIOLET: usize = 2023;
const IDM_DROP_SUMMARIZE: usize = 2024;
const IDM_DROP_EXPLAIN: usize = 2025;
const IDM_DROP_EXTRACT: usize = 2026;
const IDM_DROP_OPEN: usize = 2027;
const IDM_DROP_COPY_PATH: usize = 2028;
const IDM_ERROR_SNIPER: usize = 2029;
const IDM_FOCUS_ARENA: usize = 2030;
const IDM_UNDO_LAST: usize = 2031;
const IDM_GHOST_GUIDE: usize = 2032;
const IDM_SFX_DOOM: usize = 2033;
const IDM_SFX_ARC: usize = 2034;
const IDM_SFX_MINIMAL: usize = 2035;
const IDM_SFX_OFF: usize = 2036;
const IDM_GHOST_PROTOCOL: usize = 2037;
const IDM_PRIVACY_SHIELD: usize = 2038;
const IDM_SYNC_WALLPAPER: usize = 2039;
const IDM_ELEM_DOOM: usize = 2040;
const IDM_ELEM_FIRE: usize = 2041;
const IDM_ELEM_WATER: usize = 2042;
const IDM_ELEM_LIGHTNING: usize = 2043;
const IDM_ELEM_WIND: usize = 2044;
const IDM_ELEM_EARTH: usize = 2045;
const IDM_SCENES: usize = 2046;
const IDM_CONTEXT_REMINDERS: usize = 2047;
const IDM_VOICE_PREVIEW_TOGGLE: usize = 2048;
const IDC_VP_EDIT: isize = 1401;
const IDC_VP_CONFIRM: isize = 1402;
const IDC_VP_CANCEL: isize = 1403;

// Standard Win32 style constants (avoid submodule import differences)
const BS_AUTOCHECKBOX_U32: u32 = 0x0003;
const BS_OWNERDRAW_U32: u32 = 0x000B;
const CBS_DROPDOWN_U32: u32 = 0x0002;
const CBS_DROPDOWNLIST_U32: u32 = 0x0003;
const LBS_NOTIFY_U32: u32 = 0x0001;
const EM_SETSEL_MSG: u32 = 0x00B1;
const EM_SCROLLCARET_MSG: u32 = 0x00B7;
const EM_REPLACESEL_MSG: u32 = 0x00C2;

// Doctor Doom emerald-steel palette (COLORREF is 0x00BBGGRR)
const CLR_BG_DARK: u32 = 0x0006_0804; // #040806
const CLR_BG_INPUT: u32 = 0x000E_1309; // #09130e
const CLR_BG_BTN: u32 = 0x0015_1D0E; // #0e1d15
const CLR_BG_BTN_PRESS: u32 = 0x0021_3117;
const CLR_ACCENT_ORANGE: u32 = 0x0046_A316; // #16a34a Doom emerald primary
const CLR_ACCENT_ORANGE_PRESS: u32 = 0x003D_8015; // #15803d
const CLR_ACCENT_GREEN: u32 = 0x005E_C522; // #22c55e (Live active / Approve)
const CLR_ACCENT_RED: u32 = 0x002A_22A6; // #a6222a (Stop / Deny)
const CLR_BORDER: u32 = 0x0026_331C; // #1c3326
const CLR_TEXT_MAIN: u32 = 0x00EE_F4EA; // #eaf4ee
const CLR_TEXT_MUTED: u32 = 0x009A_A88E; // #8ea89a

#[derive(Clone)]
enum ActiveTimerKind {
    Timer,
    Reminder,
    CloseApp(String),
}

#[derive(Clone)]
struct ActiveTimer {
    label: String,
    deadline: Instant,
    kind: ActiveTimerKind,
}

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[repr(C)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawFileTime {
    low: u32,
    high: u32,
}

impl RawFileTime {
    fn as_u64(self) -> u64 {
        (u64::from(self.high) << 32) | u64::from(self.low)
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    fn GetSystemTimes(
        lp_idle_time: *mut RawFileTime,
        lp_kernel_time: *mut RawFileTime,
        lp_user_time: *mut RawFileTime,
    ) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn DragAcceptFiles(hwnd: HWND, f_accept: i32);
    fn DragQueryFileW(hdrop: usize, i_file: u32, lpsz_file: *mut u16, cch: u32) -> u32;
    fn DragFinish(hdrop: usize);
}

#[derive(Clone, Copy, Default)]
struct TelemetrySnap {
    cpu_pct: u32,
    ram_pct: u32,
    ram_used_gb: f64,
    ram_total_gb: f64,
    battery_pct: Option<u8>,
    charging: bool,
}

fn sample_telemetry(prev_cpu: &mut Option<(u64, u64)>) -> TelemetrySnap {
    let mut snap = TelemetrySnap::default();
    unsafe {
        let mut mem = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        if GlobalMemoryStatusEx(&mut mem) != 0 {
            snap.ram_pct = mem.dw_memory_load;
            snap.ram_total_gb = mem.ull_total_phys as f64 / 1_073_741_824.0;
            snap.ram_used_gb = mem.ull_total_phys.saturating_sub(mem.ull_avail_phys) as f64 / 1_073_741_824.0;
        }
        let mut pwr = SystemPowerStatus {
            ac_line_status: 0,
            battery_flag: 0,
            battery_life_percent: 255,
            system_status_flag: 0,
            battery_life_time: 0,
            battery_full_life_time: 0,
        };
        if GetSystemPowerStatus(&mut pwr) != 0 {
            if pwr.battery_life_percent <= 100 {
                snap.battery_pct = Some(pwr.battery_life_percent);
            }
            snap.charging = pwr.ac_line_status == 1;
        }
        let (mut idle, mut kernel, mut user) = (RawFileTime::default(), RawFileTime::default(), RawFileTime::default());
        if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
            let i = idle.as_u64();
            let t = kernel.as_u64().saturating_add(user.as_u64());
            if let Some((pi, pt)) = *prev_cpu {
                let dt = t.saturating_sub(pt);
                let di = i.saturating_sub(pi);
                if let Some(pct) = dt.saturating_sub(di).saturating_mul(100).checked_div(dt) {
                    snap.cpu_pct = pct.min(100) as u32;
                }
            }
            *prev_cpu = Some((i, t));
        }
    }
    snap
}

fn format_telemetry(s: TelemetrySnap) -> String {
    let bat = match s.battery_pct {
        Some(b) if s.charging => format!(" · Battery {b}% (charging)"),
        Some(b) => format!(" · Battery {b}%"),
        None => String::new(),
    };
    format!(
        "CPU {}% · RAM {}% ({:.1}/{:.1} GB){bat}",
        s.cpu_pct, s.ram_pct, s.ram_used_gb, s.ram_total_gb
    )
}

fn close_app_now(app: &str) {
    use std::os::windows::process::CommandExt;
    let clean = app.trim().trim_end_matches(".exe");
    if clean.is_empty() {
        return;
    }
    let exe = match clean.to_ascii_lowercase().as_str() {
        "edge" | "microsoft edge" => "msedge.exe".to_string(),
        "google chrome" => "chrome.exe".to_string(),
        "vs code" | "vscode" => "Code.exe".to_string(),
        _ => format!("{clean}.exe"),
    };
    let _ = std::process::Command::new("taskkill")
        .args(["/IM", &exe, "/F"])
        .creation_flags(0x0800_0000)
        .spawn();
}

fn read_dropped_file_preview(path: &std::path::Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "txt" | "md" | "py" | "rs" | "js" | "ts" | "tsx" | "jsx" | "json" | "toml" | "yaml" | "yml" | "html" | "css" | "csv" | "log" | "xml"
    ) && let Ok(bytes) = std::fs::read(path)
    {
        return String::from_utf8_lossy(&bytes).chars().take(4000).collect();
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    format!("[Binary/media file: {} ({size} bytes)]", path.display())
}

unsafe fn show_dropped_file_menu(host_hwnd: HWND, orb_hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, IDM_DROP_SUMMARIZE, w!("Summarize Dropped File"));
        let _ = AppendMenuW(menu, MF_STRING, IDM_DROP_EXPLAIN, w!("Explain Code / Content"));
        let _ = AppendMenuW(menu, MF_STRING, IDM_DROP_EXTRACT, w!("Extract Key Points"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, IDM_DROP_OPEN, w!("Open File"));
        let _ = AppendMenuW(menu, MF_STRING, IDM_DROP_COPY_PATH, w!("Copy File Path"));

        let mut rc = RECT::default();
        let _ = GetWindowRect(orb_hwnd, &mut rc);
        let _ = SetForegroundWindow(host_hwnd);
        let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON, rc.left, rc.bottom + 4, None, host_hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

fn apply_window_action_win32(hwnd: HWND, wa: &WindowAction) {
    unsafe {
        if hwnd.0.is_null() {
            return;
        }
        let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
        let sh = GetSystemMetrics(SM_CYSCREEN).max(600);
        match wa {
            WindowAction::Center => {
                let w = (sw * 7) / 10;
                let h = (sh * 7) / 10;
                let _ = SetWindowPos(hwnd, None, (sw - w) / 2, (sh - h) / 2, w, h, SWP_NOZORDER);
            }
            WindowAction::SplitLeft70 => {
                let w = (sw * 7) / 10;
                let _ = SetWindowPos(hwnd, None, 0, 0, w, sh - 40, SWP_NOZORDER);
            }
            WindowAction::SplitRight30 => {
                let x = (sw * 7) / 10;
                let _ = SetWindowPos(hwnd, None, x, 0, sw - x, sh - 40, SWP_NOZORDER);
            }
            WindowAction::Maximize => {
                let _ = ShowWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE);
            }
            WindowAction::NextMonitor => {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                let target_x = if rc.left < sw { rc.left + sw } else { (rc.left - sw).max(0) };
                let _ = SetWindowPos(hwnd, None, target_x, rc.top.max(0), 0, 0, SWP_NOSIZE | SWP_NOZORDER);
            }
            _ => {}
        }
    }
}

fn startup_folder_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(home_dir)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup")
}

fn send_clip_udp(cfg: &ClipSyncConfig, text: &str) -> Result<(), String> {
    if !cfg.enabled {
        return Err("clipboard sync is disabled".into());
    }
    let addr: std::net::SocketAddr = cfg
        .peer_addr
        .parse()
        .map_err(|_| "invalid peer_addr in clip_sync.json (use IP:PORT)".to_string())?;
    if !clip_sync::is_lan_ip(addr.ip()) {
        return Err("refused non-LAN peer address".into());
    }
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let payload = format!("VICTOR_CLIP:{}:{}", cfg.pair_key, text);
    let bytes = payload.as_bytes();
    let capped = &bytes[..bytes.len().min(60_000)];
    sock.send_to(capped, addr).map_err(|e| e.to_string())?;
    Ok(())
}

#[link(name = "user32")]
unsafe extern "system" {
    fn LockWorkStation() -> i32;
    fn SystemParametersInfoW(ui_action: u32, ui_param: u32, pv_param: *mut core::ffi::c_void, f_win_ini: u32) -> i32;
    fn SetLayeredWindowAttributes(hwnd: HWND, cr_key: u32, b_alpha: u8, dw_flags: u32) -> i32;
}

const SPI_GETDESKWALLPAPER: u32 = 0x0073;
const LWA_ALPHA: u32 = 0x02;

fn trigger_ghost_protocol() {
    thread::spawn(|| {
        // 1. Mute system audio
        send_key_chord_now("mute");
        // 2. Minimize everything
        send_key_chord_now("win+d");
        thread::sleep(Duration::from_millis(60));
        // 3. Lock Windows immediately
        unsafe {
            let _ = LockWorkStation();
        }
    });
}

fn ensure_privacy_shield(st: &mut AppUiState, on: bool) {
    st.privacy_shield_on = on;
    unsafe {
        if on {
            let hwnd = if let Some(h) = st.hwnd_shield {
                h
            } else {
                let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
                let sh = GetSystemMetrics(SM_CYSCREEN).max(600);
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                let Ok(h) = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                        | windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0x0000_0020), // WS_EX_TRANSPARENT
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    sw,
                    sh,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                ) else {
                    return;
                };
                let _ = SetLayeredWindowAttributes(h, 0, 185, LWA_ALPHA);
                st.hwnd_shield = Some(h);
                h
            };
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            // Keep Victor's orb & caption pill above the shield.
            let _ = SetWindowPos(st.hwnd_orb, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let _ = SetWindowPos(st.hwnd_caption, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        } else if let Some(h) = st.hwnd_shield {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

fn current_wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 520];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr().cast(), 0) };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    (!path.is_empty() && std::path::Path::new(&path).is_file()).then_some(path)
}

fn sample_wallpaper_theme() -> Option<&'static str> {
    use std::os::windows::process::CommandExt;
    let wp = current_wallpaper_path()?;
    let exe = std::env::current_exe().ok()?;
    let py = brain::bundled_python(&exe)?;
    let script = r#"import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert('RGB').resize((32, 32))
px = list(im.getdata())
r = sum(p[0] for p in px) // len(px)
g = sum(p[1] for p in px) // len(px)
b = sum(p[2] for p in px) // len(px)
print(f"{r},{g},{b}")
"#;
    let out = std::process::Command::new(py)
        .args(["-I", "-B", "-c", script, &wp])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let mut parts = line.trim().split(',');
    let r: u8 = parts.next()?.parse().ok()?;
    let g: u8 = parts.next()?.parse().ok()?;
    let b: u8 = parts.next()?.parse().ok()?;
    Some(features::rgb_to_orb_theme(r, g, b))
}

fn write_remote_status(path: &std::path::Path, status: &str, title: &str) {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let payload = serde_json::json!({
        "status": status,
        "title": title,
        "updated_at_ms": ms,
    });
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, payload.to_string());
}

fn foreground_exe_name(hwnd: HWND) -> String {
    let pid = probe::pid_of(hwnd);
    if pid == 0 {
        return String::new();
    }
    probe::image_path(pid)
        .and_then(|p| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default()
}

fn restore_scene_best_effort(st: &mut AppUiState, name: &str) {
    let Some(scene) = st.scenes.get(name).cloned() else {
        st.show_caption(&format!("Scene '{name}' not found"));
        st.push_log(&format!("scene restore failed: '{name}' not found"));
        return;
    };
    let mut launcher = WinLauncher;
    let mut ok_count = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for app in &scene.apps {
        match launcher.open_target(&app.target) {
            Ok(()) => {
                ok_count += 1;
                if let Some(rect) = &app.rect {
                    let needle = app
                        .window_match
                        .clone()
                        .unwrap_or_else(|| app.target.clone())
                        .to_ascii_lowercase();
                    let rx = rect.x;
                    let ry = rect.y;
                    let rw = rect.w;
                    let rh = rect.h;
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(650));
                        for (wh, info) in probe::windows() {
                            let h = HWND(wh as _);
                            let title = unsafe { get_window_text_string(h) }.to_ascii_lowercase();
                            let exe = probe::image_path(info.owner.pid)
                                .unwrap_or_default()
                                .to_ascii_lowercase();
                            if title.contains(&needle) || exe.contains(&needle) {
                                unsafe {
                                    let _ = SetWindowPos(h, None, rx, ry, rw, rh, SWP_NOZORDER);
                                }
                                break;
                            }
                        }
                    });
                }
            }
            Err(e) => failures.push(format!("{}: {e}", app.target)),
        }
    }
    if let Some(audio) = scene.audio {
        match audio {
            SceneAudioSetting::Mute => send_key_chord_now("mute"),
            SceneAudioSetting::Unmute => {
                // vol_up + vol_down reliably clears mute without changing volume level.
                send_key_chord_now("volumeup");
                send_key_chord_now("volumedown");
            }
        }
    }
    let summary = if failures.is_empty() {
        format!("Scene '{}' restored ({ok_count} app(s))", scene.name)
    } else {
        format!(
            "Scene '{}' partial ({ok_count} ok, {} failed)",
            scene.name,
            failures.len()
        )
    };
    for f in failures {
        st.push_log(&format!("scene warning: {f}"));
    }
    st.orb_mood = OrbMood::Success;
    st.show_orb();
    st.show_caption(&summary);
    st.push_log(&summary);
    write_remote_status(&st.remote_status_path, "idle", &summary);
}

unsafe extern "system" fn voice_preview_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false)
            }
            WM_CTLCOLOREDIT => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), true),
            WM_DRAWITEM => draw_victor_button(st, lparam),
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as isize;
                if id == IDC_VP_CONFIRM {
                    let edited = GetDlgItem(Some(hwnd), IDC_VP_EDIT as i32)
                        .map(|h| get_window_text_string(h).trim().to_string())
                        .unwrap_or_default();
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    if edited.is_empty() {
                        st.show_caption("Voice preview empty — cancelled");
                        st.push_log("voice preview: empty transcript, nothing run");
                    } else {
                        execute_command_text(st, edited);
                    }
                } else if id == IDC_VP_CANCEL {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    st.show_caption("Voice action cancelled");
                    st.push_log("voice preview: cancelled by user");
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn show_voice_preview(st: &mut AppUiState, transcript: &str) {
    let trimmed = transcript.trim();
    if trimmed.is_empty() {
        st.show_caption("Voice recognition returned empty text");
        st.push_log("voice preview: empty/failed recognition");
        return;
    }
    unsafe {
        if st.hwnd_voice_preview.is_none() {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(voice_preview_proc),
                hInstance: hinst.into(),
                hbrBackground: st.bg_brush,
                lpszClassName: w!("FreefallVoicePreviewWnd"),
                ..Default::default()
            };
            let _ = RegisterClassExW(&cls);
            let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("FreefallVoicePreviewWnd"),
                w!("Voice Preview — Confirm Action"),
                WS_POPUP | WS_CAPTION | WS_SYSMENU,
                (sw - 440) / 2,
                128,
                440,
                148,
                None,
                None,
                Some(hinst.into()),
                None,
            ) else {
                return;
            };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, st as *mut AppUiState as isize);
            let _ = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                14,
                14,
                396,
                32,
                Some(hwnd),
                Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_VP_EDIT as _)),
                Some(hinst.into()),
                None,
            );
            let _ = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Confirm (Run)"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW_U32),
                190,
                60,
                116,
                32,
                Some(hwnd),
                Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_VP_CONFIRM as _)),
                Some(hinst.into()),
                None,
            );
            let _ = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Cancel"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW_U32),
                316,
                60,
                94,
                32,
                Some(hwnd),
                Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_VP_CANCEL as _)),
                Some(hinst.into()),
                None,
            );
            st.hwnd_voice_preview = Some(hwnd);
        }
        if let Some(hwnd) = st.hwnd_voice_preview {
            if let Ok(edit) = GetDlgItem(Some(hwnd), IDC_VP_EDIT as i32) {
                let s = HSTRING::from(trimmed);
                let _ = SetWindowTextW(edit, &s);
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

struct AppUiState {
    settings: GuiSettings,
    settings_path: PathBuf,
    toml_path: PathBuf,
    history_path: PathBuf,
    memory_path: PathBuf,
    memory: MemoryFile,
    history: Vec<HistoryItem>,
    cmd_tx: Sender<GuiCommand>,
    ev_tx: Sender<GuiEvent>,
    ev_rx: Receiver<GuiEvent>,
    confirm_replies: Arc<Mutex<VecDeque<ConfirmReply>>>,
    active_confirm: Option<ConfirmPrompt>,
    mic_holding: bool,
    live_on: bool,
    draw_paused: bool,
    hid_for_drive: bool,
    last_request: Option<String>,
    last_reply: String,
    status_text: String,

    hwnd_host: HWND,
    hwnd_cmd: HWND,
    hwnd_confirm: HWND,
    hwnd_settings: HWND,
    hwnd_orb: HWND,
    hwnd_caption: HWND,

    orb_phase: u32,
    orb_timer_ms: std::cell::Cell<u32>,
    orb_user_speaking: bool,
    orb_model_speaking: bool,
    orb_mood: OrbMood,
    custom_logo_bgra: Option<Vec<u8>>,
    orb_drag: Option<(POINT, POINT)>,
    wake_hits: u32,
    timers: Vec<ActiveTimer>,
    prev_cpu: Option<(u64, u64)>,
    high_cpu_hits: u32,
    last_nudge_cpu: Option<Instant>,
    last_nudge_ram: Option<Instant>,
    last_nudge_bat: Option<Instant>,
    last_dropped_file: Option<PathBuf>,
    voice_gate: VoiceGate,
    voiceprint_path: PathBuf,
    habits: HabitsFile,
    habits_path: PathBuf,
    suggested_app: Option<(String, Instant)>,
    doc_index: DocIndex,
    doc_index_path: PathBuf,
    macros: MacroStore,
    macros_path: PathBuf,
    recording_macro: Option<(String, Vec<String>)>,
    clip_sync: ClipSyncConfig,
    clip_sync_path: PathBuf,
    layouts_path: PathBuf,
    startup_baseline_path: PathBuf,
    undo_stack: UndoStack,
    focus_session: Option<FocusSession>,
    hwnd_shield: Option<HWND>,
    privacy_shield_on: bool,
    last_caption_text: std::cell::RefCell<String>,
    hwnd_voice_preview: Option<HWND>,
    scenes: ScenesFile,
    scenes_path: PathBuf,
    context_reminders: ContextRemindersFile,
    context_reminders_path: PathBuf,
    context_watcher: ContextWatcher,
    remote_status_path: PathBuf,

    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    font_ui: HFONT,
    font_bold: HFONT,
    app_icon: HICON,
    owns_icon: bool,
}

impl AppUiState {
    fn sync_tray_tip(&self) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd_host,
            uID: TRAY_UID,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        let app = if self.settings.app_name.trim().is_empty() {
            "Victor"
        } else {
            self.settings.app_name.trim()
        };
        let tip = format!("{app} ({}) - {}", self.settings.mode, self.status_text);
        copy_wide(&tip, &mut nid.szTip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn sync_live_button(&self) {
        unsafe {
            if let Ok(btn) = GetDlgItem(Some(self.hwnd_cmd), IDC_LIVE_BTN as i32) {
                let label = HSTRING::from(if self.live_on { "Stop Live" } else { "Live" });
                let _ = SetWindowTextW(btn, &label);
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(btn), None, false);
            }
        }
    }

    fn restore_after_drive(&mut self) {
        if self.hid_for_drive {
            self.hid_for_drive = false;
            if !self.live_on {
                unsafe {
                    let _ = ShowWindow(self.hwnd_cmd, SW_SHOWNA);
                }
            }
        }
    }

    fn show_caption(&self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        unsafe {
            if let Ok(lbl) = GetDlgItem(Some(self.hwnd_caption), IDC_CAPTION_TEXT as i32) {
                let mut shown = trimmed.to_string();
                if shown.chars().count() > 68 {
                    shown = shown.chars().take(65).collect::<String>() + "...";
                }
                if *self.last_caption_text.borrow() != shown {
                    *self.last_caption_text.borrow_mut() = shown.clone();
                    let s = HSTRING::from(shown.as_str());
                    let _ = SetWindowTextW(lbl, &s);
                }
            }
            if !IsWindowVisible(self.hwnd_caption).as_bool() {
                let mut rc = RECT::default();
                let _ = GetWindowRect(self.hwnd_orb, &mut rc);
                let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
                let x = (rc.left + ORB_SIZE / 2 - CAPTION_W / 2).clamp(12, (sw - CAPTION_W - 12).max(12));
                let y = rc.bottom + 6;
                let _ = SetWindowPos(
                    self.hwnd_caption,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    CAPTION_W,
                    CAPTION_H,
                    SWP_NOACTIVATE,
                );
                let _ = ShowWindow(self.hwnd_caption, SW_SHOWNA);
            }
            let _ = SetTimer(Some(self.hwnd_caption), CAPTION_HIDE_TIMER, 3500, None);
        }
    }

    fn show_orb(&self) {
        render_orb_layered(self);
        unsafe {
            if !IsWindowVisible(self.hwnd_orb).as_bool() {
                let _ = SetWindowPos(
                    self.hwnd_orb,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    ORB_SIZE,
                    ORB_SIZE,
                    SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            let active_speak = self.orb_model_speaking || self.orb_user_speaking || self.mic_holding;
            let elem_anim = self.settings.orb_element != "doom";
            let want_ms = if active_speak {
                100
            } else if elem_anim {
                130
            } else if self.live_on || self.settings.auto_wake_on_speech {
                200
            } else {
                0
            };
            if self.orb_timer_ms.get() != want_ms {
                self.orb_timer_ms.set(want_ms);
                if want_ms == 0 {
                    let _ = KillTimer(Some(self.hwnd_orb), ORB_PULSE_TIMER);
                } else {
                    let _ = SetTimer(Some(self.hwnd_orb), ORB_PULSE_TIMER, want_ms, None);
                }
            }
        }
    }

    fn enter_live_orb(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd_cmd, SW_HIDE);
            let _ = ShowWindow(self.hwnd_settings, SW_HIDE);
        }
        self.show_orb();
    }

    fn set_status_only(&self, status: &str) {
        unsafe {
            if let Ok(lbl) = GetDlgItem(Some(self.hwnd_cmd), IDC_STATUS_LBL as i32) {
                let s = HSTRING::from(status);
                let _ = SetWindowTextW(lbl, &s);
            }
        }
    }

    fn push_log(&self, line: &str) {
        unsafe {
            self.set_status_only(self.status_text.as_str());
            if let Ok(edit) = GetDlgItem(Some(self.hwnd_cmd), IDC_LOG_VIEW as i32) {
                let len = GetWindowTextLengthW(edit);
                if len > 10_000 {
                    let mut cur = vec![0u16; (len as usize) + 1];
                    GetWindowTextW(edit, &mut cur);
                    let prev = String::from_utf16_lossy(&cur[..len as usize]);
                    let keep_from = prev.len().saturating_sub(7000);
                    let tail = prev[keep_from..]
                        .find('\n')
                        .map_or(&prev[keep_from..], |i| &prev[keep_from + i + 1..]);
                    let combined = format!("{tail}\r\n{line}");
                    let s = HSTRING::from(combined.as_str());
                    let _ = SetWindowTextW(edit, &s);
                    SendMessageW(edit, EM_SETSEL_MSG, Some(WPARAM(usize::MAX)), Some(LPARAM(-1)));
                    SendMessageW(edit, EM_SCROLLCARET_MSG, Some(WPARAM(0)), Some(LPARAM(0)));
                    return;
                }
                let chunk = if len == 0 {
                    line.to_string()
                } else {
                    format!("\r\n{line}")
                };
                let s = HSTRING::from(chunk.as_str());
                SendMessageW(edit, EM_SETSEL_MSG, Some(WPARAM(len as usize)), Some(LPARAM(len as isize)));
                SendMessageW(edit, EM_REPLACESEL_MSG, Some(WPARAM(0)), Some(LPARAM(s.as_ptr() as isize)));
                SendMessageW(edit, EM_SCROLLCARET_MSG, Some(WPARAM(0)), Some(LPARAM(0)));
            }
        }
    }

    fn refresh_targets_combo(&self) {
        unsafe {
            let Ok(combo) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(self.hwnd_cmd), IDC_TARGET_COMBO as i32) else {
                return;
            };
            SendMessageW(combo, CB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            let full = HSTRING::from("Full Screen");
            SendMessageW(combo, CB_ADDSTRING, Some(WPARAM(0)), Some(LPARAM(full.as_ptr() as isize)));

            let mut names: Vec<String> = Vec::new();
            for winfo in probe::raw_windows() {
                if !winfo.visible {
                    continue;
                }
                let pid = probe::owner_of(probe::hwnd(winfo.hwnd)).0;
                if let Some(p) = probe::image_path(pid)
                    && let Some(stem) = std::path::Path::new(&p).file_stem().and_then(|s| s.to_str())
                {
                    let lower = stem.to_ascii_lowercase();
                    if !matches!(lower.as_str(), "freefall-windows" | "windowsterminal" | "applicationframehost")
                        && !names.iter().any(|n| n.eq_ignore_ascii_case(stem))
                    {
                        names.push(stem.to_string());
                    }
                }
            }
            let mut sel = 0usize;
            for (idx, name) in names.iter().enumerate() {
                let s = HSTRING::from(name.as_str());
                SendMessageW(combo, CB_ADDSTRING, Some(WPARAM(0)), Some(LPARAM(s.as_ptr() as isize)));
                if self.settings.private_app.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(name)) {
                    sel = idx + 1;
                }
            }
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(sel)), Some(LPARAM(0)));
        }
    }

    fn show_command_box(&self) {
        self.refresh_targets_combo();
        unsafe {
            let _ = ShowWindow(self.hwnd_cmd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd_cmd);
        }
    }

    fn sync_key_status(&self) {
        let needed = api_key_env_for_provider(&self.settings.provider)
            .or_else(|| api_key_env_for_provider(&self.settings.live_provider));
        let msg = match needed {
            Some(var) if std::env::var(var).is_ok_and(|v| !v.trim().is_empty()) => {
                format!("{var}: set")
            }
            Some(var) => format!("{var}: not set"),
            None => "Local / no key needed".into(),
        };
        unsafe {
            if let Ok(lbl) = GetDlgItem(Some(self.hwnd_settings), IDC_SET_KEYSTATUS as i32) {
                let s = HSTRING::from(msg.as_str());
                let _ = SetWindowTextW(lbl, &s);
            }
        }
    }

    fn show_settings(&mut self) {
        self.sync_key_status();
        unsafe {
            self.history = load_history_from(&self.history_path);
            if let Ok(lb) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(self.hwnd_settings), IDC_HIST_LIST as i32) {
                SendMessageW(lb, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
                for item in &self.history {
                    let row = format!("[{}] ({}) {} -> {}", item.timestamp, item.mode, item.request, item.status);
                    let w = HSTRING::from(row.as_str());
                    SendMessageW(lb, LB_ADDSTRING, Some(WPARAM(0)), Some(LPARAM(w.as_ptr() as isize)));
                }
                if !self.history.is_empty() {
                    SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(0)), Some(LPARAM(0)));
                }
            }
            let _ = ShowWindow(self.hwnd_settings, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd_settings);
        }
    }

    fn show_confirm(&mut self, prompt: ConfirmPrompt) {
        self.active_confirm = Some(prompt.clone());
        unsafe {
            if let Ok(lbl) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(self.hwnd_confirm), IDC_CONFIRM_TEXT as i32) {
                let s = HSTRING::from(prompt.summary.as_str());
                let _ = SetWindowTextW(lbl, &s);
            }
            if let Ok(btn) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(self.hwnd_confirm), IDC_CONFIRM_APPROVE as i32) {
                let _ = EnableWindow(btn, false);
            }
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let pw = 420;
            let ph = 136;
            let _ = SetWindowPos(
                self.hwnd_confirm,
                Some(HWND_TOPMOST),
                (sw - pw) / 2,
                sh - ph - 72,
                pw,
                ph,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.hwnd_confirm, SW_SHOWNA);
            let _ = SetTimer(Some(self.hwnd_confirm), CONFIRM_TICK_TIMER, 100, None);
        }
    }

    fn resolve_confirm(&mut self, approved: bool) {
        let Some(p) = self.active_confirm.take() else {
            return;
        };
        if approved && !p.can_approve() {
            // Re-instate during 0.5 s grace window: accidental/early clicks are ignored.
            self.active_confirm = Some(p);
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd_confirm), CONFIRM_TICK_TIMER);
            let _ = ShowWindow(self.hwnd_confirm, SW_HIDE);
        }
        if let Ok(mut q) = self.confirm_replies.lock() {
            q.push_back(ConfirmReply {
                confirm_id: p.confirm_id,
                approved,
            });
        }
    }

    fn send_session_config(&self) {
        let _ = save_settings_to(&self.settings_path, &self.settings);
        let _ = self.cmd_tx.send(GuiCommand::ConfigureSession {
            mode: self.settings.parsed_mode(),
            private_app: self.settings.private_app.clone(),
            drive_consent: self.settings.drive_consent,
            drawings_visible: self.settings.drawings_visible,
            speak_live: self.settings.speak_live,
            confirmations: self.settings.confirmations,
        });
        self.sync_tray_tip();
    }
}

pub fn run_gui(brain_url: &str, initial_mode: Mode, initial_private: Option<String>) -> Result<(), String> {
    unsafe {
        // Must run before ANY GetSystemMetrics or CreateWindowExW in this process,
        // otherwise Windows locks --gui into DPI-unaware scaling (1536x864 on 125%
        // displays) while WGC captures physical pixels, shifting every click!
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let home = home_dir();
    let settings_path = gui_settings_path(&home);
    let toml_path = brain_config_path(&home);
    let history_path = gui_history_path(&home);
    let mem_path = memory::memory_path(&home);
    let memory = memory::load_or_init_memory(&mem_path);
    let mut settings = load_settings_from(&settings_path);
    settings.mode = initial_mode.as_str().into();
    if initial_private.is_some() {
        settings.private_app = initial_private;
    }

    let (cmd_tx, cmd_rx) = mpsc::channel::<GuiCommand>();
    let (ev_tx, ev_rx) = mpsc::channel::<GuiEvent>();
    let confirm_replies = Arc::new(Mutex::new(VecDeque::new()));

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        register_class(w!("FreefallGuiHost"), Some(host_proc), hinst.into());
        register_class(w!("FreefallCmdBox"), Some(cmd_proc), hinst.into());
        register_class(w!("FreefallConfirmPill"), Some(confirm_proc), hinst.into());
        register_class(w!("FreefallSettingsWnd"), Some(settings_proc), hinst.into());
        register_class(w!("FreefallLogoOrb"), Some(orb_proc), hinst.into());
        register_class(w!("FreefallCaptionPill"), Some(caption_proc), hinst.into());

        let hwnd_host = CreateWindowExW(
            Default::default(),
            w!("FreefallGuiHost"),
            w!("Victor"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("host window: {e}"))?;

        let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
        let sh = GetSystemMetrics(SM_CYSCREEN).max(600);
        let cw = 520;
        let ch = 280;
        let hwnd_cmd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("FreefallCmdBox"),
            w!("Victor"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            (sw - cw - 16).max(0),
            (sh - ch - 56).max(0),
            cw,
            ch,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("command box: {e}"))?;

        let hwnd_confirm = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("FreefallConfirmPill"),
            w!("Confirm Action"),
            WS_POPUP | WS_BORDER,
            (sw - 420) / 2,
            sh - 208,
            420,
            136,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("confirm pill: {e}"))?;

        let hwnd_settings = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("FreefallSettingsWnd"),
            w!("Victor Setup & History"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            (sw - 560) / 2,
            ((sh - 640) / 2 - 20).max(20),
            560,
            640,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("settings window: {e}"))?;

        apply_dark_chrome(hwnd_cmd);
        apply_dark_chrome(hwnd_confirm);
        apply_dark_chrome(hwnd_settings);

        let orb_x = settings.orb_x.unwrap_or((sw - ORB_SIZE) / 2);
        let orb_y = settings.orb_y.unwrap_or(12);
        let hwnd_orb = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("FreefallLogoOrb"),
            w!("Victor Orb"),
            WS_POPUP,
            orb_x,
            orb_y,
            ORB_SIZE,
            ORB_SIZE,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("logo orb: {e}"))?;

        let hwnd_caption = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("FreefallCaptionPill"),
            w!("Victor Caption"),
            WS_POPUP | WS_BORDER,
            (sw - CAPTION_W) / 2,
            106,
            CAPTION_W,
            CAPTION_H,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("caption pill: {e}"))?;
        apply_dark_chrome(hwnd_caption);

        let font_ui = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            FF_SWISS.0 as u32,
            w!("Segoe UI"),
        );
        let font_bold = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            FF_SWISS.0 as u32,
            w!("Segoe UI"),
        );
        let bg_brush = CreateSolidBrush(COLORREF(CLR_BG_DARK));
        let input_brush = CreateSolidBrush(COLORREF(CLR_BG_INPUT));
        let (app_icon, owns_icon) = load_or_create_victor_icon(hinst.into());
        for w in [hwnd_cmd, hwnd_settings] {
            SendMessageW(w, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(app_icon.0 as isize)));
            SendMessageW(w, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(app_icon.0 as isize)));
        }

        build_cmd_controls(hwnd_cmd, hinst.into(), font_ui, font_bold, &settings);
        build_confirm_controls(hwnd_confirm, hinst.into(), font_ui, font_bold);
        build_settings_controls(hwnd_settings, hinst.into(), font_ui, font_bold, &settings);
        child(
            hwnd_caption,
            hinst.into(),
            w!("STATIC"),
            "",
            0x0001 /* SS_CENTER */,
            10,
            7,
            CAPTION_W - 20,
            20,
            IDC_CAPTION_TEXT,
            font_bold,
        );

        let history = load_history_from(&history_path);
        let custom_logo_bgra = settings
            .custom_logo_path
            .as_deref()
            .and_then(decode_logo_to_bgra64);
        let home = home_dir();
        let voiceprint_path = voice_gate::voiceprint_path(&home);
        let mut vp = voice_gate::load_voice_profile(&voiceprint_path);
        vp.enabled = settings.main_voice_only;
        set_main_voice_gate(vp.enabled, vp.min_rms);
        let habits_path = habits::habits_path(&home);
        let doc_index_path = doc_index::index_path(&home);
        let macros_path = macros::macros_path(&home);
        let clip_sync_path = clip_sync::clip_sync_path(&home);
        let layouts_path = home.join(".freefall").join("layouts.json");
        let scenes_path = scenes::scenes_path(&home);
        let context_reminders_path = context_reminders::context_reminders_path(&home);
        let remote_status_path = home.join(".freefall").join("remote-status.json");
        write_remote_status(&remote_status_path, "idle", "Ready");
        let startup_baseline_path = defense::startup_baseline_path(&home);
        if defense::load_baseline(&startup_baseline_path).is_none() {
            let cur = defense::list_startup_items(&startup_folder_path());
            let _ = defense::save_baseline(&startup_baseline_path, &cur);
        }

        let state = Box::new(AppUiState {
            settings: settings.clone(),
            settings_path,
            toml_path,
            history_path,
            memory_path: mem_path,
            memory,
            history,
            cmd_tx: cmd_tx.clone(),
            ev_tx: ev_tx.clone(),
            ev_rx,
            confirm_replies: Arc::clone(&confirm_replies),
            active_confirm: None,
            mic_holding: false,
            live_on: false,
            draw_paused: false,
            hid_for_drive: false,
            last_request: None,
            last_reply: String::new(),
            status_text: "Connecting...".into(),
            hwnd_host,
            hwnd_cmd,
            hwnd_confirm,
            hwnd_settings,
            hwnd_orb,
            hwnd_caption,
            orb_phase: 0,
            orb_timer_ms: std::cell::Cell::new(0),
            orb_user_speaking: false,
            orb_model_speaking: false,
            orb_mood: OrbMood::Idle,
            custom_logo_bgra,
            orb_drag: None,
            wake_hits: 0,
            timers: Vec::new(),
            prev_cpu: None,
            high_cpu_hits: 0,
            last_nudge_cpu: None,
            last_nudge_ram: None,
            last_nudge_bat: None,
            last_dropped_file: None,
            voice_gate: VoiceGate::new(vp),
            voiceprint_path,
            habits: habits::load_habits(&habits_path),
            habits_path,
            suggested_app: None,
            doc_index: doc_index::load_index(&doc_index_path),
            doc_index_path,
            macros: macros::load_macros(&macros_path),
            macros_path,
            recording_macro: None,
            clip_sync: clip_sync::load_clip_sync(&clip_sync_path),
            clip_sync_path,
            layouts_path,
            startup_baseline_path,
            undo_stack: UndoStack::default(),
            focus_session: None,
            hwnd_shield: None,
            privacy_shield_on: false,
            last_caption_text: std::cell::RefCell::new(String::new()),
            hwnd_voice_preview: None,
            scenes: scenes::load_scenes(&scenes_path),
            scenes_path,
            context_reminders: context_reminders::load_context_reminders(&context_reminders_path),
            context_reminders_path,
            context_watcher: ContextWatcher::default(),
            remote_status_path,
            bg_brush,
            input_brush,
            font_ui,
            font_bold,
            app_icon,
            owns_icon,
        });
        let raw_ptr = Box::into_raw(state) as isize;
        SetWindowLongPtrW(hwnd_host, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_cmd, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_confirm, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_settings, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_orb, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_caption, GWLP_USERDATA, raw_ptr);

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd_host,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: app_icon,
            ..Default::default()
        };
        copy_wide("Victor - Starting...", &mut nid.szTip);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        let _ = RegisterHotKey(
            Some(hwnd_host),
            HOTKEY_TOGGLE_ID,
            HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
            0x20, // VK_SPACE
        );

        let host_raw = hwnd_host.0 as isize;
        let worker_brain = brain_url.to_string();
        let worker_replies = Arc::clone(&confirm_replies);
        let worker_handle = thread::Builder::new()
            .name("freefall-win-session".into())
            .spawn(move || run_session_worker(worker_brain, settings, cmd_rx, ev_tx, worker_replies, host_raw))
            .map_err(|e| format!("session worker: {e}"))?;

        let ui = &*(raw_ptr as *const AppUiState);
        DragAcceptFiles(hwnd_orb, 1);
        let _ = SetTimer(Some(hwnd_host), ACTIVE_TIMER_TICK, 1000, None);
        let _ = SetTimer(Some(hwnd_host), TELEMETRY_TIMER, 15_000, None);
        ui.sync_key_status();
        ui.show_orb();
        ui.show_command_box();
        if !ui.settings.onboarded {
            let _ = ShowWindow(hwnd_settings, SW_SHOW);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_KEYDOWN
                && msg.wParam.0 == usize::from(VK_RETURN.0)
                && let Ok(edit) = GetDlgItem(Some(hwnd_cmd), IDC_PROMPT_EDIT as i32)
                && msg.hwnd == edit
            {
                let _ = PostMessageW(Some(hwnd_cmd), WM_COMMAND, WPARAM(IDC_SEND_BTN as usize), LPARAM(0));
                continue;
            }
            let active = GetForegroundWindow();
            if (active == hwnd_cmd && IsDialogMessageW(hwnd_cmd, &msg).as_bool())
                || (active == hwnd_settings && IsDialogMessageW(hwnd_settings, &msg).as_bool())
            {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = cmd_tx.send(GuiCommand::Quit);
        let _ = UnregisterHotKey(Some(hwnd_host), HOTKEY_TOGGLE_ID);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = worker_handle.join();
        let owned = Box::from_raw(raw_ptr as *mut AppUiState);
        let _ = DeleteObject(owned.bg_brush.into());
        let _ = DeleteObject(owned.input_brush.into());
        let _ = DeleteObject(owned.font_ui.into());
        let _ = DeleteObject(owned.font_bold.into());
        if owned.owns_icon && !owned.app_icon.is_invalid() {
            let _ = DestroyIcon(owned.app_icon);
        }
    }
    Ok(())
}

fn copy_wide(text: &str, dst: &mut [u16]) {
    dst.fill(0);
    let limit = dst.len().saturating_sub(1);
    for (d, u) in dst.iter_mut().take(limit).zip(text.encode_utf16()) {
        *d = u;
    }
}

unsafe fn register_class(name: PCWSTR, proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>, hinst: windows::Win32::Foundation::HINSTANCE) {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc,
        hInstance: hinst,
        lpszClassName: name,
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn child(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    cls: PCWSTR,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: isize,
    font: HFONT,
) -> HWND {
    let ht = HSTRING::from(text);
    unsafe {
        let hw = CreateWindowExW(
            Default::default(),
            cls,
            &ht,
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(id as _)),
            Some(hinst),
            None,
        )
        .unwrap_or_default();
        SendMessageW(hw, 0x0030 /* WM_SETFONT */, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        hw
    }
}

unsafe fn build_cmd_controls(
    hwnd: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    bold: HFONT,
    settings: &GuiSettings,
) {
    unsafe {
        child(hwnd, hinst, w!("STATIC"), "Victor — Idle", 0, 12, 12, 324, 22, IDC_STATUS_LBL, bold);
        child(hwnd, hinst, w!("BUTTON"), "Settings", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 342, 8, 80, 26, IDC_SETTINGS_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "History", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 428, 8, 76, 26, IDC_HISTORY_BTN, font);

        let mode_cb = child(
            hwnd,
            hinst,
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWNLIST_U32 | WS_TABSTOP.0,
            12,
            40,
            114,
            140,
            IDC_MODE_COMBO,
            font,
        );
        for (i, m) in ["dry-run", "background", "drive", "guide"].iter().enumerate() {
            let wm = HSTRING::from(*m);
            SendMessageW(mode_cb, CB_ADDSTRING, Some(WPARAM(0)), Some(LPARAM(wm.as_ptr() as isize)));
            if settings.mode == *m {
                SendMessageW(mode_cb, CB_SETCURSEL, Some(WPARAM(i)), Some(LPARAM(0)));
            }
        }
        child(
            hwnd,
            hinst,
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWNLIST_U32 | WS_TABSTOP.0,
            132,
            40,
            174,
            180,
            IDC_TARGET_COMBO,
            font,
        );
        child(hwnd, hinst, w!("BUTTON"), "Clear Ink", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 312, 40, 92, 26, IDC_CLEAR_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Stop (Esc)", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 410, 40, 94, 26, IDC_STOP_BTN, bold);

        child(
            hwnd,
            hinst,
            w!("EDIT"),
            "",
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            12,
            76,
            280,
            28,
            IDC_PROMPT_EDIT,
            font,
        );
        child(hwnd, hinst, w!("BUTTON"), "Send", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 298, 76, 56, 28, IDC_SEND_BTN, bold);
        child(hwnd, hinst, w!("BUTTON"), "PTT Mic", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 360, 76, 66, 28, IDC_MIC_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Live", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 432, 76, 72, 28, IDC_LIVE_BTN, bold);

        child(
            hwnd,
            hinst,
            w!("EDIT"),
            "Ready. Ctrl+Shift+Space toggles this bar. Esc x2 stops everything.",
            WS_BORDER.0 | WS_VSCROLL.0 | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
            12,
            114,
            492,
            118,
            IDC_LOG_VIEW,
            font,
        );
    }
}

unsafe fn build_confirm_controls(
    hwnd: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    bold: HFONT,
) {
    unsafe {
        child(hwnd, hinst, w!("STATIC"), "Confirm Action", 0, 14, 10, 260, 20, 1100, bold);
        child(hwnd, hinst, w!("STATIC"), "10s", 0, 330, 10, 72, 20, IDC_CONFIRM_TIMER_LBL, font);
        child(hwnd, hinst, w!("STATIC"), "", 0, 14, 36, 392, 46, IDC_CONFIRM_TEXT, font);
        child(hwnd, hinst, w!("BUTTON"), "Approve", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 212, 92, 94, 30, IDC_CONFIRM_APPROVE, bold);
        child(hwnd, hinst, w!("BUTTON"), "Deny (Esc)", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 314, 92, 92, 30, IDC_CONFIRM_DENY, font);
    }
}

unsafe fn populate_editable_combo(combo: HWND, current: &str, presets: &[&str]) {
    unsafe {
        let mut items: Vec<&str> = Vec::with_capacity(presets.len() + 1);
        let cur = current.trim();
        if !cur.is_empty() && !presets.iter().any(|p| p.eq_ignore_ascii_case(cur)) {
            items.push(cur);
        }
        items.extend_from_slice(presets);
        for item in items {
            let s = HSTRING::from(item);
            SendMessageW(combo, CB_ADDSTRING, Some(WPARAM(0)), Some(LPARAM(s.as_ptr() as isize)));
        }
        let cur_w = HSTRING::from(cur);
        let _ = SetWindowTextW(combo, &cur_w);
    }
}

unsafe fn build_settings_controls(
    hwnd: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    bold: HFONT,
    s: &GuiSettings,
) {
    unsafe {
        child(hwnd, hinst, w!("STATIC"), "Victor Windows Setup && Providers", 0, 16, 12, 420, 22, 1200, bold);
        child(hwnd, hinst, w!("STATIC"), "Planner Provider:", 0, 16, 44, 140, 22, 1210, font);
        let p_cb = child(
            hwnd,
            hinst,
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWN_U32 | WS_VSCROLL.0 | WS_TABSTOP.0,
            160,
            42,
            368,
            200,
            IDC_SET_PROVIDER,
            font,
        );
        populate_editable_combo(p_cb, &s.provider, PLANNER_PRESETS);

        child(hwnd, hinst, w!("STATIC"), "Live Provider:", 0, 16, 74, 140, 22, 1217, font);
        let lp_cb = child(
            hwnd,
            hinst,
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWN_U32 | WS_VSCROLL.0 | WS_TABSTOP.0,
            160,
            72,
            368,
            180,
            IDC_SET_LIVE_PROVIDER,
            font,
        );
        populate_editable_combo(lp_cb, &s.live_provider, LIVE_PRESETS);

        child(hwnd, hinst, w!("STATIC"), "API Key (optional):", 0, 16, 104, 140, 22, 1218, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            "",
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | 0x0020 /* ES_PASSWORD */,
            160,
            102,
            174,
            24,
            IDC_SET_APIKEY,
            font,
        );
        child(hwnd, hinst, w!("BUTTON"), "Test Key", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 340, 102, 84, 24, IDC_SET_TESTKEY_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Get Free Key", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 430, 102, 98, 24, IDC_SET_GETKEY_BTN, bold);

        child(hwnd, hinst, w!("STATIC"), "Safety Decider:", 0, 16, 134, 140, 22, 1211, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            &s.decider,
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            160,
            132,
            368,
            24,
            IDC_SET_DECIDER,
            font,
        );
        child(hwnd, hinst, w!("STATIC"), "Speech STT:", 0, 16, 164, 140, 22, 1212, font);
        let stt_cb = child(
            hwnd,
            hinst,
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWN_U32 | WS_VSCROLL.0 | WS_TABSTOP.0,
            160,
            162,
            264,
            160,
            IDC_SET_STT,
            font,
        );
        populate_editable_combo(stt_cb, &s.stt, STT_PRESETS);
        child(hwnd, hinst, w!("BUTTON"), "Voice Pack", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 430, 162, 98, 24, IDC_SET_VOICE_BTN, font);

        let c_drive = child(
            hwnd,
            hinst,
            w!("BUTTON"),
            "Allow Drive mode (real mouse && keyboard control)",
            BS_AUTOCHECKBOX_U32 | WS_TABSTOP.0,
            16,
            198,
            460,
            22,
            IDC_SET_DRIVE_CHK,
            font,
        );
        SendMessageW(
            c_drive,
            BM_SETCHECK,
            Some(WPARAM(usize::from(s.drive_consent))),
            Some(LPARAM(0)),
        );
        let c_vis = child(
            hwnd,
            hinst,
            w!("BUTTON"),
            "Let model see Guide drawings in full-screen frames",
            BS_AUTOCHECKBOX_U32 | WS_TABSTOP.0,
            16,
            224,
            460,
            22,
            IDC_SET_DRAWVIS_CHK,
            font,
        );
        SendMessageW(
            c_vis,
            BM_SETCHECK,
            Some(WPARAM(usize::from(s.drawings_visible))),
            Some(LPARAM(0)),
        );
        let c_speak = child(
            hwnd,
            hinst,
            w!("BUTTON"),
            "Speak Live replies via WASAPI speakers",
            BS_AUTOCHECKBOX_U32 | WS_TABSTOP.0,
            16,
            250,
            460,
            22,
            IDC_SET_SPEAK_CHK,
            font,
        );
        SendMessageW(
            c_speak,
            BM_SETCHECK,
            Some(WPARAM(usize::from(s.speak_live))),
            Some(LPARAM(0)),
        );
        let c_confirm = child(
            hwnd,
            hinst,
            w!("BUTTON"),
            "Ask before risky actions (Approve popup)",
            BS_AUTOCHECKBOX_U32 | WS_TABSTOP.0,
            16,
            276,
            460,
            22,
            IDC_SET_CONFIRM_CHK,
            font,
        );
        SendMessageW(
            c_confirm,
            BM_SETCHECK,
            Some(WPARAM(usize::from(s.confirmations))),
            Some(LPARAM(0)),
        );
        let c_startup = child(
            hwnd,
            hinst,
            w!("BUTTON"),
            "Start Victor with Windows (Startup folder)",
            BS_AUTOCHECKBOX_U32 | WS_TABSTOP.0,
            16,
            302,
            460,
            22,
            IDC_SET_STARTUP_CHK,
            font,
        );
        SendMessageW(
            c_startup,
            BM_SETCHECK,
            Some(WPARAM(usize::from(s.launch_at_startup))),
            Some(LPARAM(0)),
        );
        let c_wake = child(
            hwnd,
            hinst,
            w!("BUTTON"),
            "Auto-wake Live on sustained speech (0 idle API)",
            BS_AUTOCHECKBOX_U32 | WS_TABSTOP.0,
            16,
            328,
            460,
            22,
            IDC_SET_WAKE_CHK,
            font,
        );
        SendMessageW(
            c_wake,
            BM_SETCHECK,
            Some(WPARAM(usize::from(s.auto_wake_on_speech))),
            Some(LPARAM(0)),
        );
        child(hwnd, hinst, w!("BUTTON"), "Save Settings", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 16, 360, 118, 28, IDC_SET_SAVE_BTN, bold);
        child(hwnd, hinst, w!("BUTTON"), "Pin Shortcut", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 140, 360, 100, 28, IDC_SET_SHORTCUT_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Check Updates", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 246, 360, 106, 28, IDC_SET_UPDATE_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Local Ollama", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 358, 360, 96, 28, IDC_SET_OLLAMA_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Memory", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 460, 360, 68, 28, IDC_SET_MEMORY_BTN, font);
        child(hwnd, hinst, w!("STATIC"), "", 0, 16, 394, 512, 18, IDC_SET_KEYSTATUS, font);

        child(hwnd, hinst, w!("STATIC"), "Recent History", 0, 16, 418, 200, 20, 1213, bold);
        child(
            hwnd,
            hinst,
            w!("LISTBOX"),
            "",
            WS_BORDER.0 | WS_VSCROLL.0 | LBS_NOTIFY_U32 | WS_TABSTOP.0,
            16,
            442,
            512,
            104,
            IDC_HIST_LIST,
            font,
        );
        child(hwnd, hinst, w!("BUTTON"), "Replay Selected", BS_OWNERDRAW_U32 | WS_TABSTOP.0, 16, 554, 144, 28, IDC_HIST_REPLAY_BTN, font);
    }
}

fn persist_user_env(name: &str, value: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("setx")
        .args([name, value])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

fn create_user_shortcuts() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe().map_err(|e| format!("exe path: {e}"))?;
    let work = exe.parent().unwrap_or(&exe);
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $d = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Victor AI.lnk'; \
         $m = Join-Path ([Environment]::GetFolderPath('Programs')) 'Victor AI.lnk'; \
         foreach ($p in @($d, $m)) {{ \
           $s = $ws.CreateShortcut($p); \
           $s.TargetPath = '{}'; \
           $s.WorkingDirectory = '{}'; \
           $s.Description = 'Victor AI Desktop Assistant'; \
           $s.Save(); \
         }}",
        exe.display().to_string().replace('\'', "''"),
        work.display().to_string().replace('\'', "''"),
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("shortcut powershell: {e}"))?;
    if !status.success() {
        return Err("failed to create shortcut".into());
    }
    Ok(())
}

unsafe fn get_window_text_string(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

unsafe fn combo_selected_text(combo: HWND) -> Option<String> {
    unsafe {
        let idx = SendMessageW(combo, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0;
        if idx < 0 {
            return None;
        }
        let len = SendMessageW(combo, CB_GETLBTEXTLEN, Some(WPARAM(idx as usize)), Some(LPARAM(0))).0;
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        SendMessageW(
            combo,
            CB_GETLBTEXT,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        );
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn find_python_for_helper() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(py) = brain::bundled_python(&exe)
    {
        return py;
    }
    PathBuf::from("python")
}

fn emit_async_note(host_hwnd: isize, tx: &Sender<GuiEvent>, key_status: Option<String>, log: String) {
    let _ = tx.send(GuiEvent::AsyncNote { key_status, log });
    unsafe {
        let _ = PostMessageW(Some(HWND(host_hwnd as _)), WM_APP_WORKER_EVENT, WPARAM(0), LPARAM(0));
    }
}

fn spawn_key_test(host_hwnd: isize, tx: Sender<GuiEvent>, provider: String, typed_key: String) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    thread::spawn(move || {
        let env_var = api_key_env_for_provider(&provider);
        let resolved_key = if !typed_key.is_empty() {
            typed_key
        } else if let Some(v) = env_var {
            std::env::var(v).unwrap_or_default().trim().to_string()
        } else {
            String::new()
        };
        let vendor = provider.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        let py = find_python_for_helper();
        let script = r#"
import os, sys, urllib.request, urllib.error, json
vendor = sys.argv[1]
key = os.environ.get("VICTOR_TEST_KEY", "")
def check(url, headers=None):
    req = urllib.request.Request(url, headers=headers or {"User-Agent": "Victor-AI"})
    try:
        with urllib.request.urlopen(req, timeout=8) as r:
            return r.status, ""
    except urllib.error.HTTPError as e:
        return e.code, str(e.reason)
if vendor in ("ollama", "lmstudio", "vllm"):
    base = "http://127.0.0.1:11434/api/tags" if vendor == "ollama" else "http://127.0.0.1:1234/v1/models"
    try:
        code, reason = check(base)
        print(f"OK Local {vendor} reachable ({code})")
    except Exception as exc:
        print(f"ERR Local {vendor} offline ({exc})")
elif not key:
    print("ERR No API key entered or set")
elif vendor in ("gemini", "google", "gemini-live", "gemini-duplex", "gemini-computer-use"):
    code, reason = check("https://generativelanguage.googleapis.com/v1beta/models", {"x-goog-api-key": key})
    print(f"OK GEMINI_API_KEY valid" if code == 200 else f"ERR Gemini returned HTTP {code} ({reason})")
elif vendor == "openrouter":
    code, reason = check("https://openrouter.ai/api/v1/auth/key", {"Authorization": f"Bearer {key}"})
    print(f"OK OPENROUTER_API_KEY valid" if code == 200 else f"ERR OpenRouter returned HTTP {code} ({reason})")
elif vendor in ("openai", "openai-responses", "openai-realtime", "realtime"):
    code, reason = check("https://api.openai.com/v1/models", {"Authorization": f"Bearer {key}"})
    print(f"OK OPENAI_API_KEY valid" if code == 200 else f"ERR OpenAI returned HTTP {code} ({reason})")
elif vendor in ("anthropic", "claude"):
    code, reason = check("https://api.anthropic.com/v1/models", {"x-api-key": key, "anthropic-version": "2023-06-01"})
    print(f"OK ANTHROPIC_API_KEY valid" if code == 200 else f"ERR Anthropic returned HTTP {code} ({reason})")
else:
    print(f"OK Check saved settings for {vendor or 'provider'}")
"#;
        let out = std::process::Command::new(py)
            .args(["-I", "-B", "-c", script, &vendor])
            .env("VICTOR_TEST_KEY", resolved_key)
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match out {
            Ok(res) => {
                let text = String::from_utf8_lossy(&res.stdout).trim().to_string();
                let err = String::from_utf8_lossy(&res.stderr).trim().to_string();
                if let Some(msg) = text.strip_prefix("OK ") {
                    emit_async_note(host_hwnd, &tx, Some(msg.into()), format!("key test: {msg}"));
                } else if let Some(msg) = text.strip_prefix("ERR ") {
                    emit_async_note(host_hwnd, &tx, Some(msg.into()), format!("key test failed: {msg}"));
                } else {
                    let fallback = if err.is_empty() { text } else { err };
                    emit_async_note(host_hwnd, &tx, Some("Key check failed".into()), format!("key test error: {fallback}"));
                }
            }
            Err(e) => emit_async_note(
                host_hwnd,
                &tx,
                Some("Key check error".into()),
                format!("key test failed to launch: {e}"),
            ),
        }
    });
}

fn spawn_update_check(host_hwnd: isize, tx: Sender<GuiEvent>) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let current = env!("CARGO_PKG_VERSION").to_string();
    thread::spawn(move || {
        let py = find_python_for_helper();
        let script = r#"
import json, urllib.request, urllib.error
req = urllib.request.Request(
    "https://api.github.com/repos/dharmik122333/VICTOR-AI-/releases/latest",
    headers={"Accept": "application/vnd.github+json", "User-Agent": "Victor-AI-Updater"},
)
try:
    with urllib.request.urlopen(req, timeout=8) as r:
        data = json.loads(r.read().decode("utf-8", "replace"))
        print("TAG", data.get("tag_name", ""), data.get("html_url", ""))
except urllib.error.HTTPError as e:
    if e.code == 404:
        print("NONE")
    else:
        print("ERR", e.code)
except Exception as exc:
    print("ERR", exc)
"#;
        let out = std::process::Command::new(py)
            .args(["-I", "-B", "-c", script])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match out {
            Ok(res) => {
                let raw = String::from_utf8_lossy(&res.stdout).trim().to_string();
                if let Some(rest) = raw.strip_prefix("TAG ") {
                    let mut parts = rest.splitn(2, ' ');
                    let tag = parts.next().unwrap_or("");
                    let url = parts.next().unwrap_or("https://github.com/dharmik122333/VICTOR-AI-/releases");
                    if is_newer_version(&current, tag) {
                        let wurl = HSTRING::from(url);
                        unsafe {
                            let _ = ShellExecuteW(None, w!("open"), &wurl, None, None, SW_SHOW);
                        }
                        emit_async_note(
                            host_hwnd,
                            &tx,
                            Some(format!("Update ready: {tag}")),
                            format!("newer Victor release {tag} found (current v{current}) -> opened {url}"),
                        );
                    } else {
                        emit_async_note(
                            host_hwnd,
                            &tx,
                            Some(format!("Up to date (v{current})")),
                            format!("Victor v{current} is up to date (latest tag: {tag})"),
                        );
                    }
                } else if raw == "NONE" {
                    emit_async_note(
                        host_hwnd,
                        &tx,
                        Some(format!("Up to date (v{current})")),
                        format!("Victor v{current} is current (no tagged GitHub release newer than main)"),
                    );
                } else {
                    emit_async_note(
                        host_hwnd,
                        &tx,
                        Some("Update check failed".into()),
                        format!("update check failed: {raw}"),
                    );
                }
            }
            Err(e) => emit_async_note(
                host_hwnd,
                &tx,
                Some("Update check error".into()),
                format!("update check failed: {e}"),
            ),
        }
    });
}

fn spawn_voice_install(host_hwnd: isize, tx: Sender<GuiEvent>) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    thread::spawn(move || {
        let py = find_python_for_helper();
        let has_onnx = std::process::Command::new(&py)
            .args(["-I", "-B", "-c", "import onnx_asr, onnxruntime"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success());
        if !has_onnx {
            emit_async_note(
                host_hwnd,
                &tx,
                Some("Use Live Voice button".into()),
                "Portable zip uses Live Voice (WASAPI + Gemini Live) or openai:gpt-4o-mini-transcribe; source builds with [local-stt] support parakeet:v3.".into(),
            );
            return;
        }
        let res = std::process::Command::new(&py)
            .args(["-I", "-B", "-m", "freefall.cli", "speech-model", "install", "parakeet:v3"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match res {
            Ok(out) if out.status.success() => emit_async_note(
                host_hwnd,
                &tx,
                Some("parakeet:v3 ready".into()),
                "Installed offline STT model parakeet:v3. Select parakeet:v3 in Speech STT and click Save Settings.".into(),
            ),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                emit_async_note(
                    host_hwnd,
                    &tx,
                    Some("STT install failed".into()),
                    format!("parakeet:v3 install error: {err}"),
                );
            }
            Err(e) => emit_async_note(
                host_hwnd,
                &tx,
                Some("STT install error".into()),
                format!("cannot run speech-model install: {e}"),
            ),
        }
    });
}

unsafe fn apply_dark_chrome(hwnd: HWND) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20), // DWMWA_USE_IMMERSIVE_DARK_MODE
            std::ptr::from_ref(&dark).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let round: i32 = 2; // DWMWCP_ROUND
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(33), // DWMWA_WINDOW_CORNER_PREFERENCE
            std::ptr::from_ref(&round).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let backdrop: i32 = 3; // DWMSBT_TRANSIENTWINDOW (Win11 Acrylic, ignored on Win10)
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(38), // DWMWA_SYSTEMBACKDROP_TYPE
            std::ptr::from_ref(&backdrop).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

fn set_startup_shortcut(enabled: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe().map_err(|e| format!("exe path: {e}"))?;
    let work = exe.parent().unwrap_or(&exe);
    let ps = if enabled {
        format!(
            "$ws = New-Object -ComObject WScript.Shell; \
             $p = Join-Path ([Environment]::GetFolderPath('Startup')) 'Victor AI.lnk'; \
             $s = $ws.CreateShortcut($p); \
             $s.TargetPath = '{}'; \
             $s.WorkingDirectory = '{}'; \
             $s.Description = 'Victor AI Desktop Assistant'; \
             $s.Save();",
            exe.display().to_string().replace('\'', "''"),
            work.display().to_string().replace('\'', "''"),
        )
    } else {
        "$p = Join-Path ([Environment]::GetFolderPath('Startup')) 'Victor AI.lnk'; if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force }".into()
    };
    let st = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("startup powershell: {e}"))?;
    if !st.success() {
        return Err("failed to update Startup shortcut".into());
    }
    Ok(())
}

fn spawn_ollama_check(host_hwnd: isize, tx: Sender<GuiEvent>) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    thread::spawn(move || {
        let py = find_python_for_helper();
        let script = r#"
import json, urllib.request
try:
    with urllib.request.urlopen("http://127.0.0.1:11434/api/tags", timeout=3) as r:
        data = json.loads(r.read().decode("utf-8", "replace"))
        names = [m.get("name", "") for m in data.get("models", [])]
        print("OK " + (",".join(names) if names else "none"))
except Exception:
    print("OFFLINE")
"#;
        let out = std::process::Command::new(py)
            .args(["-I", "-B", "-c", script])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match out {
            Ok(res) => {
                let s = String::from_utf8_lossy(&res.stdout).trim().to_string();
                if let Some(models) = s.strip_prefix("OK ") {
                    if models == "none" {
                        emit_async_note(
                            host_hwnd,
                            &tx,
                            Some("Ollama up — pull model".into()),
                            "Ollama is running! Run: ollama pull qwen2.5vl:7b, then pick ollama:qwen2.5vl:7b in Setup.".into(),
                        );
                    } else {
                        emit_async_note(
                            host_hwnd,
                            &tx,
                            Some("Ollama ready (offline)".into()),
                            format!("Ollama ready locally with models: {models}. Pick ollama:<model> and click Save Settings."),
                        );
                    }
                } else {
                    unsafe {
                        let _ = ShellExecuteW(None, w!("open"), w!("https://ollama.com/download"), None, None, SW_SHOW);
                    }
                    emit_async_note(
                        host_hwnd,
                        &tx,
                        Some("Install Ollama (opened)".into()),
                        "Ollama not running on 127.0.0.1:11434 — opened https://ollama.com/download for 100% offline AI.".into(),
                    );
                }
            }
            Err(e) => emit_async_note(
                host_hwnd,
                &tx,
                Some("Ollama check error".into()),
                format!("ollama check failed: {e}"),
            ),
        }
    });
}

fn send_unicode_text_now(text: &str) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
        VIRTUAL_KEY,
    };
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for ch in text.chars() {
        let mut buf = [0u16; 2];
        for unit in ch.encode_utf16(&mut buf).iter().copied() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: crate::keys::EXTRA_INFO,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_UNICODE.0 | KEYEVENTF_KEYUP.0),
                        time: 0,
                        dwExtraInfo: crate::keys::EXTRA_INFO,
                    },
                },
            });
        }
    }
    if !inputs.is_empty() {
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

fn send_key_chord_now(chord: &str) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        SendInput, VIRTUAL_KEY,
    };
    let mut vks: Vec<(u16, bool)> = Vec::new();
    for part in chord.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Ok(crate::keys::Vk::Code(vk)) = crate::keys::virtual_key(p) {
            vks.push((vk, crate::keys::is_extended(p)));
        }
    }
    if vks.is_empty() {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::with_capacity(vks.len() * 2);
    for &(vk, ext) in &vks {
        let flags = if ext { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
    }
    for &(vk, ext) in vks.iter().rev() {
        let flags = if ext {
            KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
        } else {
            KEYEVENTF_KEYUP
        };
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
    }
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn caption_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false)
            }
            WM_TIMER if wparam.0 == CAPTION_HIDE_TIMER => {
                let _ = KillTimer(Some(hwnd), CAPTION_HIDE_TIMER);
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn load_or_create_victor_icon(hinst: windows::Win32::Foundation::HINSTANCE) -> (HICON, bool) {
    unsafe {
        if let Ok(icon) = LoadIconW(Some(hinst), PCWSTR(std::ptr::without_provenance::<u16>(1)))
            && !icon.is_invalid()
        {
            return (icon, false);
        }
        // Exact 16x16 logo fallback (for dev runs without victor.res).
        const W: usize = 16;
        const H: usize = 16;
        let and = [0u8; (W / 8) * H];
        if LOGO_16_BGRA.len() == W * H * 4
            && let Ok(icon) = CreateIcon(Some(hinst), W as i32, H as i32, 1, 32, and.as_ptr(), LOGO_16_BGRA.as_ptr())
            && !icon.is_invalid()
        {
            return (icon, true);
        }
        (LoadIconW(None, IDI_APPLICATION).unwrap_or_default(), false)
    }
}

fn decode_logo_to_bgra64(path: &str) -> Option<Vec<u8>> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if path.trim().is_empty() || !std::path::Path::new(path).is_file() {
        return None;
    }
    let py = find_python_for_helper();
    let script = r#"
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGBA")
im.thumbnail((64, 64), Image.Resampling.LANCZOS)
canvas = Image.new("RGBA", (64, 64), (0, 0, 0, 0))
canvas.paste(im, ((64 - im.width) // 2, (64 - im.height) // 2), im)
out = bytearray(64 * 64 * 4)
i = 0
for r, g, b, a in canvas.getdata():
    out[i] = (b * a + 127) // 255
    out[i+1] = (g * a + 127) // 255
    out[i+2] = (r * a + 127) // 255
    out[i+3] = a
    i += 4
sys.stdout.buffer.write(out)
"#;
    let out = std::process::Command::new(py)
        .args(["-I", "-B", "-c", script, path])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if out.status.success() && out.stdout.len() == 64 * 64 * 4 {
        Some(out.stdout)
    } else {
        None
    }
}

fn pick_custom_logo_file() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let ps = "Add-Type -AssemblyName System.Windows.Forms; \
              $d = New-Object System.Windows.Forms.OpenFileDialog; \
              $d.Filter = 'Images|*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp'; \
              if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }";
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn read_clipboard_text() -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match out {
        Ok(res) if res.status.success() => String::from_utf8_lossy(&res.stdout).trim().to_string(),
        _ => String::new(),
    }
}

fn render_orb_layered(st: &AppUiState) {
    unsafe {
        let size = ORB_SIZE as usize;
        let cx = (size as f32) * 0.5;
        let cy = (size as f32) * 0.5;

        let mic_lvl = global_mic_level();
        let active_speak = st.orb_model_speaking || st.orb_user_speaking || st.mic_holding || mic_lvl > 0.08;
        let t = (st.orb_phase as f32) * 0.22;
        let wave = ((t.sin() * 0.5 + 0.5) * 0.6 + (mic_lvl * 1.4).clamp(0.0, 1.0) * 0.65).clamp(0.0, 1.0);

        let halo_alpha_max: f32 = if active_speak {
            195.0 + 60.0 * wave
        } else if st.live_on {
            115.0 + 65.0 * wave
        } else {
            65.0
        };
        let outer_r: f32 = if active_speak {
            42.0 + 4.0 * wave
        } else if st.live_on {
            40.0 + 2.0 * wave
        } else {
            39.0
        };
        let disc_r: f32 = if active_speak { 36.5 + 1.5 * wave } else { 36.0 };
        let logo_draw: f32 = if active_speak { 66.0 + 7.0 * wave } else { 64.0 };

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ORB_SIZE,
                biHeight: -ORB_SIZE, // top-down DIB matching LOGO_64_BGRA
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return;
        };
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return;
        }
        let prev = SelectObject(mem_dc, dib.into());
        let dst = std::slice::from_raw_parts_mut(bits.cast::<u8>(), size * size * 4);

        let logo_half = logo_draw * 0.5;
        let elem = st.settings.orb_element.as_str();
        let max_r_sq = (outer_r + if elem == "doom" { 2.5 } else { 5.5 }) * (outer_r + if elem == "doom" { 2.5 } else { 5.5 });
        let (base_rr, base_gg, base_bb) = st.orb_mood.color_rgb(&st.settings.orb_theme);
        for y in 0..size {
            let dy = (y as f32) + 0.5 - cy;
            let dy_sq = dy * dy;
            for x in 0..size {
                let dx = (x as f32) + 0.5 - cx;
                let dist_sq = dx * dx + dy_sq;
                let idx = (y * size + x) * 4;
                if dist_sq > max_r_sq {
                    dst[idx] = 0;
                    dst[idx + 1] = 0;
                    dst[idx + 2] = 0;
                    dst[idx + 3] = 0;
                    continue;
                }
                let dist = dist_sq.sqrt();

                let mut out_b = 0.0f32;
                let mut out_g = 0.0f32;
                let mut out_r = 0.0f32;
                let mut out_a = 0.0f32;

                // Soft glowing outer elemental / mood-reactive ring
                if dist >= disc_r - 2.5 && dist <= outer_r + 5.0 {
                    let ring_mid = (disc_r + outer_r) * 0.5;
                    let ring_w = ((outer_r - disc_r) * 0.5).max(1.2) + 1.8;
                    let angle = dy.atan2(dx);
                    let (er, eg, eb, boost, rad_off) = match elem {
                        "fire" => {
                            let up = (-dy / dist.max(1.0)).clamp(-1.0, 1.0);
                            let flicker = ((angle * 7.0 + t * 2.4).sin() * 0.5 + 0.5)
                                * ((angle * 13.0 - t * 3.1).sin() * 0.5 + 0.5);
                            let tongue = (up * 0.55 + 0.45) * flicker;
                            let r = 255.0;
                            let g = 110.0 + 135.0 * tongue;
                            let b = 20.0 + 60.0 * tongue * tongue;
                            (r, g, b, 0.9 + 0.9 * tongue, 3.0 * tongue)
                        }
                        "water" => {
                            let ripple = ((dist * 0.95 - t * 2.2).sin() * 0.5 + 0.5)
                                * ((angle * 3.0 + t * 1.1).sin() * 0.25 + 0.75);
                            (32.0 + 60.0 * ripple, 185.0 + 65.0 * ripple, 255.0, 0.7 + 0.8 * ripple, 1.8 * ripple)
                        }
                        "lightning" => {
                            let spike = (angle * 11.0 + t * 5.0).sin().abs().powi(6);
                            let flash = ((t * 4.7).sin() * 0.5 + 0.5) * 0.6 + 0.4;
                            let arc = spike * flash;
                            (130.0 + 125.0 * arc, 215.0 + 40.0 * arc, 255.0, 0.65 + 1.45 * arc, 3.8 * arc)
                        }
                        "wind" => {
                            let swirl = ((angle * 4.0 - t * 3.0 + dist * 0.14).sin() * 0.5 + 0.5).powi(2);
                            (170.0 + 70.0 * swirl, 245.0, 225.0 + 30.0 * swirl, 0.55 + 0.95 * swirl, 2.0 * swirl)
                        }
                        "earth" => {
                            let rune = ((angle * 6.0 + t * 0.65).cos() * 0.5 + 0.5).powi(3);
                            (110.0 + 130.0 * rune, 195.0 + 35.0 * rune, 75.0 + 40.0 * rune, 0.75 + 0.7 * rune, 1.2 * rune)
                        }
                        _ => (base_rr, base_gg, base_bb, 1.0, 0.0),
                    };
                    let fall = (1.0 - ((dist - (ring_mid + rad_off)).abs() / (ring_w + rad_off * 0.5))).clamp(0.0, 1.0);
                    let alpha_base = if elem == "doom" { halo_alpha_max } else { halo_alpha_max.max(175.0) };
                    let a = ((alpha_base * fall * boost) / 255.0).clamp(0.0, 0.96);
                    out_r = er * a;
                    out_g = eg * a;
                    out_b = eb * a;
                    out_a = a;
                }

                // Translucent obsidian circular badge backing with mood/element border
                if dist <= disc_r + 0.8 {
                    let cov = (disc_r + 0.8 - dist).clamp(0.0, 1.0);
                    let badge_a = cov * ((st.settings.orb_opacity.clamp(40, 100) as f32) / 100.0);
                    let (tr, tg, tb) = match elem {
                        "fire" => (255.0, 128.0, 32.0),
                        "water" => (45.0, 200.0, 255.0),
                        "lightning" => (170.0, 225.0, 255.0),
                        "wind" => (185.0, 248.0, 228.0),
                        "earth" => (160.0, 210.0, 88.0),
                        _ => (base_rr, base_gg, base_bb),
                    };
                    let edge_border = if dist >= disc_r - 2.0 {
                        (tr, tg, tb)
                    } else {
                        (5.0, 12.0, 8.0)
                    };
                    let inv = 1.0 - badge_a;
                    out_r = edge_border.0 * badge_a + out_r * inv;
                    out_g = edge_border.1 * badge_a + out_g * inv;
                    out_b = edge_border.2 * badge_a + out_b * inv;
                    out_a = badge_a + out_a * inv;
                }

                // Composite centered 64x64 transparent emblem (custom uploaded or default)
                let logo_bytes = st.custom_logo_bgra.as_deref().unwrap_or(LOGO_64_BGRA);
                if logo_bytes.len() == 64 * 64 * 4 {
                    let lx = ((x as f32 + 0.5) - (cx - logo_half)) * (64.0 / logo_draw);
                    let ly = ((y as f32 + 0.5) - (cy - logo_half)) * (64.0 / logo_draw);
                    if (0.0..63.0).contains(&lx) && (0.0..63.0).contains(&ly) {
                        let ix = lx as usize;
                        let iy = ly as usize;
                        let fx = lx - ix as f32;
                        let fy = ly - iy as f32;
                        let sample = |sx: usize, sy: usize, c: usize| -> f32 {
                            logo_bytes[(sy * 64 + sx) * 4 + c] as f32
                        };
                        let lerp4 = |c: usize| -> f32 {
                            let p00 = sample(ix, iy, c);
                            let p10 = sample(ix + 1, iy, c);
                            let p01 = sample(ix, iy + 1, c);
                            let p11 = sample(ix + 1, iy + 1, c);
                            let top = p00 + (p10 - p00) * fx;
                            let bot = p01 + (p11 - p01) * fx;
                            top + (bot - top) * fy
                        };
                        let sb = lerp4(0);
                        let sg = lerp4(1);
                        let sr = lerp4(2);
                        let sa = (lerp4(3) / 255.0).clamp(0.0, 1.0);
                        if sa > 0.0 {
                            let inv = 1.0 - sa;
                            out_b = sb + out_b * inv;
                            out_g = sg + out_g * inv;
                            out_r = sr + out_r * inv;
                            out_a = sa + out_a * inv;
                        }
                    }
                }

                dst[idx] = out_b.clamp(0.0, 255.0) as u8;
                dst[idx + 1] = out_g.clamp(0.0, 255.0) as u8;
                dst[idx + 2] = out_r.clamp(0.0, 255.0) as u8;
                dst[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
            }
        }

        let mut rc = RECT::default();
        let _ = GetWindowRect(st.hwnd_orb, &mut rc);
        let dst_pt = POINT { x: rc.left, y: rc.top };
        let win_sz = SIZE { cx: ORB_SIZE, cy: ORB_SIZE };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = GdiFlush();
        let _ = UpdateLayeredWindow(
            st.hwnd_orb,
            None,
            Some(&dst_pt),
            Some(&win_sz),
            Some(mem_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );

        SelectObject(mem_dc, prev);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

unsafe extern "system" fn orb_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_DROPFILES_MSG => {
                let hdrop = wparam.0;
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), buf.len() as u32);
                DragFinish(hdrop);
                if len > 0 {
                    let path_str = String::from_utf16_lossy(&buf[..len as usize]);
                    let path = PathBuf::from(path_str);
                    st.last_dropped_file = Some(path.clone());
                    st.orb_mood = OrbMood::Processing;
                    st.show_orb();
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    st.show_caption(&format!("Dropped: {name}"));
                    st.push_log(&format!("dropped file: {}", path.display()));
                    show_dropped_file_menu(st.hwnd_host, hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == ORB_PULSE_TIMER => {
                st.orb_phase = st.orb_phase.wrapping_add(1);
                if st.settings.auto_wake_on_speech && !st.live_on {
                    if st.voice_gate.accept(global_mic_level()) {
                        st.wake_hits = st.wake_hits.saturating_add(1);
                        if st.wake_hits >= 2 {
                            st.wake_hits = 0;
                            st.live_on = true;
                            st.sync_live_button();
                            st.enter_live_orb();
                            st.show_caption("Auto-wake: Live listening...");
                            let _ = st.cmd_tx.send(GuiCommand::ToggleLive {
                                on: true,
                                provider: None,
                                speak: st.settings.speak_live,
                            });
                        }
                    } else {
                        st.wake_hits = 0;
                    }
                }
                render_orb_layered(st);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let mut cur = POINT::default();
                let _ = GetCursorPos(&mut cur);
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                st.orb_drag = Some((cur, POINT { x: rc.left, y: rc.top }));
                SetCapture(hwnd);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if let Some((start_cur, start_win)) = st.orb_drag {
                    let mut cur = POINT::default();
                    let _ = GetCursorPos(&mut cur);
                    let dx = cur.x - start_cur.x;
                    let dy = cur.y - start_cur.y;
                    if dx.abs() > 4 || dy.abs() > 4 {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            start_win.x + dx,
                            start_win.y + dy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let dragged = st.orb_drag.take().is_some_and(|(s, _)| {
                    let mut cur = POINT::default();
                    let _ = GetCursorPos(&mut cur);
                    (cur.x - s.x).abs() > 5 || (cur.y - s.y).abs() > 5
                });
                let _ = ReleaseCapture();
                if dragged {
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut rc);
                    st.settings.orb_x = Some(rc.left);
                    st.settings.orb_y = Some(rc.top);
                    let _ = save_settings_to(&st.settings_path, &st.settings);
                } else {
                    show_orb_menu(st.hwnd_host, hwnd, st);
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                show_tray_menu(st.hwnd_host, st);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn draw_victor_button(st: &AppUiState, lparam: LPARAM) -> LRESULT {
    unsafe {
        let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
        let id = dis.CtlID as isize;
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;
        let (fill_clr, border_clr, text_clr) = match id {
            IDC_SEND_BTN | IDC_SET_SAVE_BTN | IDC_SET_GETKEY_BTN => (
                if pressed { CLR_ACCENT_ORANGE_PRESS } else { CLR_ACCENT_ORANGE },
                CLR_ACCENT_ORANGE,
                CLR_TEXT_MAIN,
            ),
            IDC_LIVE_BTN if st.live_on => (CLR_ACCENT_GREEN, CLR_ACCENT_GREEN, CLR_TEXT_MAIN),
            IDC_LIVE_BTN => (
                if pressed { CLR_BG_BTN_PRESS } else { CLR_BG_BTN },
                CLR_ACCENT_ORANGE,
                CLR_TEXT_MAIN,
            ),
            IDC_CONFIRM_APPROVE => (
                if disabled { CLR_BG_BTN } else { CLR_ACCENT_GREEN },
                if disabled { CLR_BORDER } else { CLR_ACCENT_GREEN },
                if disabled { CLR_TEXT_MUTED } else { CLR_TEXT_MAIN },
            ),
            IDC_STOP_BTN | IDC_CONFIRM_DENY => (
                if pressed { 0x0022_1C78 } else { CLR_ACCENT_RED },
                CLR_ACCENT_RED,
                CLR_TEXT_MAIN,
            ),
            _ => (
                if pressed { CLR_BG_BTN_PRESS } else { CLR_BG_BTN },
                CLR_BORDER,
                if disabled { CLR_TEXT_MUTED } else { CLR_TEXT_MAIN },
            ),
        };
        let fill = CreateSolidBrush(COLORREF(fill_clr));
        let border = CreateSolidBrush(COLORREF(border_clr));
        let rc: RECT = dis.rcItem;
        let _ = FillRect(dis.hDC, &rc, fill);
        let _ = FrameRect(dis.hDC, &rc, border);
        let _ = DeleteObject(fill.into());
        let _ = DeleteObject(border.into());

        let title = get_window_text_string(dis.hwndItem);
        let mut wide: Vec<u16> = title.encode_utf16().collect();
        SetBkMode(dis.hDC, TRANSPARENT);
        SetTextColor(dis.hDC, COLORREF(text_clr));
        let prev = SelectObject(dis.hDC, st.font_bold.into());
        let mut trc = rc;
        if pressed {
            trc.top += 1;
            trc.bottom += 1;
        }
        let _ = DrawTextW(
            dis.hDC,
            &mut wide,
            &mut trc,
            DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0),
        );
        SelectObject(dis.hDC, prev);
        LRESULT(1)
    }
}

unsafe fn dark_ctl_colors(st: &AppUiState, hdc: windows::Win32::Graphics::Gdi::HDC, is_edit: bool) -> LRESULT {
    unsafe {
        SetTextColor(hdc, COLORREF(CLR_TEXT_MAIN));
        SetBkColor(hdc, COLORREF(if is_edit { CLR_BG_INPUT } else { CLR_BG_DARK }));
        SetBkMode(hdc, TRANSPARENT);
        LRESULT((if is_edit { st.input_brush.0 } else { st.bg_brush.0 }) as isize)
    }
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_TOGGLE_ID => {
                if IsWindowVisible(st.hwnd_cmd).as_bool() && GetForegroundWindow() == st.hwnd_cmd {
                    let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                    st.show_orb();
                } else {
                    st.show_command_box();
                }
                LRESULT(0)
            }
            WM_APP_TRAY => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                if mouse_msg == WM_LBUTTONUP {
                    st.show_command_box();
                } else if mouse_msg == WM_RBUTTONUP {
                    show_tray_menu(hwnd, st);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == ACTIVE_TIMER_TICK => {
                // Context Reminders: check active window focus (deduplicated per activation)
                if !st.context_reminders.reminders.is_empty() {
                    let fg = GetForegroundWindow();
                    if !fg.0.is_null() {
                        let title = get_window_text_string(fg);
                        let exe = foreground_exe_name(fg);
                        let fired = st.context_watcher.on_focus(&exe, &title, &st.context_reminders);
                        for r in fired {
                            let msg = format!("Context reminder: {}", r.message);
                            sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
                            st.show_caption(&msg);
                            st.push_log(&msg);
                        }
                    }
                }
                if !st.timers.is_empty() {
                    let now = Instant::now();
                    let mut done = Vec::new();
                    st.timers.retain(|t| {
                        if now >= t.deadline {
                            done.push(t.clone());
                            false
                        } else {
                            true
                        }
                    });
                    for t in done {
                        let msg = match t.kind {
                            ActiveTimerKind::Timer => format!("Timer done: {}", t.label),
                            ActiveTimerKind::Reminder => format!("Reminder: {}", t.label),
                            ActiveTimerKind::CloseApp(app) => {
                                close_app_now(&app);
                                format!("Closed {app} (scheduled)")
                            }
                        };
                        st.orb_mood = OrbMood::Success;
                        st.show_orb();
                        st.show_caption(&msg);
                        st.push_log(&msg);
                    }
                    if let Some(next) = st.timers.iter().min_by_key(|t| t.deadline) {
                        let rem = next.deadline.saturating_duration_since(now).as_secs();
                        let label = format!("{} · {}", next.label, features::format_duration(rem));
                        st.show_caption(&label);
                    }
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TELEMETRY_TIMER => {
                let snap = sample_telemetry(&mut st.prev_cpu);
                let now = Instant::now();
                let cooldown = Duration::from_secs(300);
                if snap.cpu_pct >= 90 {
                    st.high_cpu_hits = st.high_cpu_hits.saturating_add(1);
                    if st.high_cpu_hits >= 2
                        && st.last_nudge_cpu.is_none_or(|t| now.duration_since(t) >= cooldown)
                    {
                        st.last_nudge_cpu = Some(now);
                        st.orb_mood = OrbMood::Warning;
                        st.show_orb();
                        let msg = format!("Heads up: CPU at {}%", snap.cpu_pct);
                        st.show_caption(&msg);
                        st.push_log(&msg);
                    }
                } else {
                    st.high_cpu_hits = 0;
                }
                if snap.ram_pct >= 90 && st.last_nudge_ram.is_none_or(|t| now.duration_since(t) >= cooldown) {
                    st.last_nudge_ram = Some(now);
                    st.orb_mood = OrbMood::Warning;
                    st.show_orb();
                    let msg = format!("Heads up: RAM at {}%", snap.ram_pct);
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                if let Some(bat) = snap.battery_pct
                    && !snap.charging
                    && bat <= 15
                    && st.last_nudge_bat.is_none_or(|t| now.duration_since(t) >= cooldown)
                {
                    st.last_nudge_bat = Some(now);
                    st.orb_mood = OrbMood::Warning;
                    st.show_orb();
                    let msg = format!("Low battery: {bat}% remaining");
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                LRESULT(0)
            }
            WM_APP_WORKER_EVENT => {
                while let Ok(ev) = st.ev_rx.try_recv() {
                    handle_gui_event(st, ev);
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                match id {
                    IDM_OPEN => st.show_command_box(),
                    IDM_TOGGLE_BAR => {
                        if IsWindowVisible(st.hwnd_cmd).as_bool() {
                            let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                        } else {
                            st.show_command_box();
                        }
                    }
                    IDM_LIVE => {
                        st.live_on = !st.live_on;
                        if st.live_on {
                            st.enter_live_orb();
                        } else {
                            st.orb_user_speaking = false;
                            st.orb_model_speaking = false;
                            st.show_orb();
                        }
                        let _ = st.cmd_tx.send(GuiCommand::ToggleLive {
                            on: st.live_on,
                            provider: None,
                            speak: st.settings.speak_live,
                        });
                    }
                    IDM_MODE_DRY => {
                        st.settings.mode = "dry-run".into();
                        st.send_session_config();
                    }
                    IDM_MODE_BG => {
                        st.settings.mode = "background".into();
                        st.send_session_config();
                    }
                    IDM_MODE_DRIVE => {
                        st.settings.mode = "drive".into();
                        st.settings.drive_consent = true;
                        st.send_session_config();
                    }
                    IDM_MODE_GUIDE => {
                        st.settings.mode = "guide".into();
                        st.send_session_config();
                    }
                    IDM_CLEAR_DRAW => {
                        let _ = st.cmd_tx.send(GuiCommand::ClearDrawings);
                    }
                    IDM_PAUSE_DRAW => {
                        st.draw_paused = !st.draw_paused;
                        let _ = st.cmd_tx.send(GuiCommand::SetDrawPaused(st.draw_paused));
                    }
                    IDM_DRAW_VIS => {
                        st.settings.drawings_visible = !st.settings.drawings_visible;
                        let _ = st.cmd_tx.send(GuiCommand::SetDrawVisible(st.settings.drawings_visible));
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                    }
                    IDM_SPEAK_LIVE => {
                        st.settings.speak_live = !st.settings.speak_live;
                        let _ = st.cmd_tx.send(GuiCommand::SetSpeakLive(st.settings.speak_live));
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                    }
                    IDM_SETTINGS => st.show_settings(),
                    IDM_STOP => {
                        let _ = st.cmd_tx.send(GuiCommand::StopAll);
                    }
                    IDM_CLIPBOARD_SUM => {
                        let clip = read_clipboard_text();
                        if clip.is_empty() {
                            st.show_caption("Clipboard is empty");
                        } else {
                            let clipped: String = clip.chars().take(4000).collect();
                            let prompt = format!("Summarize this clipboard text concisely in bullet points:\n\n{clipped}");
                            st.orb_mood = OrbMood::Thinking;
                            st.show_orb();
                            st.show_caption("Summarizing clipboard...");
                            let _ = st.cmd_tx.send(GuiCommand::Submit {
                                text: prompt,
                                mode: Mode::DryRun,
                                private_app: st.settings.private_app.clone(),
                            });
                        }
                    }
                    IDM_MEMORY => {
                        let _ = memory::save_memory(&st.memory_path, &st.memory);
                        let wpath = HSTRING::from(st.memory_path.display().to_string());
                        let _ = ShellExecuteW(None, w!("open"), w!("notepad.exe"), &wpath, None, SW_SHOW);
                    }
                    IDM_SCENES => {
                        let _ = scenes::save_scenes(&st.scenes_path, &st.scenes);
                        let wpath = HSTRING::from(st.scenes_path.display().to_string());
                        let _ = ShellExecuteW(None, w!("open"), w!("notepad.exe"), &wpath, None, SW_SHOW);
                    }
                    IDM_CONTEXT_REMINDERS => {
                        let _ = context_reminders::save_context_reminders(&st.context_reminders_path, &st.context_reminders);
                        let wpath = HSTRING::from(st.context_reminders_path.display().to_string());
                        let _ = ShellExecuteW(None, w!("open"), w!("notepad.exe"), &wpath, None, SW_SHOW);
                    }
                    IDM_VOICE_PREVIEW_TOGGLE => {
                        st.settings.voice_preview_enabled = !st.settings.voice_preview_enabled;
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                        st.show_caption(if st.settings.voice_preview_enabled {
                            "Voice Preview ON"
                        } else {
                            "Voice Preview OFF"
                        });
                    }
                    IDM_UPLOAD_LOGO => {
                        if let Some(p) = pick_custom_logo_file()
                            && let Some(bgra) = decode_logo_to_bgra64(&p)
                        {
                            st.settings.custom_logo_path = Some(p);
                            st.custom_logo_bgra = Some(bgra);
                            let _ = save_settings_to(&st.settings_path, &st.settings);
                            st.show_orb();
                            st.show_caption("Custom Orb logo saved!");
                        }
                    }
                    IDM_RESET_ORB => {
                        st.settings.custom_logo_path = None;
                        st.settings.orb_theme = "doom".into();
                        st.settings.orb_element = "doom".into();
                        st.settings.orb_x = None;
                        st.settings.orb_y = None;
                        st.custom_logo_bgra = None;
                        let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
                        let _ = SetWindowPos(
                            st.hwnd_orb,
                            Some(HWND_TOPMOST),
                            (sw - ORB_SIZE) / 2,
                            12,
                            ORB_SIZE,
                            ORB_SIZE,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                        st.show_orb();
                        st.show_caption("Orb reset to default");
                    }
                    IDM_THEME_DOOM | IDM_THEME_CYAN | IDM_THEME_CRIMSON | IDM_THEME_GOLD | IDM_THEME_VIOLET => {
                        st.settings.orb_theme = match id {
                            IDM_THEME_CYAN => "cyan",
                            IDM_THEME_CRIMSON => "crimson",
                            IDM_THEME_GOLD => "gold",
                            IDM_THEME_VIOLET => "violet",
                            _ => "doom",
                        }
                        .into();
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                        st.show_orb();
                        st.show_caption(&format!("Orb theme: {}", st.settings.orb_theme));
                    }
                    IDM_DROP_SUMMARIZE | IDM_DROP_EXPLAIN | IDM_DROP_EXTRACT => {
                        if let Some(path) = st.last_dropped_file.clone() {
                            let instr = match id {
                                IDM_DROP_EXPLAIN => "Explain this file/code clearly and concisely:",
                                IDM_DROP_EXTRACT => "Extract the key text/facts as bullet points from this file:",
                                _ => "Summarize this file concisely in bullet points:",
                            };
                            let preview = read_dropped_file_preview(&path);
                            let prompt = format!("{instr}\nFile: {}\n\n{preview}", path.display());
                            st.orb_mood = OrbMood::Thinking;
                            st.show_orb();
                            st.show_caption("Analyzing dropped file...");
                            let _ = st.cmd_tx.send(GuiCommand::Submit {
                                text: prompt,
                                mode: Mode::DryRun,
                                private_app: st.settings.private_app.clone(),
                            });
                        }
                    }
                    IDM_DROP_OPEN => {
                        if let Some(path) = st.last_dropped_file.clone() {
                            let mut launcher = WinLauncher;
                            let _ = launcher.open_target(&path.display().to_string());
                        }
                    }
                    IDM_DROP_COPY_PATH => {
                        if let Some(path) = st.last_dropped_file.clone() {
                            use std::os::windows::process::CommandExt;
                            let text = path.display().to_string();
                            let _ = std::process::Command::new("powershell")
                                .args(["-NoProfile", "-Command", &format!("Set-Clipboard -Value '{}'", text.replace('\'', "''"))])
                                .creation_flags(0x0800_0000)
                                .spawn();
                            st.show_caption("Copied file path");
                        }
                    }
                    IDM_ERROR_SNIPER => {
                        st.orb_mood = OrbMood::Warning;
                        st.show_orb();
                        sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Warning);
                        st.show_caption("Error Sniper scanning screen...");
                        let _ = st.cmd_tx.send(GuiCommand::Submit {
                            text: "Look at the screen. Identify the exact error, warning, crash popup, or traceback and give the shortest direct fix.".into(),
                            mode: Mode::DryRun,
                            private_app: st.settings.private_app.clone(),
                        });
                    }
                    IDM_FOCUS_ARENA => {
                        let fg = GetForegroundWindow();
                        let mut rc = RECT::default();
                        let _ = GetWindowRect(fg, &mut rc);
                        st.focus_session = Some(FocusSession {
                            label: "Focus".into(),
                            saved_hwnd: fg.0 as isize,
                            saved_rect: [rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top],
                        });
                        st.undo_stack.push(UndoAction::FocusExit {
                            hwnd_raw: fg.0 as isize,
                            left: rc.left,
                            top: rc.top,
                            width: rc.right - rc.left,
                            height: rc.bottom - rc.top,
                        });
                        st.timers.push(ActiveTimer {
                            label: "Focus Arena".into(),
                            deadline: Instant::now() + Duration::from_secs(25 * 60),
                            kind: ActiveTimerKind::Timer,
                        });
                        apply_window_action_win32(fg, &WindowAction::SplitLeft70);
                        sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
                        st.orb_mood = OrbMood::Executing;
                        st.show_orb();
                        st.show_caption("Focus Arena ON · 25:00");
                    }
                    IDM_GHOST_GUIDE => {
                        st.settings.mode = "guide".into();
                        st.settings.drawings_visible = true;
                        let _ = st.cmd_tx.send(GuiCommand::SetDrawVisible(true));
                        st.send_session_config();
                        sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
                        st.orb_mood = OrbMood::Listening;
                        st.show_orb();
                        st.show_caption("Ghost Guide ON — I'll point, never click");
                    }
                    IDM_UNDO_LAST => {
                        if let Some(act) = st.undo_stack.pop() {
                            match act {
                                UndoAction::WindowRect { hwnd_raw, left, top, width, height }
                                | UndoAction::FocusExit { hwnd_raw, left, top, width, height } => {
                                    let _ = SetWindowPos(HWND(hwnd_raw as _), None, left, top, width.max(200), height.max(120), SWP_NOZORDER);
                                    st.focus_session = None;
                                    st.show_caption("Undid window change");
                                }
                                UndoAction::TabClosed => {
                                    let cmd_raw = st.hwnd_cmd.0 as isize;
                                    thread::spawn(move || {
                                        thread::sleep(Duration::from_millis(80));
                                        send_key_chord_now("ctrl+shift+t");
                                        let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                                    });
                                    st.show_caption("Reopened closed tab");
                                }
                                UndoAction::ClipboardText(prev) => {
                                    use std::os::windows::process::CommandExt;
                                    let _ = std::process::Command::new("powershell")
                                        .args(["-NoProfile", "-Command", &format!("Set-Clipboard -Value '{}'", prev.replace('\'', "''"))])
                                        .creation_flags(0x0800_0000)
                                        .spawn();
                                    st.show_caption("Restored previous clipboard");
                                }
                            }
                            sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Undo);
                        } else {
                            st.show_caption("Nothing to undo");
                        }
                    }
                    IDM_SFX_DOOM | IDM_SFX_ARC | IDM_SFX_MINIMAL | IDM_SFX_OFF => {
                        let pack = match id {
                            IDM_SFX_ARC => SoundPack::Arc,
                            IDM_SFX_MINIMAL => SoundPack::Minimal,
                            IDM_SFX_OFF => SoundPack::Off,
                            _ => SoundPack::Doom,
                        };
                        st.settings.sound_pack = pack.as_str().into();
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                        sfx::play(pack, SfxCue::Done);
                        st.show_caption(&format!("Sound pack: {}", pack.as_str()));
                    }
                    IDM_GHOST_PROTOCOL => {
                        st.show_caption("Ghost Protocol engaged");
                        trigger_ghost_protocol();
                    }
                    IDM_PRIVACY_SHIELD => {
                        let next = !st.privacy_shield_on;
                        ensure_privacy_shield(st, next);
                        st.show_caption(if next { "Privacy Shield ON" } else { "Privacy Shield OFF" });
                    }
                    IDM_SYNC_WALLPAPER => {
                        if let Some(theme) = sample_wallpaper_theme() {
                            st.settings.orb_theme = theme.into();
                            let _ = save_settings_to(&st.settings_path, &st.settings);
                            st.show_orb();
                            st.show_caption(&format!("Synced orb theme: {theme}"));
                        } else {
                            st.show_caption("Could not read wallpaper");
                        }
                    }
                    IDM_ELEM_DOOM | IDM_ELEM_FIRE | IDM_ELEM_WATER | IDM_ELEM_LIGHTNING | IDM_ELEM_WIND | IDM_ELEM_EARTH => {
                        let el = match id {
                            IDM_ELEM_FIRE => "fire",
                            IDM_ELEM_WATER => "water",
                            IDM_ELEM_LIGHTNING => "lightning",
                            IDM_ELEM_WIND => "wind",
                            IDM_ELEM_EARTH => "earth",
                            _ => "doom",
                        };
                        st.settings.orb_element = el.into();
                        let _ = save_settings_to(&st.settings_path, &st.settings);
                        sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
                        st.show_orb();
                        st.show_caption(&format!("Element FX: {el}"));
                    }
                    IDM_QUIT => {
                        let _ = st.cmd_tx.send(GuiCommand::StopAll);
                        let _ = st.cmd_tx.send(GuiCommand::Quit);
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn show_orb_menu(host_hwnd: HWND, orb_hwnd: HWND, st: &AppUiState) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let chk = |on: bool| {
            windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(
                MF_STRING.0 | if on { MF_CHECKED.0 } else { MF_UNCHECKED.0 },
            )
        };
        let bar_open = IsWindowVisible(st.hwnd_cmd).as_bool();
        let _ = AppendMenuW(menu, MF_STRING, IDM_TOGGLE_BAR, if bar_open { w!("Hide Victor Bar") } else { w!("Open Victor Bar") });
        let _ = AppendMenuW(menu, chk(st.live_on), IDM_LIVE, w!("Live Voice && Vision"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        // Elements submenu (live animated shaders)
        if let Ok(sub_el) = CreatePopupMenu() {
            let el = st.settings.orb_element.as_str();
            let _ = AppendMenuW(sub_el, chk(el == "doom"), IDM_ELEM_DOOM, w!("Doom Emerald"));
            let _ = AppendMenuW(sub_el, chk(el == "fire"), IDM_ELEM_FIRE, w!("Fire (Flames)"));
            let _ = AppendMenuW(sub_el, chk(el == "water"), IDM_ELEM_WATER, w!("Water (Ripples)"));
            let _ = AppendMenuW(sub_el, chk(el == "lightning"), IDM_ELEM_LIGHTNING, w!("Lightning (Arcs)"));
            let _ = AppendMenuW(sub_el, chk(el == "wind"), IDM_ELEM_WIND, w!("Wind (Vortex)"));
            let _ = AppendMenuW(sub_el, chk(el == "earth"), IDM_ELEM_EARTH, w!("Earth (Runes)"));
            let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MF_POPUP, sub_el.0 as usize, w!("Elements (Orb FX)"));
        }

        // Quick Actions submenu
        if let Ok(sub_qa) = CreatePopupMenu() {
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_ERROR_SNIPER, w!("Error Sniper (Explain Error)"));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_FOCUS_ARENA, w!("Focus Arena (25m Pomodoro)"));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_GHOST_GUIDE, w!("Ghost Guide Mode (Point Only)"));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_CLIPBOARD_SUM, w!("Clipboard AI: Summarize"));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_UNDO_LAST, w!("Undo Last Action"));
            let _ = AppendMenuW(sub_qa, chk(st.privacy_shield_on), IDM_PRIVACY_SHIELD, w!("Privacy Shield (Dim Screen)"));
            let _ = AppendMenuW(sub_qa, chk(st.settings.voice_preview_enabled), IDM_VOICE_PREVIEW_TOGGLE, w!("Voice Preview Before Run"));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_SCENES, w!("Workspace Scenes..."));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_CONTEXT_REMINDERS, w!("Context Reminders..."));
            let _ = AppendMenuW(sub_qa, MF_STRING, IDM_MEMORY, w!("Memory && Routines..."));
            let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MF_POPUP, sub_qa.0 as usize, w!("Quick Actions"));
        }

        // Customize submenu
        if let Ok(sub_cust) = CreatePopupMenu() {
            let th = st.settings.orb_theme.as_str();
            let _ = AppendMenuW(sub_cust, MF_STRING, IDM_UPLOAD_LOGO, w!("Upload Custom Logo..."));
            let _ = AppendMenuW(sub_cust, MF_STRING, IDM_SYNC_WALLPAPER, w!("Sync Orb to Wallpaper"));
            let _ = AppendMenuW(sub_cust, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(sub_cust, chk(th == "doom"), IDM_THEME_DOOM, w!("Theme: Doom Emerald"));
            let _ = AppendMenuW(sub_cust, chk(th == "cyan"), IDM_THEME_CYAN, w!("Theme: Arc Cyan"));
            let _ = AppendMenuW(sub_cust, chk(th == "crimson"), IDM_THEME_CRIMSON, w!("Theme: Crimson"));
            let _ = AppendMenuW(sub_cust, chk(th == "gold"), IDM_THEME_GOLD, w!("Theme: Gold"));
            let _ = AppendMenuW(sub_cust, chk(th == "violet"), IDM_THEME_VIOLET, w!("Theme: Violet"));
            let _ = AppendMenuW(sub_cust, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(sub_cust, MF_STRING, IDM_RESET_ORB, w!("Reset Orb Default"));
            let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MF_POPUP, sub_cust.0 as usize, w!("Customize Orb"));
        }

        // Sound Packs submenu
        if let Ok(sub_sfx) = CreatePopupMenu() {
            let sp = st.settings.sound_pack.as_str();
            let _ = AppendMenuW(sub_sfx, chk(sp == "doom"), IDM_SFX_DOOM, w!("Doom"));
            let _ = AppendMenuW(sub_sfx, chk(sp == "arc"), IDM_SFX_ARC, w!("Arc"));
            let _ = AppendMenuW(sub_sfx, chk(sp == "minimal"), IDM_SFX_MINIMAL, w!("Minimal"));
            let _ = AppendMenuW(sub_sfx, chk(sp == "off"), IDM_SFX_OFF, w!("Mute"));
            let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MF_POPUP, sub_sfx.0 as usize, w!("Sound Packs"));
        }

        let _ = AppendMenuW(menu, MF_STRING, IDM_SETTINGS, w!("API Settings && Setup..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, IDM_GHOST_PROTOCOL, w!("Ghost Protocol (Lock PC)"));
        let _ = AppendMenuW(menu, MF_STRING, IDM_STOP, w!("Stop Everything (Esc x2)"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT, w!("Close Victor (Stop Brain)"));

        let mut rc = RECT::default();
        let _ = GetWindowRect(orb_hwnd, &mut rc);
        let _ = SetForegroundWindow(host_hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_LEFTALIGN, rc.left, rc.bottom + 4, None, host_hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

unsafe fn show_tray_menu(hwnd: HWND, st: &AppUiState) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let chk = |on: bool| if on { MF_CHECKED.0 } else { MF_UNCHECKED.0 };
        let _ = AppendMenuW(menu, MF_STRING, IDM_OPEN, w!("Open Command Box (Ctrl+Shift+Space)"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.live_on)), IDM_LIVE, w!("Live Voice & Vision"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.settings.mode == "dry-run")), IDM_MODE_DRY, w!("Mode: Dry-run"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.settings.mode == "background")), IDM_MODE_BG, w!("Mode: Background"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.settings.mode == "drive")), IDM_MODE_DRIVE, w!("Mode: Drive"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.settings.mode == "guide")), IDM_MODE_GUIDE, w!("Mode: Guide (Overlay)"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, IDM_CLEAR_DRAW, w!("Clear Drawings"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.draw_paused)), IDM_PAUSE_DRAW, w!("Pause Drawings"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.settings.drawings_visible)), IDM_DRAW_VIS, w!("Show Drawings in Frames"));
        let _ = AppendMenuW(menu, windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(MF_STRING.0 | chk(st.settings.speak_live)), IDM_SPEAK_LIVE, w!("Speak Live Replies"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, IDM_SETTINGS, w!("Setup & History..."));
        let _ = AppendMenuW(menu, MF_STRING, IDM_STOP, w!("Stop Everything (Esc x2)"));
        let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT, w!("Close Victor (Stop Brain)"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

fn handle_gui_event(st: &mut AppUiState, ev: GuiEvent) {
    match ev {
        GuiEvent::SessionCreated(c) => {
            st.status_text = format!(
                "Ready ({})",
                c.provider.as_deref().unwrap_or("brain")
            );
            st.push_log(&format!(
                "session {} connected (provider={}, decider={}, stt={})",
                c.session,
                c.provider.as_deref().unwrap_or("?"),
                c.decider.as_deref().unwrap_or("?"),
                c.stt.as_deref().unwrap_or("off")
            ));
        }
        GuiEvent::Label(l) => {
            st.status_text = match &l.detail {
                Some(d) => format!("{} ({d})", l.label),
                None => l.label.clone(),
            };
            st.sync_tray_tip();
            st.push_log(&format!("state: {}", st.status_text));
            st.orb_mood = match l.label.as_str() {
                "Paused" => OrbMood::Paused,
                "Listening" => {
                    if st.live_on {
                        OrbMood::Listening
                    } else {
                        OrbMood::Idle
                    }
                }
                s if s.contains("Think") || s.contains("Plan") => OrbMood::Thinking,
                s if s.contains("Work") || s.contains("Process") => OrbMood::Processing,
                s if s.contains("Run") || s.contains("Exec") || s.contains("Act") => OrbMood::Executing,
                _ => st.orb_mood,
            };
            st.show_orb();
            if matches!(l.label.as_str(), "Listening" | "Paused") {
                st.restore_after_drive();
            }
        }
        GuiEvent::Say(txt) => {
            st.last_reply = txt.clone();
            st.show_caption(&format!("Victor: {txt}"));
            st.push_log(&format!("Victor: {txt}"));
        }
        GuiEvent::Error(e) => {
            write_remote_status(&st.remote_status_path, "error", &e.message);
            st.orb_mood = OrbMood::Error;
            st.show_orb();
            st.show_caption(&format!("Error: {}", e.message));
            st.push_log(&format!("error [{}]: {}", e.code, e.message));
        }
        GuiEvent::Safety(s) => {
            if let Some(out) = s.outcome {
                st.push_log(&format!("safety {}: {:?}", s.cmd_id, out));
            }
        }
        GuiEvent::Task(t) => {
            write_remote_status(&st.remote_status_path, &t.state, &t.title);
            st.push_log(&format!("task {}: {}", t.state, t.title));
            st.orb_mood = match t.state.as_str() {
                "done" => OrbMood::Success,
                "failed" => OrbMood::Error,
                "stopped" => OrbMood::Paused,
                _ => OrbMood::Executing,
            };
            st.show_orb();
            if matches!(t.state.as_str(), "done" | "stopped" | "failed") {
                st.restore_after_drive();
                if let Some(req) = st.last_request.take() {
                    let item = HistoryItem {
                        timestamp: format!("{:?}", Instant::now()),
                        request: req,
                        mode: st.settings.mode.clone(),
                        target: st.settings.private_app.clone(),
                        status: t.state,
                        reply: std::mem::take(&mut st.last_reply),
                    };
                    if let Ok(updated) = append_history_to(&st.history_path, item) {
                        st.history = updated;
                    }
                }
            }
        }
        GuiEvent::Confirm(p) => {
            st.orb_mood = OrbMood::Warning;
            st.show_orb();
            st.status_text = "Waiting for confirmation".into();
            st.sync_tray_tip();
            st.show_confirm(p);
        }
        GuiEvent::LiveState(ls) => {
            write_remote_status(
                &st.remote_status_path,
                if ls.on { "live" } else if ls.error.is_some() { "error" } else { "idle" },
                ls.error.as_deref().unwrap_or(if ls.on { "Live Voice Active" } else { "Idle" }),
            );
            st.live_on = ls.on;
            st.orb_mood = if ls.on {
                OrbMood::Listening
            } else if ls.error.is_some() {
                OrbMood::Error
            } else {
                OrbMood::Idle
            };
            st.sync_live_button();
            if ls.on {
                st.enter_live_orb();
            } else {
                st.orb_user_speaking = false;
                st.orb_model_speaking = false;
                st.show_orb();
                st.restore_after_drive();
            }
            st.push_log(&format!(
                "live: {} ({})",
                if ls.on { "ON" } else { "OFF" },
                ls.error.as_deref().or(ls.provider.as_deref()).unwrap_or("")
            ));
        }
        GuiEvent::LiveTranscript(tr) => {
            let is_user = matches!(tr.role, freefall_client_core::protocol::Speaker::User);
            let tag = if is_user { "You" } else { "Victor" };
            if tr.is_final == Some(false) {
                st.set_status_only(&format!("{tag}: {}", tr.text));
                st.show_caption(&format!("{tag}: {}", tr.text));
            } else {
                st.show_caption(&format!("{tag}: {}", tr.text));
                st.push_log(&format!("[live {tag}] {}", tr.text));
                if is_user && st.settings.voice_preview_enabled {
                    show_voice_preview(st, &tr.text);
                }
            }
        }
        GuiEvent::LiveActivity(act) => {
            if matches!(act.who, freefall_client_core::protocol::Speaker::User) {
                st.orb_user_speaking = act.active;
            } else {
                st.orb_model_speaking = act.active;
            }
            if unsafe { IsWindowVisible(st.hwnd_orb).as_bool() } {
                st.show_orb();
            }
        }
        GuiEvent::FrameHold(_) => {}
        GuiEvent::Status(msg) => {
            st.status_text = msg.clone();
            st.sync_tray_tip();
            st.push_log(&msg);
        }
        GuiEvent::AsyncNote { key_status, log } => {
            if let Some(ks) = key_status {
                unsafe {
                    if let Ok(lbl) = GetDlgItem(Some(st.hwnd_settings), IDC_SET_KEYSTATUS as i32) {
                        let s = HSTRING::from(ks.as_str());
                        let _ = SetWindowTextW(lbl, &s);
                    }
                }
            }
            st.push_log(&log);
        }
    }
}

unsafe extern "system" fn cmd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), true)
            }
            WM_DRAWITEM => draw_victor_button(st, lparam),
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                st.show_orb();
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as isize;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                match id {
                    IDC_SEND_BTN => submit_from_cmd_box(st),
                    IDC_MIC_BTN => {
                        st.mic_holding = !st.mic_holding;
                        if let Ok(btn) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), IDC_MIC_BTN as i32) {
                            let label = HSTRING::from(if st.mic_holding { "Stop Mic" } else { "PTT Mic" });
                            let _ = SetWindowTextW(btn, &label);
                        }
                        st.show_orb();
                        let _ = st.cmd_tx.send(GuiCommand::SetMic(st.mic_holding));
                    }
                    IDC_LIVE_BTN => {
                        st.live_on = !st.live_on;
                        st.sync_live_button();
                        if st.live_on {
                            st.enter_live_orb();
                        } else {
                            st.orb_user_speaking = false;
                            st.orb_model_speaking = false;
                            st.show_orb();
                        }
                        let _ = st.cmd_tx.send(GuiCommand::ToggleLive {
                            on: st.live_on,
                            provider: None,
                            speak: st.settings.speak_live,
                        });
                    }
                    IDC_MODE_COMBO if code == 1 /* CBN_SELCHANGE */ => {
                        if let Ok(cb) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), IDC_MODE_COMBO as i32)
                            && let Some(m) = combo_selected_text(cb)
                        {
                            st.settings.mode = m;
                            if st.settings.mode == "drive" {
                                st.settings.drive_consent = true;
                            }
                            st.send_session_config();
                        }
                    }
                    IDC_TARGET_COMBO if code == 1 /* CBN_SELCHANGE */ => {
                        if let Ok(cb) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), IDC_TARGET_COMBO as i32)
                            && let Some(t) = combo_selected_text(cb)
                        {
                            st.settings.private_app = if t == "Full Screen" { None } else { Some(t) };
                            st.send_session_config();
                        }
                    }
                    IDC_CLEAR_BTN => {
                        let _ = st.cmd_tx.send(GuiCommand::ClearDrawings);
                    }
                    IDC_STOP_BTN => {
                        st.live_on = false;
                        st.orb_user_speaking = false;
                        st.orb_model_speaking = false;
                        st.sync_live_button();
                        st.show_orb();
                        st.restore_after_drive();
                        let _ = st.cmd_tx.send(GuiCommand::StopAll);
                    }
                    IDC_SETTINGS_BTN | IDC_HISTORY_BTN => st.show_settings(),
                    _ => {}
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn submit_from_cmd_box(st: &mut AppUiState) {
    unsafe {
        let Ok(edit) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(st.hwnd_cmd), IDC_PROMPT_EDIT as i32) else {
            return;
        };
        let text = get_window_text_string(edit).trim().to_string();
        if text.is_empty() {
            return;
        }
        let _ = SetWindowTextW(edit, w!(""));
        st.last_request = Some(text.clone());
        st.last_reply.clear();
        st.push_log(&format!("You: {text}"));

        // Command Chaining ("open chrome and search google for rust then snap left and set a 30 min timer")
        let chain = features::split_command_chain(&text);
        if !chain.is_empty() {
            let local_hits = chain
                .iter()
                .filter(|step| {
                    features::parse_fast_local(step).is_some()
                        || features::parse_browser_action(step).is_some()
                        || features::parse_window_manager(step).is_some()
                        || features::parse_timer_command(step).is_some()
                        || features::is_telemetry_query(step)
                        || features::is_ghost_protocol(step)
                })
                .count();
            if local_hits >= 2 {
                for step in &chain {
                    execute_command_text(st, step.clone());
                }
                let msg = format!("Ran {} chained actions (0 API calls)", chain.len());
                st.orb_mood = OrbMood::Success;
                st.show_orb();
                st.show_caption(&msg);
                st.push_log(&msg);
                return;
            }
        }
        execute_command_text(st, text);
    }
}

fn execute_command_text(st: &mut AppUiState, text: String) {
    unsafe {
        // Workspace Scenes CRUD & restore (0 API calls)
        if let Some(sc) = scenes::parse_scene_command(&text) {
            match sc {
                SceneCommand::Create { name, apps, audio } | SceneCommand::Edit { name, apps, audio } => {
                    let scene = WorkspaceScene {
                        name: name.clone(),
                        apps: apps
                            .into_iter()
                            .map(|t| SceneApp {
                                target: t,
                                window_match: None,
                                rect: None,
                            })
                            .collect(),
                        audio,
                    };
                    match st.scenes.upsert(scene) {
                        Ok(key) => {
                            let _ = scenes::save_scenes(&st.scenes_path, &st.scenes);
                            st.show_caption(&format!("Saved scene '{key}'"));
                            st.push_log(&format!("scene saved: {key}"));
                        }
                        Err(e) => {
                            st.show_caption(&format!("Scene error: {e}"));
                            st.push_log(&format!("scene error: {e}"));
                        }
                    }
                }
                SceneCommand::Delete(name) => match st.scenes.delete(&name) {
                    Ok(true) => {
                        let _ = scenes::save_scenes(&st.scenes_path, &st.scenes);
                        st.show_caption(&format!("Deleted scene '{name}'"));
                    }
                    Ok(false) => st.show_caption(&format!("Scene '{name}' not found")),
                    Err(e) => st.show_caption(&format!("Scene error: {e}")),
                },
                SceneCommand::List => {
                    if st.scenes.scenes.is_empty() {
                        st.show_caption("No workspace scenes saved");
                        st.push_log("scenes: none saved yet");
                    } else {
                        let names: Vec<String> = st.scenes.scenes.keys().cloned().collect();
                        let msg = format!("Scenes: {}", names.join(", "));
                        st.show_caption(&msg);
                        st.push_log(&msg);
                    }
                }
                SceneCommand::Restore(name) => restore_scene_best_effort(st, &name),
            }
            return;
        }

        // Context Reminders CRUD (0 API calls)
        if let Some(rc) = context_reminders::parse_context_reminder_command(&text) {
            match rc {
                ContextReminderCommand::Add {
                    app_match,
                    doc_match,
                    message,
                } => match st.context_reminders.add(&app_match, doc_match.as_deref(), &message) {
                    Ok(r) => {
                        let _ = context_reminders::save_context_reminders(&st.context_reminders_path, &st.context_reminders);
                        let msg = format!("Reminder #{} set for {}", r.id, r.app_match);
                        st.show_caption(&msg);
                        st.push_log(&msg);
                    }
                    Err(e) => st.show_caption(&format!("Reminder error: {e}")),
                },
                ContextReminderCommand::Enable(id) => {
                    if st.context_reminders.set_enabled(id, true) {
                        let _ = context_reminders::save_context_reminders(&st.context_reminders_path, &st.context_reminders);
                        st.show_caption(&format!("Enabled reminder #{id}"));
                    } else {
                        st.show_caption(&format!("Reminder #{id} not found"));
                    }
                }
                ContextReminderCommand::Disable(id) => {
                    if st.context_reminders.set_enabled(id, false) {
                        let _ = context_reminders::save_context_reminders(&st.context_reminders_path, &st.context_reminders);
                        st.show_caption(&format!("Disabled reminder #{id}"));
                    } else {
                        st.show_caption(&format!("Reminder #{id} not found"));
                    }
                }
                ContextReminderCommand::Edit { id, message } => match st.context_reminders.edit_message(id, &message) {
                    Ok(true) => {
                        let _ = context_reminders::save_context_reminders(&st.context_reminders_path, &st.context_reminders);
                        st.show_caption(&format!("Updated reminder #{id}"));
                    }
                    Ok(false) => st.show_caption(&format!("Reminder #{id} not found")),
                    Err(e) => st.show_caption(&format!("Reminder error: {e}")),
                },
                ContextReminderCommand::Delete(id) => {
                    if st.context_reminders.delete(id) {
                        let _ = context_reminders::save_context_reminders(&st.context_reminders_path, &st.context_reminders);
                        st.show_caption(&format!("Deleted reminder #{id}"));
                    } else {
                        st.show_caption(&format!("Reminder #{id} not found"));
                    }
                }
                ContextReminderCommand::List => {
                    if st.context_reminders.reminders.is_empty() {
                        st.show_caption("No context reminders saved");
                        st.push_log("context reminders: none saved");
                    } else {
                        for r in &st.context_reminders.reminders {
                            let state = if r.enabled { "on" } else { "off" };
                            let doc = r.doc_match.as_deref().unwrap_or("*");
                            st.push_log(&format!("#{}: [{}] {}/{} -> {}", r.id, state, r.app_match, doc, r.message));
                        }
                        st.show_caption(&format!("{} context reminder(s)", st.context_reminders.reminders.len()));
                    }
                }
            }
            return;
        }

        // Voice Preview opt-in controls
        if matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "enable voice preview" | "voice preview on"
        ) {
            st.settings.voice_preview_enabled = true;
            let _ = save_settings_to(&st.settings_path, &st.settings);
            st.show_caption("Voice Preview ON");
            return;
        }
        if matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "disable voice preview" | "voice preview off"
        ) {
            st.settings.voice_preview_enabled = false;
            let _ = save_settings_to(&st.settings_path, &st.settings);
            st.show_caption("Voice Preview OFF");
            return;
        }

        // Ghost Protocol / Stealth Lock (<100 ms, 0 API calls)
        if features::is_ghost_protocol(&text) {
            st.show_caption("Ghost Protocol engaged");
            trigger_ghost_protocol();
            return;
        }

        // Screen Privacy Shield (Shoulder-Surf dim overlay)
        let norm_shield = text.trim().to_ascii_lowercase();
        if matches!(
            norm_shield.as_str(),
            "privacy shield" | "shoulder surf shield" | "privacy mode" | "shield on" | "enable privacy shield"
        ) {
            ensure_privacy_shield(st, true);
            st.show_caption("Privacy Shield ON");
            st.push_log("Privacy Shield ON");
            return;
        }
        if matches!(
            norm_shield.as_str(),
            "shield off" | "disable privacy shield" | "privacy shield off" | "privacy off"
        ) {
            ensure_privacy_shield(st, false);
            st.show_caption("Privacy Shield OFF");
            st.push_log("Privacy Shield OFF");
            return;
        }

        // Elemental Orb FX commands ("element fire", "element water", etc.)
        if let Some(el_name) = norm_shield.strip_prefix("element ") {
            let el = match el_name.trim() {
                "fire" | "flame" | "flames" => "fire",
                "water" | "aqua" | "ripple" => "water",
                "lightning" | "electric" | "thunder" | "storm" => "lightning",
                "wind" | "air" | "vortex" => "wind",
                "earth" | "nature" | "stone" => "earth",
                _ => "doom",
            };
            st.settings.orb_element = el.into();
            let _ = save_settings_to(&st.settings_path, &st.settings);
            sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
            st.show_orb();
            st.show_caption(&format!("Element FX: {el}"));
            return;
        }

        // Live Wallpaper / Orb Theme Sync
        if matches!(
            norm_shield.as_str(),
            "sync wallpaper theme" | "match wallpaper" | "wallpaper theme" | "sync theme" | "sync orb to wallpaper"
        ) {
            if let Some(theme) = sample_wallpaper_theme() {
                st.settings.orb_theme = theme.into();
                let _ = save_settings_to(&st.settings_path, &st.settings);
                st.show_orb();
                st.show_caption(&format!("Synced orb theme: {theme}"));
            } else {
                st.show_caption("Could not read wallpaper");
            }
            return;
        }

        // Local memory & one-phrase routines (<1 ms, 0 AI tokens)
        if st.settings.memory_enabled
            && let Some(action) = memory::handle_memory_command(&text, &mut st.memory)
        {
            match action {
                MemoryAction::Saved { alias, target } => {
                    let _ = memory::save_memory(&st.memory_path, &st.memory);
                    let msg = format!("Remembered '{alias}' -> {target}");
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                MemoryAction::Removed { alias } => {
                    let _ = memory::save_memory(&st.memory_path, &st.memory);
                    let msg = format!("Forgot '{alias}'");
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                MemoryAction::RunSteps { label, steps } => {
                    let mut launcher = WinLauncher;
                    for step in steps {
                        match step {
                            RoutineStep::OpenApp { name } => {
                                let _ = launcher.open_target(&name);
                            }
                            RoutineStep::OpenUrl { url } => {
                                let _ = launcher.open_target(&url);
                            }
                            RoutineStep::KeyChord { keys } => {
                                send_key_chord_now(&keys);
                            }
                        }
                    }
                    let msg = format!("Ran routine '{label}' (0 API calls)");
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
            }
            return;
        }

        // Time Machine Action Undo (0 API calls)
        if undo::is_undo_command(&text) {
            if let Some(act) = st.undo_stack.pop() {
                match act {
                    UndoAction::WindowRect { hwnd_raw, left, top, width, height }
                    | UndoAction::FocusExit { hwnd_raw, left, top, width, height } => {
                        let _ = SetWindowPos(HWND(hwnd_raw as _), None, left, top, width.max(200), height.max(120), SWP_NOZORDER);
                        st.focus_session = None;
                        st.show_caption("Undid window change");
                    }
                    UndoAction::TabClosed => {
                        let cmd_raw = st.hwnd_cmd.0 as isize;
                        let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                        thread::spawn(move || {
                            thread::sleep(Duration::from_millis(80));
                            send_key_chord_now("ctrl+shift+t");
                            let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                        });
                        st.show_caption("Reopened closed tab");
                    }
                    UndoAction::ClipboardText(prev) => {
                        use std::os::windows::process::CommandExt;
                        let _ = std::process::Command::new("powershell")
                            .args(["-NoProfile", "-Command", &format!("Set-Clipboard -Value '{}'", prev.replace('\'', "''"))])
                            .creation_flags(0x0800_0000)
                            .spawn();
                        st.show_caption("Restored previous clipboard");
                    }
                }
                sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Undo);
            } else {
                st.show_caption("Nothing to undo");
            }
            return;
        }

        // Ghost Guide Mode (safe point-only overlay mode)
        let norm_quick = text.trim().to_ascii_lowercase();
        if matches!(norm_quick.as_str(), "ghost guide" | "guide mode" | "switch to guide mode") {
            st.settings.mode = "guide".into();
            st.settings.drawings_visible = true;
            let _ = st.cmd_tx.send(GuiCommand::SetDrawVisible(true));
            st.send_session_config();
            sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
            st.orb_mood = OrbMood::Listening;
            st.show_orb();
            st.show_caption("Ghost Guide ON — I'll point, never click");
            st.push_log("switched to Ghost Guide mode");
            return;
        }

        // Live Screen Error Sniper
        if matches!(
            norm_quick.as_str(),
            "error sniper" | "fix this error" | "explain this error" | "what is this error" | "diagnose error"
        ) {
            st.orb_mood = OrbMood::Warning;
            st.show_orb();
            sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Warning);
            st.show_caption("Error Sniper scanning screen...");
            let _ = st.cmd_tx.send(GuiCommand::Submit {
                text: "Look at the screen. Identify the exact error, warning, crash popup, or traceback and give the shortest direct fix.".into(),
                mode: Mode::DryRun,
                private_app: st.settings.private_app.clone(),
            });
            return;
        }

        // Focus Arena / Doom Mode (split-screen + 25m Pomodoro + restore)
        if let Some(fc) = focus::parse_focus_command(&text) {
            match fc {
                FocusCommand::Enter { label, minutes } => {
                    let fg = GetForegroundWindow();
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(fg, &mut rc);
                    st.focus_session = Some(FocusSession {
                        label: label.clone(),
                        saved_hwnd: fg.0 as isize,
                        saved_rect: [rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top],
                    });
                    st.undo_stack.push(UndoAction::FocusExit {
                        hwnd_raw: fg.0 as isize,
                        left: rc.left,
                        top: rc.top,
                        width: rc.right - rc.left,
                        height: rc.bottom - rc.top,
                    });
                    st.timers.push(ActiveTimer {
                        label: format!("{label} Arena"),
                        deadline: Instant::now() + Duration::from_secs(minutes * 60),
                        kind: ActiveTimerKind::Timer,
                    });
                    let cmd_raw = st.hwnd_cmd.0 as isize;
                    let fg_raw = fg.0 as isize;
                    let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(80));
                        apply_window_action_win32(HWND(fg_raw as _), &WindowAction::SplitLeft70);
                        let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                    });
                    sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Wake);
                    st.orb_mood = OrbMood::Executing;
                    st.show_orb();
                    st.show_caption(&format!("Focus Arena ({label}) · {minutes}:00"));
                    st.push_log(&format!("Focus Arena started: {label} ({minutes}m)"));
                }
                FocusCommand::Exit => {
                    if let Some(sess) = st.focus_session.take() {
                        let [x, y, w, h] = sess.saved_rect;
                        let _ = SetWindowPos(HWND(sess.saved_hwnd as _), None, x, y, w.max(200), h.max(120), SWP_NOZORDER);
                    }
                    st.timers.retain(|t| !t.label.ends_with("Arena"));
                    sfx::play(SoundPack::parse(&st.settings.sound_pack), SfxCue::Done);
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption("Exited Focus Arena");
                    st.push_log("Focus Arena exited");
                }
            }
            return;
        }

        // Sound Pack commands
        if let Some(pack_name) = norm_quick.strip_prefix("sound pack ") {
            let pack = SoundPack::parse(pack_name);
            st.settings.sound_pack = pack.as_str().into();
            let _ = save_settings_to(&st.settings_path, &st.settings);
            sfx::play(pack, SfxCue::Done);
            st.show_caption(&format!("Sound pack: {}", pack.as_str()));
            return;
        }
        if matches!(norm_quick.as_str(), "mute sounds" | "sounds off") {
            st.settings.sound_pack = "off".into();
            let _ = save_settings_to(&st.settings_path, &st.settings);
            st.show_caption("UI sounds muted");
            return;
        }
        if matches!(norm_quick.as_str(), "unmute sounds" | "sounds on") {
            st.settings.sound_pack = "doom".into();
            let _ = save_settings_to(&st.settings_path, &st.settings);
            sfx::play(SoundPack::Doom, SfxCue::Done);
            st.show_caption("UI sounds ON (doom)");
            return;
        }

        // Predictive App Launch confirmation ("yes" / "open it" within 25 s)
        let norm_low = text.trim().to_ascii_lowercase();
        if matches!(norm_low.as_str(), "yes" | "open it" | "yes open it" | "do it")
            && let Some((app, at)) = st.suggested_app.take()
            && at.elapsed() <= Duration::from_secs(25)
        {
            let mut launcher = WinLauncher;
            let _ = launcher.open_target(&app);
            st.orb_mood = OrbMood::Success;
            st.show_orb();
            st.show_caption(&format!("Opened {app}"));
            st.push_log(&format!("predictive launch: {app}"));
            return;
        }

        // Voice-Activated Macro Recording & Replay (0 API calls)
        if let Some(mc) = macros::parse_macro_command(&text) {
            match mc {
                MacroCommand::StartRecording(name) => {
                    st.recording_macro = Some((name.clone(), Vec::new()));
                    st.orb_mood = OrbMood::Listening;
                    st.show_orb();
                    let msg = format!("Recording macro '{name}'...");
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                MacroCommand::StopRecording => {
                    if let Some((name, steps)) = st.recording_macro.take() {
                        let count = steps.len();
                        st.macros.macros.insert(name.clone(), steps);
                        let _ = macros::save_macros(&st.macros_path, &st.macros);
                        let msg = format!("Saved macro '{name}' ({count} steps)");
                        st.orb_mood = OrbMood::Success;
                        st.show_orb();
                        st.show_caption(&msg);
                        st.push_log(&msg);
                    } else {
                        st.show_caption("No macro recording active");
                    }
                }
                MacroCommand::Run(name) => {
                    if let Some(steps) = st.macros.macros.get(&name).cloned() {
                        let mut launcher = WinLauncher;
                        for step in &steps {
                            if let Some(FastLocalAction::Open(target)) = features::parse_fast_local(step) {
                                let _ = launcher.open_target(&target);
                            } else if let Some(BrowserAction::OpenUrl(url)) = features::parse_browser_action(step) {
                                let _ = launcher.open_target(&url);
                            } else {
                                let _ = st.cmd_tx.send(GuiCommand::Submit {
                                    text: step.clone(),
                                    mode: st.settings.parsed_mode(),
                                    private_app: st.settings.private_app.clone(),
                                });
                            }
                        }
                        let msg = format!("Ran macro '{name}' ({} steps)", steps.len());
                        st.orb_mood = OrbMood::Success;
                        st.show_orb();
                        st.show_caption(&msg);
                        st.push_log(&msg);
                    } else {
                        st.show_caption(&format!("Macro '{name}' not found"));
                    }
                }
                MacroCommand::Delete(name) => {
                    if st.macros.macros.remove(&name).is_some() {
                        let _ = macros::save_macros(&st.macros_path, &st.macros);
                        st.show_caption(&format!("Deleted macro '{name}'"));
                    } else {
                        st.show_caption(&format!("Macro '{name}' not found"));
                    }
                }
                MacroCommand::List => {
                    if st.macros.macros.is_empty() {
                        st.push_log("macros: none saved yet");
                        st.show_caption("No macros saved");
                    } else {
                        let names: Vec<String> = st.macros.macros.keys().cloned().collect();
                        let msg = format!("Macros: {}", names.join(", "));
                        st.push_log(&msg);
                        st.show_caption(&msg);
                    }
                }
            }
            return;
        }
        if let Some((_, ref mut steps)) = st.recording_macro
            && !norm_low.contains("password")
            && !norm_low.contains("secret")
        {
            steps.push(text.clone());
        }

        // Main-Voice Isolation controls
        if matches!(norm_low.as_str(), "enable main voice only" | "main voice on" | "speaker lock on") {
            st.settings.main_voice_only = true;
            st.voice_gate.profile.enabled = true;
            set_main_voice_gate(true, st.voice_gate.profile.min_rms);
            let _ = save_settings_to(&st.settings_path, &st.settings);
            let _ = voice_gate::save_voice_profile(&st.voiceprint_path, &st.voice_gate.profile);
            st.show_caption("Main-voice gate ON (Live + Auto-wake)");
            return;
        }
        if matches!(norm_low.as_str(), "disable main voice only" | "main voice off" | "speaker lock off") {
            st.settings.main_voice_only = false;
            st.voice_gate.profile.enabled = false;
            set_main_voice_gate(false, st.voice_gate.profile.min_rms);
            let _ = save_settings_to(&st.settings_path, &st.settings);
            let _ = voice_gate::save_voice_profile(&st.voiceprint_path, &st.voice_gate.profile);
            st.show_caption("Main-voice gate OFF");
            return;
        }
        if matches!(norm_low.as_str(), "calibrate my voice" | "calibrate voice") {
            let lvl = global_mic_level().max(0.28);
            st.voice_gate.calibrate(lvl);
            set_main_voice_gate(st.voice_gate.profile.enabled, st.voice_gate.profile.min_rms);
            let _ = voice_gate::save_voice_profile(&st.voiceprint_path, &st.voice_gate.profile);
            let msg = format!("Voice calibrated (min RMS {:.2})", st.voice_gate.profile.min_rms);
            st.orb_mood = OrbMood::Success;
            st.show_orb();
            st.show_caption(&msg);
            st.push_log(&msg);
            return;
        }

        // Autonomous System Defense scan (0 API calls)
        if matches!(norm_low.as_str(), "scan system" | "defense status" | "check startup" | "system defense") {
            let cur = defense::list_startup_items(&startup_folder_path());
            let base = defense::load_baseline(&st.startup_baseline_path).unwrap_or_else(|| cur.clone());
            let added = defense::diff_startup(&base, &cur);
            let snap = sample_telemetry(&mut st.prev_cpu);
            let msg = if added.is_empty() {
                format!("Defense OK · {} · 0 new startup items", format_telemetry(snap))
            } else {
                format!("Alert: {} new startup item(s): {}", added.len(), added.join(", "))
            };
            st.orb_mood = if added.is_empty() { OrbMood::Success } else { OrbMood::Warning };
            st.show_orb();
            st.show_caption(&msg);
            st.push_log(&msg);
            return;
        }

        // Cross-device LAN Clipboard Sync (0 API calls, skips password managers)
        if matches!(norm_low.as_str(), "enable clipboard sync" | "clipboard sync on") {
            st.clip_sync.enabled = true;
            let _ = clip_sync::save_clip_sync(&st.clip_sync_path, &st.clip_sync);
            st.show_caption("Clipboard sync ON (LAN-only)");
            return;
        }
        if matches!(norm_low.as_str(), "disable clipboard sync" | "clipboard sync off") {
            st.clip_sync.enabled = false;
            let _ = clip_sync::save_clip_sync(&st.clip_sync_path, &st.clip_sync);
            st.show_caption("Clipboard sync OFF");
            return;
        }
        if matches!(norm_low.as_str(), "send clipboard" | "sync clipboard") {
            let fg_title = get_window_text_string(GetForegroundWindow());
            if clip_sync::is_sensitive_app(&fg_title) {
                st.show_caption("Skipped sync (sensitive app active)");
                return;
            }
            let clip = read_clipboard_text();
            match send_clip_udp(&st.clip_sync, &clip) {
                Ok(()) => st.show_caption("Clipboard sent over LAN"),
                Err(e) => {
                    st.show_caption(&format!("Sync: {e}"));
                    st.push_log(&format!("clip sync: {e}"));
                }
            }
            return;
        }
        if matches!(norm_low.as_str(), "clipboard sync status" | "clip sync status") {
            let msg = format!(
                "Clip sync: {} · peer={}",
                if st.clip_sync.enabled { "ON" } else { "OFF" },
                if st.clip_sync.peer_addr.is_empty() { "unset" } else { &st.clip_sync.peer_addr }
            );
            st.show_caption(&msg);
            st.push_log(&msg);
            return;
        }

        // Offline Local Document Content Search (0 API calls)
        if let Some(dcmd) = features::parse_doc_search(&text) {
            match dcmd {
                DocSearchCmd::Reindex => {
                    let count = st.doc_index.refresh(&home_dir(), 300);
                    let _ = doc_index::save_index(&st.doc_index_path, &st.doc_index);
                    let msg = format!("Indexed {count} file(s) ({} total)", st.doc_index.entries.len());
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                DocSearchCmd::Query(q) => {
                    if st.doc_index.entries.is_empty() {
                        let _ = st.doc_index.refresh(&home_dir(), 300);
                        let _ = doc_index::save_index(&st.doc_index_path, &st.doc_index);
                    }
                    let hits = st.doc_index.search(&q, 5);
                    if hits.is_empty() {
                        st.show_caption("No matching document content");
                        st.push_log(&format!("doc search '{q}': 0 matches"));
                    } else {
                        for h in &hits {
                            st.push_log(&format!("doc: {} — {}", h.path.display(), h.snippet));
                        }
                        let name = hits[0].path.file_name().unwrap_or_default().to_string_lossy();
                        st.show_caption(&format!("Top match: {name}"));
                    }
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                }
            }
            return;
        }

        // Local Voice Macros & Timer / Reminder / Scheduled Close Engine (0 API calls)
        if let Some(ta) = features::parse_timer_command(&text) {
            match ta {
                TimerAction::SetTimer { label, secs } => {
                    st.timers.push(ActiveTimer {
                        label: label.clone(),
                        deadline: Instant::now() + Duration::from_secs(secs),
                        kind: ActiveTimerKind::Timer,
                    });
                    let msg = format!("{label} set for {}", features::format_duration(secs));
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                TimerAction::SetReminder { label, secs } => {
                    st.timers.push(ActiveTimer {
                        label: label.clone(),
                        deadline: Instant::now() + Duration::from_secs(secs),
                        kind: ActiveTimerKind::Reminder,
                    });
                    let msg = format!("Reminder in {}: {label}", features::format_duration(secs));
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                TimerAction::CloseAppIn { app, secs } => {
                    st.timers.push(ActiveTimer {
                        label: format!("Close {app}"),
                        deadline: Instant::now() + Duration::from_secs(secs),
                        kind: ActiveTimerKind::CloseApp(app.clone()),
                    });
                    let msg = format!("Will close {app} in {}", features::format_duration(secs));
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
                TimerAction::CancelAll => {
                    let count = st.timers.len();
                    st.timers.clear();
                    let msg = if count == 0 {
                        "No active timers".into()
                    } else {
                        format!("Cancelled {count} timer(s)")
                    };
                    st.show_caption(&msg);
                    st.push_log(&msg);
                }
            }
            return;
        }

        // Live System Telemetry (0 API calls)
        if features::is_telemetry_query(&text) {
            let snap = sample_telemetry(&mut st.prev_cpu);
            let msg = format_telemetry(snap);
            st.orb_mood = if snap.cpu_pct >= 90 || snap.ram_pct >= 90 {
                OrbMood::Warning
            } else {
                OrbMood::Success
            };
            st.show_orb();
            st.show_caption(&msg);
            st.push_log(&msg);
            return;
        }

        // Browser Tab & YouTube/Google Control (0 API calls)
        if let Some(ba) = features::parse_browser_action(&text) {
            match ba {
                BrowserAction::OpenUrl(url) => {
                    let mut launcher = WinLauncher;
                    let _ = launcher.open_target(&url);
                    st.show_caption("Opening search...");
                    st.push_log(&format!("browser open: {url}"));
                }
                BrowserAction::KeyChord(chord) => {
                    if chord == "ctrl+w" {
                        st.undo_stack.push(UndoAction::TabClosed);
                    }
                    let cmd_raw = st.hwnd_cmd.0 as isize;
                    let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(80));
                        send_key_chord_now(chord);
                        let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                    });
                    st.show_caption(&format!("Browser: {chord}"));
                    st.push_log(&format!("browser chord: {chord}"));
                }
            }
            st.orb_mood = OrbMood::Success;
            st.show_orb();
            return;
        }

        // Smart Window Manager (exact Win32 placement + named layouts)
        if let Some(wa) = features::parse_window_manager(&text) {
            match &wa {
                WindowAction::SaveLayout(name) => {
                    let fg = GetForegroundWindow();
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(fg, &mut rc);
                    let mut layouts: std::collections::BTreeMap<String, [i32; 4]> =
                        std::fs::read_to_string(&st.layouts_path)
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok())
                            .unwrap_or_default();
                    layouts.insert(name.clone(), [rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top]);
                    if let Ok(json) = serde_json::to_string_pretty(&layouts) {
                        let _ = std::fs::write(&st.layouts_path, json);
                    }
                    st.show_caption(&format!("Saved layout '{name}'"));
                    st.push_log(&format!("saved window layout '{name}'"));
                    return;
                }
                WindowAction::LoadLayout(name) => {
                    let layouts: std::collections::BTreeMap<String, [i32; 4]> =
                        std::fs::read_to_string(&st.layouts_path)
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok())
                            .unwrap_or_default();
                    if let Some(&[x, y, w, h]) = layouts.get(name) {
                        let cmd_raw = st.hwnd_cmd.0 as isize;
                        let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                        thread::spawn(move || {
                            thread::sleep(Duration::from_millis(80));
                            let fg = GetForegroundWindow();
                            if !fg.0.is_null() {
                                let _ = SetWindowPos(fg, None, x, y, w.max(200), h.max(120), SWP_NOZORDER);
                            }
                            let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                        });
                        st.show_caption(&format!("Loaded layout '{name}'"));
                    } else {
                        st.show_caption(&format!("Layout '{name}' not found"));
                    }
                    return;
                }
                WindowAction::Center
                | WindowAction::SplitLeft70
                | WindowAction::SplitRight30
                | WindowAction::Maximize
                | WindowAction::NextMonitor => {
                    let fg = GetForegroundWindow();
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(fg, &mut rc);
                    st.undo_stack.push(UndoAction::WindowRect {
                        hwnd_raw: fg.0 as isize,
                        left: rc.left,
                        top: rc.top,
                        width: rc.right - rc.left,
                        height: rc.bottom - rc.top,
                    });
                    let cmd_raw = st.hwnd_cmd.0 as isize;
                    let wa_bg = wa.clone();
                    let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(80));
                        apply_window_action_win32(GetForegroundWindow(), &wa_bg);
                        let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                    });
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption("Window arranged");
                    return;
                }
                _ => {
                    let cmd_raw = st.hwnd_cmd.0 as isize;
                    let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(80));
                        match wa {
                            WindowAction::MinimizeAll => send_key_chord_now("win+d"),
                            WindowAction::SnapActive(chord) => send_key_chord_now(chord),
                            _ => {}
                        }
                        let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                    });
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption("Window arranged");
                    return;
                }
            }
        }

        // Smart File Search (local natural language discovery)
        if let Some(fq) = features::parse_file_search(&text) {
            let hits = features::search_files(&home_dir(), &fq, 5);
            if hits.is_empty() {
                st.show_caption("No matching files found");
                st.push_log("file search: no matches in Desktop/Downloads/Documents");
            } else {
                for h in &hits {
                    st.push_log(&format!("found: {} ({} bytes)", h.path.display(), h.size_bytes));
                }
                let first = hits[0].path.display().to_string();
                st.show_caption(&format!("Found: {}", hits[0].path.file_name().unwrap_or_default().to_string_lossy()));
                let mut launcher = WinLauncher;
                if fq.latest_only {
                    let _ = launcher.open_target(&first);
                }
            }
            st.orb_mood = OrbMood::Success;
            st.show_orb();
            return;
        }

        // Clipboard AI (reads clipboard and sends focused prompt to AI brain)
        if let Some(instr) = features::parse_clipboard_ai(&text) {
            let clip = read_clipboard_text();
            if clip.is_empty() {
                st.show_caption("Clipboard is empty");
                st.push_log("clipboard AI: clipboard is empty");
                return;
            }
            let clipped: String = clip.chars().take(4000).collect();
            let prompt = format!("{instr}\n\n{clipped}");
            st.orb_mood = OrbMood::Thinking;
            st.show_orb();
            st.show_caption("Processing clipboard...");
            let _ = st.cmd_tx.send(GuiCommand::Submit {
                text: prompt,
                mode: Mode::DryRun,
                private_app: st.settings.private_app.clone(),
            });
            return;
        }

        let mode = st.settings.parsed_mode();

        // Fast local path in Drive mode: single-step `open <app>` and `type <text>`
        // execute in milliseconds without waiting for a brain round-trip or API quota.
        if mode == Mode::Drive
            && let Some(fast) = features::parse_fast_local(&text)
        {
            match fast {
                FastLocalAction::Open(target) => {
                    let mut launcher = WinLauncher;
                    match launcher.open_target(&target) {
                        Ok(()) => {
                            let suggestion = st.habits.record_launch(&target);
                            let _ = habits::save_habits(&st.habits_path, &st.habits);
                            st.orb_mood = OrbMood::Success;
                            st.show_orb();
                            if let Some(next_app) = suggestion {
                                st.suggested_app = Some((next_app.clone(), Instant::now()));
                                st.show_caption(&format!("Opened {target} · Next: {next_app}? (say 'yes')"));
                            } else {
                                st.show_caption(&format!("Opened {target}"));
                            }
                            st.push_log(&format!("fast open: {target}"));
                            return;
                        }
                        Err(e) => {
                            st.push_log(&format!("fast open fallback ({e})"));
                        }
                    }
                }
                FastLocalAction::TypeText(body) => {
                    let cmd_raw = st.hwnd_cmd.0 as isize;
                    let char_count = body.chars().count();
                    let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(80));
                        send_unicode_text_now(&body);
                        let _ = ShowWindow(HWND(cmd_raw as _), SW_SHOWNA);
                    });
                    st.orb_mood = OrbMood::Success;
                    st.show_orb();
                    st.show_caption("Typed text");
                    st.push_log(&format!("fast type: {char_count} chars"));
                    return;
                }
            }
        }

        let _ = st.cmd_tx.send(GuiCommand::Submit {
            text,
            mode,
            private_app: st.settings.private_app.clone(),
        });
        if mode == Mode::Drive && !st.live_on {
            // Yield focus and clear the screen while drive input executes so
            // Victor never eats its own keystrokes or blocks bottom controls.
            st.hid_for_drive = true;
            let _ = ShowWindow(st.hwnd_cmd, SW_HIDE);
        }
    }
}

unsafe extern "system" fn confirm_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false)
            }
            WM_DRAWITEM => draw_victor_button(st, lparam),
            WM_TIMER if wparam.0 == CONFIRM_TICK_TIMER => {
                if let Some(p) = &st.active_confirm {
                    if p.expired() {
                        st.resolve_confirm(false);
                        return LRESULT(0);
                    }
                    let rem = p.remaining_s().ceil() as i32;
                    if let Ok(lbl) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), IDC_CONFIRM_TIMER_LBL as i32) {
                        let s = HSTRING::from(format!("{rem}s"));
                        let _ = SetWindowTextW(lbl, &s);
                    }
                    if p.can_approve()
                        && let Ok(btn) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), IDC_CONFIRM_APPROVE as i32)
                    {
                        let _ = EnableWindow(btn, true);
                    }
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as isize;
                if id == IDC_CONFIRM_APPROVE {
                    st.resolve_confirm(true);
                } else if id == IDC_CONFIRM_DENY {
                    st.resolve_confirm(false);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUiState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), true)
            }
            WM_DRAWITEM => draw_victor_button(st, lparam),
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as isize;
                if id == IDC_SET_SAVE_BTN {
                    if let Ok(p) = GetDlgItem(Some(hwnd), IDC_SET_PROVIDER as i32) {
                        st.settings.provider = get_window_text_string(p).trim().to_string();
                    }
                    if let Ok(lp) = GetDlgItem(Some(hwnd), IDC_SET_LIVE_PROVIDER as i32) {
                        st.settings.live_provider = get_window_text_string(lp).trim().to_string();
                    }
                    if let Ok(d) = GetDlgItem(Some(hwnd), IDC_SET_DECIDER as i32) {
                        st.settings.decider = get_window_text_string(d).trim().to_string();
                    }
                    if let Ok(s) = GetDlgItem(Some(hwnd), IDC_SET_STT as i32) {
                        st.settings.stt = get_window_text_string(s).trim().to_string();
                    }
                    let mut saved_env: Option<&'static str> = None;
                    if let Ok(ak) = GetDlgItem(Some(hwnd), IDC_SET_APIKEY as i32) {
                        let key_val = get_window_text_string(ak).trim().to_string();
                        if !key_val.is_empty() {
                            let env_name = api_key_env_for_provider(&st.settings.provider)
                                .or_else(|| api_key_env_for_provider(&st.settings.live_provider))
                                .unwrap_or("GEMINI_API_KEY");
                            // Single-process update before any newly spawned bundled brain reads env.
                            std::env::set_var(env_name, &key_val);
                            persist_user_env(env_name, &key_val);
                            let _ = SetWindowTextW(ak, w!(""));
                            saved_env = Some(env_name);
                        }
                    }
                    if let Ok(c) = GetDlgItem(Some(hwnd), IDC_SET_DRIVE_CHK as i32) {
                        st.settings.drive_consent =
                            SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1;
                    }
                    if let Ok(c) = GetDlgItem(Some(hwnd), IDC_SET_DRAWVIS_CHK as i32) {
                        st.settings.drawings_visible =
                            SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1;
                    }
                    if let Ok(c) = GetDlgItem(Some(hwnd), IDC_SET_SPEAK_CHK as i32) {
                        st.settings.speak_live =
                            SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1;
                    }
                    if let Ok(c) = GetDlgItem(Some(hwnd), IDC_SET_CONFIRM_CHK as i32) {
                        st.settings.confirmations =
                            SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1;
                    }
                    if let Ok(c) = GetDlgItem(Some(hwnd), IDC_SET_STARTUP_CHK as i32) {
                        let want = SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1;
                        if want != st.settings.launch_at_startup {
                            st.settings.launch_at_startup = want;
                            let _ = set_startup_shortcut(want);
                        }
                    }
                    if let Ok(c) = GetDlgItem(Some(hwnd), IDC_SET_WAKE_CHK as i32) {
                        st.settings.auto_wake_on_speech =
                            SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1;
                    }
                    st.show_orb();
                    st.settings.onboarded = true;
                    let _ = save_settings_to(&st.settings_path, &st.settings);
                    let _ = write_brain_toml_fields(&st.toml_path, &st.settings);
                    st.send_session_config();
                    st.sync_key_status();
                    if let Some(env_name) = saved_env {
                        st.push_log(&format!("saved {env_name} and settings cleanly"));
                    } else {
                        st.push_log("settings saved (bundled brain restarts automatically; external brain needs restart)");
                    }
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else if id == IDC_SET_TESTKEY_BTN {
                    let typed_prov = GetDlgItem(Some(hwnd), IDC_SET_PROVIDER as i32)
                        .ok()
                        .map(|h| get_window_text_string(h).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| st.settings.provider.clone());
                    let typed_key = GetDlgItem(Some(hwnd), IDC_SET_APIKEY as i32)
                        .ok()
                        .map(|h| get_window_text_string(h).trim().to_string())
                        .unwrap_or_default();
                    if let Ok(lbl) = GetDlgItem(Some(hwnd), IDC_SET_KEYSTATUS as i32) {
                        let _ = SetWindowTextW(lbl, w!("Testing key..."));
                    }
                    spawn_key_test(st.hwnd_host.0 as isize, st.ev_tx.clone(), typed_prov, typed_key);
                } else if id == IDC_SET_GETKEY_BTN {
                    let _ = ShellExecuteW(None, w!("open"), w!("https://aistudio.google.com/apikey"), None, None, SW_SHOW);
                } else if id == IDC_SET_SHORTCUT_BTN {
                    match create_user_shortcuts() {
                        Ok(()) => st.push_log("pinned Victor AI shortcut to Desktop and Start Menu"),
                        Err(e) => st.push_log(&format!("shortcut error: {e}")),
                    }
                } else if id == IDC_SET_UPDATE_BTN {
                    if let Ok(lbl) = GetDlgItem(Some(hwnd), IDC_SET_KEYSTATUS as i32) {
                        let _ = SetWindowTextW(lbl, w!("Checking updates..."));
                    }
                    spawn_update_check(st.hwnd_host.0 as isize, st.ev_tx.clone());
                } else if id == IDC_SET_VOICE_BTN {
                    if let Ok(lbl) = GetDlgItem(Some(hwnd), IDC_SET_KEYSTATUS as i32) {
                        let _ = SetWindowTextW(lbl, w!("Checking STT..."));
                    }
                    spawn_voice_install(st.hwnd_host.0 as isize, st.ev_tx.clone());
                } else if id == IDC_SET_OLLAMA_BTN {
                    if let Ok(lbl) = GetDlgItem(Some(hwnd), IDC_SET_KEYSTATUS as i32) {
                        let _ = SetWindowTextW(lbl, w!("Checking Ollama..."));
                    }
                    spawn_ollama_check(st.hwnd_host.0 as isize, st.ev_tx.clone());
                } else if id == IDC_SET_MEMORY_BTN {
                    let _ = memory::save_memory(&st.memory_path, &st.memory);
                    let wpath = HSTRING::from(st.memory_path.display().to_string());
                    let _ = ShellExecuteW(None, w!("open"), w!("notepad.exe"), &wpath, None, SW_SHOW);
                    st.push_log("opened ~/.freefall/memory.json in Notepad");
                } else if id == IDC_HIST_REPLAY_BTN
                    && let Ok(lb) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), IDC_HIST_LIST as i32)
                {
                    let idx = SendMessageW(lb, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0;
                    if idx >= 0 && (idx as usize) < st.history.len() {
                        let req = st.history[idx as usize].request.clone();
                        st.last_request = Some(req.clone());
                        let _ = st.cmd_tx.send(GuiCommand::Submit {
                            text: req,
                            mode: st.settings.parsed_mode(),
                            private_app: st.settings.private_app.clone(),
                        });
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        st.show_command_box();
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn connect_gui_client(
    brain_url: &str,
    settings: &GuiSettings,
    ev_tx: &Sender<GuiEvent>,
    confirm_replies: &Arc<Mutex<VecDeque<ConfirmReply>>>,
    host_hwnd: isize,
    overlay: &WinOverlayWindow,
) -> Result<(Client<WsTransport>, Option<brain::StartedBrain>, Monitor), String> {
    let exe = std::env::current_exe().unwrap_or_default();
    if !settings.voice_name.trim().is_empty() {
        unsafe {
            std::env::set_var("FREEFALL_LIVE_VOICE", settings.voice_name.trim());
        }
    }
    if !settings.voice_personality.trim().is_empty() {
        unsafe {
            std::env::set_var("FREEFALL_VOICE_PERSONALITY", settings.voice_personality.trim());
        }
    }
    let ensured = brain::ensure(brain_url, &exe, brain::START_WAIT)?;
    let monitor = Monitor::start()?;
    let mode = settings.parsed_mode();
    let target: Option<TargetBinding> = settings
        .private_app
        .as_deref()
        .map(win::find_target)
        .transpose()?;
    let backends: Backends = win::backends(target, mode == Mode::Background)?;

    let mut cfg = ClientConfig::new(crate::CLIENT_NAME);
    cfg.mode = mode;
    cfg.drive_consent = settings.drive_consent;
    cfg.confirmations = if settings.confirmations {
        Some(true)
    } else if ensured.started.is_some() {
        Some(false)
    } else {
        None
    };
    cfg.drawings_visible = settings.drawings_visible;
    cfg.live_capable = true;
    cfg.speak_live = settings.speak_live;
    cfg.owner_token = ensured.owner_token.or_else(|| owner::from_env(&ensured.url));

    if let Some(name) = &settings.private_app {
        let displays = backends.capture.displays();
        let display = match displays.as_slice() {
            [] => 1,
            [only] => only.id,
            ds => private_display(target.unwrap_or(FAKE_TARGET), ds, &backends.capture.windows()).unwrap_or(ds[0].id),
        };
        cfg.scope = CaptureScope::Private {
            display,
            binding: target.unwrap_or(FAKE_TARGET),
            name: name.clone(),
        };
    }

    let transport = WsTransport::connect(&ensured.url, Duration::from_secs(5))?;
    let mut client = Client::new(cfg, transport, backends);
    client.set_overlay(Box::new(overlay.shared()));
    client.set_audio(Box::new(WinAudio::new()));
    client.set_launcher(Box::new(WinLauncher));
    client.set_ui(Box::new(GuiSessionBridge::new(
        ev_tx.clone(),
        Arc::clone(confirm_replies),
        Some(Arc::new(move || unsafe {
            let _ = PostMessageW(Some(HWND(host_hwnd as _)), WM_APP_WORKER_EVENT, WPARAM(0), LPARAM(0));
        })),
    )));
    let created = client.start(Duration::from_secs(5))?;
    let _ = ev_tx.send(GuiEvent::SessionCreated(created));
    unsafe {
        let _ = PostMessageW(Some(HWND(host_hwnd as _)), WM_APP_WORKER_EVENT, WPARAM(0), LPARAM(0));
    }
    Ok((client, ensured.started, monitor))
}

fn run_session_worker(
    brain_url: String,
    mut settings: GuiSettings,
    cmd_rx: Receiver<GuiCommand>,
    ev_tx: Sender<GuiEvent>,
    confirm_replies: Arc<Mutex<VecDeque<ConfirmReply>>>,
    host_hwnd: isize,
) {
    let notify = |ev: GuiEvent| {
        let _ = ev_tx.send(ev);
        unsafe {
            let _ = PostMessageW(Some(HWND(host_hwnd as _)), WM_APP_WORKER_EVENT, WPARAM(0), LPARAM(0));
        }
    };

    if let Err(e) = win::init() {
        notify(GuiEvent::Status(format!("init error: {e}")));
        return;
    }
    let overlay = match WinOverlayWindow::spawn(settings.drawings_visible) {
        Ok(o) => o,
        Err(e) => {
            notify(GuiEvent::Status(format!("overlay error: {e}")));
            return;
        }
    };

    let mut conn: Option<(Client<WsTransport>, Option<brain::StartedBrain>, Monitor)> = None;
    let mut pending_submits: VecDeque<(String, Mode, Option<String>)> = VecDeque::new();
    let mut last_frame = Instant::now() - Duration::from_secs(10);
    let mut prev_results = 0usize;
    let mut need_reconnect = true;

    loop {
        if need_reconnect {
            drop(conn.take());
            prev_results = 0;
            match connect_gui_client(&brain_url, &settings, &ev_tx, &confirm_replies, host_hwnd, &overlay) {
                Ok(c) => {
                    conn = Some(c);
                    need_reconnect = false;
                }
                Err(e) => {
                    notify(GuiEvent::Status(format!("brain error: {e}")));
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }

        if let Some((c, _, _)) = &mut conn {
            while let Some((text, mode, private_app)) = pending_submits.pop_front() {
                if settings.parsed_mode() != mode || settings.private_app != private_app {
                    pending_submits.push_front((text, mode, private_app));
                    break;
                }
                if last_frame.elapsed() >= Duration::from_millis(2000) {
                    let _ = c.capture_once();
                    last_frame = Instant::now();
                }
                if let Err(e) = c.send_text(&text) {
                    notify(GuiEvent::Status(format!("send failed: {e}")));
                    need_reconnect = true;
                    break;
                }
            }
        }

        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                GuiCommand::Quit => return,
                GuiCommand::ConfigureSession {
                    mode,
                    private_app,
                    drive_consent,
                    drawings_visible,
                    speak_live,
                    confirmations,
                } => {
                    settings.mode = mode.as_str().into();
                    settings.private_app = private_app;
                    settings.drive_consent = drive_consent;
                    settings.drawings_visible = drawings_visible;
                    settings.speak_live = speak_live;
                    settings.confirmations = confirmations;
                    need_reconnect = true;
                }
                GuiCommand::Submit { text, mode, private_app } => {
                    if settings.parsed_mode() != mode || settings.private_app != private_app {
                        settings.mode = mode.as_str().into();
                        settings.private_app = private_app.clone();
                        drop(conn.take());
                        match connect_gui_client(&brain_url, &settings, &ev_tx, &confirm_replies, host_hwnd, &overlay) {
                            Ok(c) => {
                                conn = Some(c);
                                prev_results = 0;
                            }
                            Err(e) => {
                                notify(GuiEvent::Status(format!("connect error: {e}")));
                                need_reconnect = true;
                                continue;
                            }
                        }
                    }
                    if let Some((c, _, _)) = &mut conn {
                        if last_frame.elapsed() >= Duration::from_millis(2000) {
                            let _ = c.capture_once();
                            last_frame = Instant::now();
                        }
                        if let Err(e) = c.send_text(&text) {
                            notify(GuiEvent::Status(format!("send failed: {e}")));
                            pending_submits.push_back((text, mode, private_app));
                            need_reconnect = true;
                        }
                    } else {
                        pending_submits.push_back((text, mode, private_app));
                        notify(GuiEvent::Status("Queued — connecting to brain...".into()));
                    }
                }
                GuiCommand::SetMic(on) => {
                    if let Some((c, _, _)) = &mut conn {
                        if on {
                            let _ = c.capture_once();
                            notify(GuiEvent::Status("Mic recording... speak now, then click Stop Mic".into()));
                        } else {
                            notify(GuiEvent::Status("Processing voice...".into()));
                        }
                        if let Err(e) = c.set_mic_active(on) {
                            notify(GuiEvent::Status(format!("mic error: {e}")));
                        }
                    } else {
                        notify(GuiEvent::Status("mic ignored: not connected to brain (check mode/settings)".into()));
                    }
                }
                GuiCommand::ToggleLive { on, provider, speak } => {
                    if let Some((c, _, _)) = &mut conn {
                        if on {
                            let _ = c.capture_once();
                            last_frame = Instant::now();
                            if let Err(e) = c.start_live(provider, Some(speak)) {
                                notify(GuiEvent::Status(format!("live start error: {e}")));
                            }
                        } else if let Err(e) = c.stop_live() {
                            notify(GuiEvent::Status(format!("live stop error: {e}")));
                        }
                    } else {
                        notify(GuiEvent::Status("live ignored: not connected to brain (check mode/settings)".into()));
                    }
                }
                GuiCommand::ClearDrawings => {
                    let mut ov = overlay.shared();
                    let ids = freefall_client_core::backend::Overlay::clear(&mut ov, true);
                    if let Some((c, _, _)) = &mut conn
                        && let Some(ids) = ids
                    {
                        let _ = c.send_draw_event(&freefall_client_core::protocol::DrawEvent {
                            kind: freefall_client_core::protocol::DrawKind::Cleared,
                            ids: (!ids.is_empty()).then_some(ids),
                            by: Some(freefall_client_core::protocol::DrawBy::User),
                        });
                    }
                }
                GuiCommand::SetDrawPaused(paused) => {
                    let mut ov = overlay.shared();
                    freefall_client_core::backend::Overlay::set_paused(&mut ov, paused);
                }
                GuiCommand::SetDrawVisible(vis) => {
                    settings.drawings_visible = vis;
                    let mut ov = overlay.shared();
                    freefall_client_core::backend::Overlay::set_visible(&mut ov, vis);
                }
                GuiCommand::SetSpeakLive(speak) => {
                    settings.speak_live = speak;
                    if let Some((c, _, _)) = &mut conn {
                        c.cfg.speak_live = speak;
                        if !speak && let Some(a) = c.audio_mut() {
                            a.flush_voice();
                        }
                    }
                }
                GuiCommand::StopAll => {
                    let mut ov = overlay.shared();
                    let _ = freefall_client_core::backend::Overlay::clear(&mut ov, true);
                    if let Some((c, _, _)) = &mut conn {
                        let _ = c.release_input();
                        if c.live_on() {
                            let _ = c.stop_live();
                        }
                    }
                }
            }
        }

        if let Some((c, _, monitor)) = &mut conn {
            let events = monitor.drain();
            for ev in events {
                if let Err(e) = c.on_user_event(ev) {
                    notify(GuiEvent::Status(format!("user event error: {e}")));
                }
            }
            if c.stopped() {
                need_reconnect = true;
                continue;
            }
            let pump_ms = if c.live_on() || c.mic_active() { 8 } else { 16 };
            if let Err(e) = c.pump_drain(Duration::from_millis(pump_ms)) {
                notify(GuiEvent::Status(format!("session closed: {e}")));
                need_reconnect = true;
                continue;
            }
            let cmd_ran = c.results.len() != prev_results;
            prev_results = c.results.len();
            let frame_interval = if c.live_on() {
                Duration::from_millis(1000)
            } else {
                Duration::from_millis(1500)
            };
            if (cmd_ran && last_frame.elapsed() >= Duration::from_millis(120)) || last_frame.elapsed() >= frame_interval
            {
                let _ = c.capture_once();
                last_frame = Instant::now();
            }
        } else {
            thread::sleep(Duration::from_millis(100));
        }
    }
}
