//! Freefall client for Windows.
//!
//! The session, protocol, safety and privacy rules come from
//! `freefall-client-core`. This crate adds the Windows backends:
//!
//! - capture: Windows.Graphics.Capture. Full screen (the default): one
//!   monitor item. Private mode (opt-in): one item per top-level window of
//!   the bound process (pid plus creation time), composited on black; no
//!   window, no frame ([`frame`], [`winlist`], `win::capture`).
//! - accessibility: UI Automation, one cache request on the target's own
//!   windows; password fields are never read ([`uia`], `win::ax`).
//! - input: UIA patterns (Invoke, Toggle, Select, Value, SetFocus) for
//!   element lines and posted window messages for raw lines in background
//!   mode, never moving the pointer ([`background`]); SendInput tagged with
//!   EVENT_TAG only in drive mode, refused while a modifier is held ([`keys`]).
//! - user monitor: low-level keyboard and mouse hooks; Esc twice stops
//!   everything, user input takes over ([`hooks`], `win::monitor`).
//!
//! Everything that decides something is OS-neutral and tested on any OS.
//! The `win` module only calls the Windows APIs and is compiled on Windows
//! (checked from a Mac with `make check-windows`).

pub mod audio;
pub mod background;
pub mod brain;
pub mod clip_sync;
pub mod context_reminders;
pub mod defense;
pub mod doc_index;
pub mod features;
pub mod focus;
pub mod frame;
pub mod gui;
pub mod habits;
pub mod hooks;
pub mod keys;
pub mod macros;
pub mod memory;
pub mod overlay;
pub mod scenes;
pub mod sfx;
pub mod uia;
pub mod undo;
pub mod voice_gate;
pub mod winlist;

#[cfg(windows)]
pub mod win;

use freefall_client_core::consent::Gate;
use freefall_client_core::fakes;
use freefall_client_core::protocol::{DEFAULT_BRAIN_URL, Mode};
use freefall_client_core::runner::{self, Args, FAKE_TARGET, RunHooks};

pub const CLIENT_NAME: &str = concat!(
    "freefall-windows/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

/// Shown before the first frame: what is shared, with whom, and how to stop.
pub fn disclosure(a: &Args) -> String {
    let what = match &a.private {
        Some(name) => format!("only the windows of {name} (Private mode)"),
        None => "your full screen (display 1)".into(),
    };
    format!(
        "Freefall is sharing {what} with the brain at {} until this run ends. \
         Windows draws a yellow border around what is shared. Press Esc twice to stop everything. \
         Esc twice may not reach Freefall while a window running as administrator has focus; \
         click another window first, or close this terminal to stop.",
        a.brain
    )
}

pub struct WinOptions {
    pub gui: bool,
    pub live: bool,
    pub draw_visible: bool,
    pub speak: bool,
    pub gui_mode: Mode,
    pub gui_private: Option<String>,
    pub gui_brain: String,
}

pub fn split_win_options(args: &[String]) -> Result<(WinOptions, Vec<String>), String> {
    let mut opts = WinOptions {
        gui: false,
        live: false,
        draw_visible: true,
        speak: true,
        gui_mode: Mode::DryRun,
        gui_private: None,
        gui_brain: DEFAULT_BRAIN_URL.into(),
    };
    let mut rest = Vec::with_capacity(args.len());
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--gui" => opts.gui = true,
            "--live" => opts.live = true,
            "--hide-drawings" => opts.draw_visible = false,
            "--mute" => opts.speak = false,
            other => {
                if other == "--mode" && i + 1 < args.len() {
                    if let Some(m) = Mode::parse(&args[i + 1]) {
                        opts.gui_mode = m;
                    }
                } else if other == "--private" && i + 1 < args.len() {
                    opts.gui_private = Some(args[i + 1].clone());
                } else if other == "--brain" && i + 1 < args.len() {
                    opts.gui_brain = args[i + 1].clone();
                }
                rest.push(args[i].clone());
            }
        }
        i += 1;
    }
    Ok((opts, rest))
}

/// The binary: `--fake` runs the fake backends on any OS; `--gui` launches the
/// Windows Tray/CommandBox/ConfirmPill/Guide desktop app; otherwise CLI run.
pub fn main() -> i32 {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let (opts, args) = match split_win_options(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if opts.gui {
        return runner::exit_code(run_gui_app(&opts));
    }
    let a = match runner::parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let print = |line: String| println!("{line}");
    let result = if a.fake {
        // --fake never starts a brain: it is the Start menu entry's check
        // for one that already answers.
        let backends = fakes::backends(a.private.as_ref().map(|_| FAKE_TARGET)).0;
        runner::run_with_output(CLIENT_NAME, &a, backends, RunHooks::fake(), print).map_err(explain)
    } else {
        run_real(&a, &opts, print)
    };
    runner::exit_code(result)
}

#[cfg(windows)]
fn run_gui_app(opts: &WinOptions) -> Result<(), String> {
    win::gui::run_gui(&opts.gui_brain, opts.gui_mode, opts.gui_private.clone())
}

#[cfg(not(windows))]
fn run_gui_app(_opts: &WinOptions) -> Result<(), String> {
    Err("--gui runs on Windows only".into())
}

/// A real run, with the bundled brain started first when none listens
/// (public #1213), before anything is shared.
fn run_real(a: &Args, opts: &WinOptions, print: impl FnMut(String)) -> Result<(), String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let ensured = brain::ensure(&a.brain, &exe, brain::START_WAIT)?;
    let mut started = ensured.started;
    if let Some(b) = &started {
        for note in b.notes() {
            eprintln!("brain: {note}");
        }
    }
    // The brain may listen on the next free port (another program held the asked one).
    let a = &Args {
        brain: ensured.url,
        ..a.clone()
    };
    let owner_token = ensured.owner_token;
    // A run without --text only checks the connection: no capture backend,
    // no input hooks; the fake ones stand in and no frame is sent. It still
    // proves the token of the brain this run started.
    let result = if a.text.is_none() {
        let backends = fakes::backends(None).0;
        let hooks = RunHooks {
            owner_token,
            ..RunHooks::fake()
        };
        runner::run_with_output(CLIENT_NAME, a, backends, hooks, print)
    } else {
        real(a, opts, owner_token, print)
    };
    match &mut started {
        // The brain this run started: if it died, its own output says why.
        Some(b) => result.map_err(|e| match b.exited() {
            Some(why) => format!("{e}\n{why}"),
            None => e,
        }),
        None => result.map_err(explain),
    }
}

/// "cannot reach the brain" alone does not say what to do: add how to start
/// one. Only for a brain this run did not start.
pub fn explain(error: String) -> String {
    if error.starts_with("cannot reach the brain:") {
        format!("{error}\n{}", brain::START_HINT)
    } else {
        error
    }
}

#[cfg(windows)]
fn real(a: &Args, opts: &WinOptions, owner_token: Option<String>, output: impl FnMut(String)) -> Result<(), String> {
    win::init()?;
    let target = a.private.as_deref().map(win::find_target).transpose()?;
    let backends = win::backends(target, a.mode == freefall_client_core::protocol::Mode::Background)?;
    let monitor = win::monitor::Monitor::start()?;
    let overlay_win = win::overlay::WinOverlayWindow::spawn(opts.draw_visible && a.private.is_none())?;
    let hooks = RunHooks {
        // Unused without --private (full screen binds nothing).
        target: target.unwrap_or(FAKE_TARGET),
        // The session owns the monitor; the hooks come off when it ends.
        user_events: Box::new(move || monitor.drain()),
        // What is shared, printed once the user said yes.
        consent: Some(Gate::terminal(a.yes).sharing(disclosure(a))),
        owner_token,
    };
    let live = opts.live;
    let speak = opts.speak;
    let draw_vis = opts.draw_visible;
    let res = runner::run_with_setup(CLIENT_NAME, a, backends, hooks, output, |client| {
        client.cfg.drawings_visible = draw_vis && a.private.is_none();
        client.cfg.live_capable = live;
        client.cfg.speak_live = speak;
        client.set_overlay(Box::new(overlay_win.shared()));
        client.set_launcher(Box::new(win::launcher::WinLauncher));
        if live {
            client.set_audio(Box::new(win::audio::WinAudio::new()));
        }
    });
    drop(overlay_win);
    res
}

#[cfg(not(windows))]
fn real(a: &Args, _opts: &WinOptions, owner_token: Option<String>, _: impl FnMut(String)) -> Result<(), String> {
    let _ = RunHooks {
        target: FAKE_TARGET,
        user_events: Box::new(Vec::new),
        consent: Some(Gate::terminal(a.yes)),
        owner_token,
    };
    Err("the real Windows backends run on Windows only; use --fake here".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_name_reports_the_package_release() {
        let release = CLIENT_NAME.strip_prefix("freefall-windows/").unwrap();
        assert!(release.split('.').eq(env!("CARGO_PKG_VERSION").split('.').take(2)));
    }

    #[test]
    fn the_disclosure_names_what_is_shared() {
        let full = runner::parse_args(&["--fake".to_string()]).unwrap();
        assert!(disclosure(&full).contains("full screen"));
        assert!(disclosure(&full).contains("Esc twice"));
        assert!(
            disclosure(&full).contains("running as administrator has focus"),
            "the hooks' known gap is said"
        );
        let private = runner::parse_args(&["--private".to_string(), "notepad".to_string()]).unwrap();
        assert!(disclosure(&private).contains("only the windows of notepad"));
    }

    #[test]
    fn a_refused_brain_says_how_to_start_one() {
        let refused = "cannot reach the brain: connection refused (os error 10061)".to_string();
        let explained = explain(refused.clone());
        assert!(explained.starts_with(&refused));
        assert!(explained.contains("freefall-brain.cmd"), "{explained}");
        assert!(explained.contains("--port"), "{explained}");
        let other = "handshake failed: bad response".to_string();
        assert_eq!(explain(other.clone()), other);
    }

    #[test]
    fn real_backends_say_where_they_run() {
        #[cfg(not(windows))]
        {
            let (opts, rest) = split_win_options(&[]).unwrap();
            assert!(
                real(&runner::parse_args(&rest).unwrap(), &opts, None, |_| {})
                    .unwrap_err()
                    .contains("Windows only")
            );
        }
    }

    #[test]
    fn parses_windows_gui_and_live_flags() {
        let raw: Vec<String> = [
            "--gui",
            "--live",
            "--hide-drawings",
            "--mute",
            "--mode",
            "guide",
            "--private",
            "notepad",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (opts, rest) = split_win_options(&raw).unwrap();
        assert!(opts.gui && opts.live && !opts.draw_visible && !opts.speak);
        assert_eq!(opts.gui_mode, Mode::Guide);
        assert_eq!(opts.gui_private.as_deref(), Some("notepad"));
        assert_eq!(rest, vec!["--mode", "guide", "--private", "notepad"]);
    }
}
