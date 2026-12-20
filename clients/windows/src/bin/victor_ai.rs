//! Standalone GUI-subsystem launcher for Victor AI (`Victor AI.exe`).
//! Starts with zero console window directly into the Win32 Tray + CommandBar.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use freefall_client_core::protocol::{DEFAULT_BRAIN_URL, Mode};
    if let Err(e) = freefall_windows::win::gui::run_gui(DEFAULT_BRAIN_URL, Mode::Drive, None) {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows::core::{HSTRING, w};
        let msg = HSTRING::from(format!("Victor AI failed to start:\n\n{e}"));
        // SAFETY: valid null-terminated UTF-16 message strings with no parent window.
        unsafe {
            let _ = MessageBoxW(None, &msg, w!("Victor AI"), MB_OK | MB_ICONERROR);
        }
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("victor-ai runs on Windows only");
    std::process::exit(2);
}
