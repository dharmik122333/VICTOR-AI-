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

use freefall_client_core::backend::Backends;
use freefall_client_core::owner;
use freefall_client_core::privacy::{CaptureScope, TargetBinding, private_display};
use freefall_client_core::protocol::{ConfirmReply, Mode};
use freefall_client_core::runner::FAKE_TARGET;
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DeleteObject, FF_SWISS,
    FW_NORMAL, FW_SEMIBOLD, HBRUSH, HFONT, OUT_DEFAULT_PRECIS, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_RETURN,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_GETLBTEXT, CB_GETLBTEXTLEN,
    CB_RESETCONTENT, CB_SETCURSEL, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GetCursorPos, GetDlgItem, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GWLP_USERDATA,
    HWND_TOPMOST, IDI_APPLICATION, IsDialogMessageW, IsWindowVisible, KillTimer, LB_ADDSTRING, LB_GETCURSEL,
    LB_RESETCONTENT, LB_SETCURSEL, LoadIconW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW,
    SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SW_SHOWNA, SWP_NOACTIVATE, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORDLG, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::brain;
use crate::gui::{
    ConfirmPrompt, GuiCommand, GuiEvent, GuiSessionBridge, GuiSettings, HistoryItem, api_key_env_for_provider,
    append_history_to, brain_config_path, gui_history_path, gui_settings_path, home_dir, load_history_from,
    load_settings_from, save_settings_to, write_brain_toml_fields,
};
use crate::win;
use crate::win::audio::WinAudio;
use crate::win::launcher::WinLauncher;
use crate::win::monitor::Monitor;
use crate::win::overlay::WinOverlayWindow;
use crate::win::probe;

const WM_APP_TRAY: u32 = WM_APP + 10;
const WM_APP_WORKER_EVENT: u32 = WM_APP + 11;
const HOTKEY_TOGGLE_ID: i32 = 1;
const TRAY_UID: u32 = 1;
const CONFIRM_TICK_TIMER: usize = 201;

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

// Standard Win32 style constants (avoid submodule import differences)
const BS_AUTOCHECKBOX_U32: u32 = 0x0003;
const CBS_DROPDOWNLIST_U32: u32 = 0x0003;
const LBS_NOTIFY_U32: u32 = 0x0001;
const EM_SETSEL_MSG: u32 = 0x00B1;
const EM_SCROLLCARET_MSG: u32 = 0x00B7;
const EM_REPLACESEL_MSG: u32 = 0x00C2;

struct AppUiState {
    settings: GuiSettings,
    settings_path: PathBuf,
    toml_path: PathBuf,
    history_path: PathBuf,
    history: Vec<HistoryItem>,
    cmd_tx: Sender<GuiCommand>,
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

    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    font_ui: HFONT,
    font_bold: HFONT,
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
        let tip = format!("Victor ({}) - {}", self.settings.mode, self.status_text);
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
            }
        }
    }

    fn restore_after_drive(&mut self) {
        if self.hid_for_drive {
            self.hid_for_drive = false;
            unsafe {
                let _ = ShowWindow(self.hwnd_cmd, SW_SHOWNA);
            }
        }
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
                if len > 14_000 {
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
            (sw - 540) / 2,
            ((sh - 568) / 2 - 40).max(24),
            540,
            568,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("settings window: {e}"))?;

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
        let bg_brush = CreateSolidBrush(COLORREF(0x0022_1E1B)); // dark RGB(27, 30, 34) -> 0x00BBGGRR
        let input_brush = CreateSolidBrush(COLORREF(0x002E_2925));

        build_cmd_controls(hwnd_cmd, hinst.into(), font_ui, font_bold, &settings);
        build_confirm_controls(hwnd_confirm, hinst.into(), font_ui, font_bold);
        build_settings_controls(hwnd_settings, hinst.into(), font_ui, font_bold, &settings);

        let history = load_history_from(&history_path);
        let state = Box::new(AppUiState {
            settings: settings.clone(),
            settings_path,
            toml_path,
            history_path,
            history,
            cmd_tx: cmd_tx.clone(),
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
            bg_brush,
            input_brush,
            font_ui,
            font_bold,
        });
        let raw_ptr = Box::into_raw(state) as isize;
        SetWindowLongPtrW(hwnd_host, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_cmd, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_confirm, GWLP_USERDATA, raw_ptr);
        SetWindowLongPtrW(hwnd_settings, GWLP_USERDATA, raw_ptr);

        let app_icon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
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
        ui.sync_key_status();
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
        child(hwnd, hinst, w!("BUTTON"), "Settings", WS_TABSTOP.0, 342, 8, 80, 26, IDC_SETTINGS_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "History", WS_TABSTOP.0, 428, 8, 76, 26, IDC_HISTORY_BTN, font);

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
        child(hwnd, hinst, w!("BUTTON"), "Clear Ink", WS_TABSTOP.0, 312, 40, 92, 26, IDC_CLEAR_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Stop (Esc)", WS_TABSTOP.0, 410, 40, 94, 26, IDC_STOP_BTN, font);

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
        child(hwnd, hinst, w!("BUTTON"), "Send", WS_TABSTOP.0 | 0x0001 /* BS_DEFPUSHBUTTON */, 298, 76, 56, 28, IDC_SEND_BTN, bold);
        child(hwnd, hinst, w!("BUTTON"), "PTT Mic", WS_TABSTOP.0, 360, 76, 66, 28, IDC_MIC_BTN, font);
        child(hwnd, hinst, w!("BUTTON"), "Live", WS_TABSTOP.0, 432, 76, 72, 28, IDC_LIVE_BTN, font);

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
        child(hwnd, hinst, w!("BUTTON"), "Approve", WS_TABSTOP.0, 212, 92, 94, 30, IDC_CONFIRM_APPROVE, bold);
        child(hwnd, hinst, w!("BUTTON"), "Deny (Esc)", WS_TABSTOP.0, 314, 92, 92, 30, IDC_CONFIRM_DENY, font);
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
        child(hwnd, hinst, w!("STATIC"), "Victor Windows Setup && Providers", 0, 16, 12, 400, 22, 1200, bold);
        child(hwnd, hinst, w!("STATIC"), "Planner Provider:", 0, 16, 44, 140, 22, 1210, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            &s.provider,
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            160,
            42,
            348,
            24,
            IDC_SET_PROVIDER,
            font,
        );
        child(hwnd, hinst, w!("STATIC"), "Live Provider:", 0, 16, 74, 140, 22, 1217, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            &s.live_provider,
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            160,
            72,
            348,
            24,
            IDC_SET_LIVE_PROVIDER,
            font,
        );
        child(hwnd, hinst, w!("STATIC"), "API Key (optional):", 0, 16, 104, 140, 22, 1218, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            "",
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | 0x0020 /* ES_PASSWORD */,
            160,
            102,
            246,
            24,
            IDC_SET_APIKEY,
            font,
        );
        child(hwnd, hinst, w!("BUTTON"), "Get Free Key", WS_TABSTOP.0, 412, 102, 96, 24, IDC_SET_GETKEY_BTN, font);
        child(hwnd, hinst, w!("STATIC"), "Safety Decider:", 0, 16, 134, 140, 22, 1211, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            &s.decider,
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            160,
            132,
            348,
            24,
            IDC_SET_DECIDER,
            font,
        );
        child(hwnd, hinst, w!("STATIC"), "Speech STT:", 0, 16, 164, 140, 22, 1212, font);
        child(
            hwnd,
            hinst,
            w!("EDIT"),
            &s.stt,
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            160,
            162,
            348,
            24,
            IDC_SET_STT,
            font,
        );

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
        child(hwnd, hinst, w!("BUTTON"), "Save Settings", WS_TABSTOP.0, 16, 308, 126, 28, IDC_SET_SAVE_BTN, bold);
        child(hwnd, hinst, w!("BUTTON"), "Pin Shortcut", WS_TABSTOP.0, 148, 308, 118, 28, IDC_SET_SHORTCUT_BTN, font);
        child(hwnd, hinst, w!("STATIC"), "", 0, 274, 314, 234, 20, IDC_SET_KEYSTATUS, font);

        child(hwnd, hinst, w!("STATIC"), "Recent History", 0, 16, 348, 200, 20, 1213, bold);
        child(
            hwnd,
            hinst,
            w!("LISTBOX"),
            "",
            WS_BORDER.0 | WS_VSCROLL.0 | LBS_NOTIFY_U32 | WS_TABSTOP.0,
            16,
            372,
            492,
            96,
            IDC_HIST_LIST,
            font,
        );
        child(hwnd, hinst, w!("BUTTON"), "Replay Selected", WS_TABSTOP.0, 16, 476, 140, 28, IDC_HIST_REPLAY_BTN, font);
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

unsafe fn dark_ctl_colors(st: &AppUiState, hdc: windows::Win32::Graphics::Gdi::HDC, is_edit: bool) -> LRESULT {
    unsafe {
        SetTextColor(hdc, COLORREF(0x00F2_F4F8));
        SetBkColor(hdc, COLORREF(if is_edit { 0x002E_2925 } else { 0x0022_1E1B }));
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
                    IDM_LIVE => {
                        st.live_on = !st.live_on;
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
                    IDM_QUIT => {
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
        let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT, w!("Quit Victor"));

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
            if matches!(l.label.as_str(), "Listening" | "Paused") {
                st.restore_after_drive();
            }
        }
        GuiEvent::Say(txt) => {
            st.last_reply = txt.clone();
            st.push_log(&format!("Victor: {txt}"));
        }
        GuiEvent::Error(e) => {
            st.push_log(&format!("error [{}]: {}", e.code, e.message));
        }
        GuiEvent::Safety(s) => {
            if let Some(out) = s.outcome {
                st.push_log(&format!("safety {}: {:?}", s.cmd_id, out));
            }
        }
        GuiEvent::Task(t) => {
            st.push_log(&format!("task {}: {}", t.state, t.title));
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
            st.status_text = "Waiting for confirmation".into();
            st.sync_tray_tip();
            st.show_confirm(p);
        }
        GuiEvent::LiveState(ls) => {
            st.live_on = ls.on;
            st.sync_live_button();
            if !ls.on {
                st.restore_after_drive();
            }
            st.push_log(&format!(
                "live: {} ({})",
                if ls.on { "ON" } else { "OFF" },
                ls.error.as_deref().or(ls.provider.as_deref()).unwrap_or("")
            ));
        }
        GuiEvent::LiveTranscript(tr) => {
            let tag = if matches!(tr.role, freefall_client_core::protocol::Speaker::User) {
                "You"
            } else {
                "Victor"
            };
            if tr.is_final == Some(false) {
                st.set_status_only(&format!("{tag}: {}", tr.text));
            } else {
                st.push_log(&format!("[live {tag}] {}", tr.text));
            }
        }
        GuiEvent::LiveActivity(_) | GuiEvent::FrameHold(_) => {}
        GuiEvent::Status(msg) => {
            st.status_text = msg.clone();
            st.sync_tray_tip();
            st.push_log(&msg);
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
            WM_CTLCOLORDLG => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false),
            WM_CTLCOLORSTATIC => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false),
            WM_CTLCOLOREDIT => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), true),
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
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
                        let _ = st.cmd_tx.send(GuiCommand::SetMic(st.mic_holding));
                    }
                    IDC_LIVE_BTN => {
                        st.live_on = !st.live_on;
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
                        st.sync_live_button();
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
        let mode = st.settings.parsed_mode();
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
            WM_CTLCOLORDLG => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false),
            WM_CTLCOLORSTATIC => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false),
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
            WM_CTLCOLORDLG => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false),
            WM_CTLCOLORSTATIC => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), false),
            WM_CTLCOLOREDIT => dark_ctl_colors(st, windows::Win32::Graphics::Gdi::HDC(wparam.0 as _), true),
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
                } else if id == IDC_SET_GETKEY_BTN {
                    let _ = ShellExecuteW(None, w!("open"), w!("https://aistudio.google.com/apikey"), None, None, SW_SHOW);
                } else if id == IDC_SET_SHORTCUT_BTN {
                    match create_user_shortcuts() {
                        Ok(()) => st.push_log("pinned Victor AI shortcut to Desktop and Start Menu"),
                        Err(e) => st.push_log(&format!("shortcut error: {e}")),
                    }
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
    cfg.confirmations = if settings.confirmations { Some(true) } else { None };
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
                    thread::sleep(Duration::from_secs(2));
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
                } => {
                    settings.mode = mode.as_str().into();
                    settings.private_app = private_app;
                    settings.drive_consent = drive_consent;
                    settings.drawings_visible = drawings_visible;
                    settings.speak_live = speak_live;
                    need_reconnect = true;
                }
                GuiCommand::Submit { text, mode, private_app } => {
                    if settings.parsed_mode() != mode || settings.private_app != private_app {
                        settings.mode = mode.as_str().into();
                        settings.private_app = private_app;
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
                        let _ = c.capture_once();
                        last_frame = Instant::now();
                        if let Err(e) = c.send_text(&text) {
                            notify(GuiEvent::Status(format!("send failed: {e}")));
                            need_reconnect = true;
                        }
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
            let pump_ms = if c.live_on() || c.mic_active() { 8 } else { 15 };
            if let Err(e) = c.pump_drain(Duration::from_millis(pump_ms)) {
                notify(GuiEvent::Status(format!("session closed: {e}")));
                need_reconnect = true;
                continue;
            }
            let cmd_ran = c.results.len() != prev_results;
            prev_results = c.results.len();
            let frame_interval = if c.live_on() {
                Duration::from_millis(400)
            } else {
                Duration::from_millis(450)
            };
            if (cmd_ran && last_frame.elapsed() >= Duration::from_millis(140)) || last_frame.elapsed() >= frame_interval
            {
                let _ = c.capture_once();
                last_frame = Instant::now();
            }
        } else {
            thread::sleep(Duration::from_millis(100));
        }
    }
}
