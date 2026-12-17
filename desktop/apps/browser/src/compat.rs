//! Open in Firefox (Task 45j): the one path the menu item "Open in
//! Firefox", the known-sites bar's button and the refusal screen's "Open
//! Firefox" button all take.
//!
//! What goes is `pikko_browser_core::handoff`'s: the page's address and
//! nothing else, to a Firefox private window from a private window. Firefox
//! is started directly from those words (no shell), with nothing on its
//! input or output and in a process group of its own, and the browser never
//! waits for it.

use std::ffi::OsStr;
use std::fmt;
use std::io::ErrorKind;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use pikko_browser_core::Origin;
use pikko_browser_core::handoff::{self, Handoff, Needs};

/// The known-sites bar.
pub const BAR: &str = "This site needs features Plutos Browser doesn't have yet. Open in Firefox?";
/// The bar's button and the menu item.
pub const OPEN_IN_FIREFOX: &str = "Open in Firefox";
/// When there is no `firefox` to run.
pub const MISSING: &str = "Firefox isn't installed.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirefoxError {
    /// The page isn't a web page (a file, `about:`, the browser's own):
    /// nothing is handed over.
    NotWeb,
    /// No `firefox` on `PATH`.
    Missing,
    /// `firefox` is there but couldn't be started.
    Failed,
    /// Stub (red): not made yet.
    NoUnit,
}

impl fmt::Display for FirefoxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FirefoxError::NotWeb => "Only web pages can be opened in Firefox.",
            FirefoxError::Missing => MISSING,
            FirefoxError::Failed => "Firefox couldn't be started.",
            FirefoxError::NoUnit => "",
        })
    }
}

impl std::error::Error for FirefoxError {}

/// Whether the tab at `url` shows the known-sites bar, and why.
pub fn bar_for(url: &str) -> Option<Needs> {
    Origin::from_url(url).and_then(|o| handoff::known_site(&o))
}

/// Stub (red): what systemd would be asked to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub unit: String,
    pub program: String,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Stub (red).
pub fn launch_plan(
    _h: &Handoff,
    _base: &[(String, String)],
    _rand: u32,
) -> Result<Launch, FirefoxError> {
    Err(FirefoxError::NoUnit)
}

/// Starts the hand-off. `search_path` replaces `PATH` for finding the
/// program and for Firefox itself (tests only; the browser passes `None`).
/// Returns once Firefox has started; a thread reaps it when it exits.
pub fn run(h: &Handoff, search_path: Option<&OsStr>) -> Result<(), FirefoxError> {
    let mut cmd = Command::new(h.program);
    cmd.args(&h.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own process group: a signal meant for the browser's group
        // (Ctrl+C in a terminal) never reaches Firefox.
        .process_group(0);
    if let Some(p) = search_path {
        cmd.env("PATH", p);
    }
    match cmd.spawn() {
        Ok(mut child) => {
            // Firefox outlives this call (and may outlive the browser);
            // only its exit status is collected, so no zombie is left.
            let _ = std::thread::Builder::new()
                .name("firefox-reaper".into())
                .spawn(move || child.wait());
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Err(FirefoxError::Missing),
        Err(_) => Err(FirefoxError::Failed),
    }
}

/// The menu item and the known-sites bar: the front tab's address, to
/// Firefox's private window when the tab is in a private window. Never
/// falls back from a private window to a normal one.
pub fn open_in_firefox(url: &str, private: bool) -> Result<(), FirefoxError> {
    let h = handoff::handoff(url, private).ok_or(FirefoxError::NotWeb)?;
    run(&h, None)
}

/// What the refusal screen's button hands over: the address the person
/// asked for when it is a web page's, else Firefox alone.
pub fn refusal_handoff(url: Option<&str>, private: bool) -> Handoff {
    url.and_then(|u| handoff::handoff(u, private))
        .unwrap_or_else(|| handoff::firefox_alone(private))
}

/// The refusal screen's "Open Firefox" ("This computer can't run web pages
/// safely.").
pub fn open_firefox(url: Option<&str>, private: bool) -> Result<(), FirefoxError> {
    run(&refusal_handoff(url, private), None)
}

/// Test rig only: `pikko-browser --test-firefox menu|refusal [--private]
/// [ADDRESS]` takes the same path as the menu item (`menu`) or the refusal
/// screen's button (`refusal`), prints what the person would read when it
/// fails, and exits 0 when Firefox started. Until the window (Task 45b) and
/// the menu (45d) are on this branch, `t_browser_firefox.sh` drives the path
/// with it. `None` when the first word isn't `--test-firefox`.
#[cfg(feature = "test-hooks")]
pub fn hook_main(mut args: impl Iterator<Item = String>) -> Option<std::process::ExitCode> {
    use std::process::ExitCode;
    if args.next().as_deref() != Some("--test-firefox") {
        return None;
    }
    let from = args.next();
    let mut rest: Vec<String> = args.collect();
    let private = rest.first().is_some_and(|a| a == "--private");
    if private {
        rest.remove(0);
    }
    if rest.len() > 1 {
        eprintln!("usage: pikko-browser --test-firefox menu|refusal [--private] [ADDRESS]");
        return Some(ExitCode::from(2));
    }
    let address = rest.first().map(String::as_str);
    let result = match (from.as_deref(), address) {
        (Some("menu"), Some(a)) => open_in_firefox(a, private),
        (Some("refusal"), a) => open_firefox(a, private),
        _ => {
            eprintln!("usage: pikko-browser --test-firefox menu|refusal [--private] [ADDRESS]");
            return Some(ExitCode::from(2));
        }
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    })
}
