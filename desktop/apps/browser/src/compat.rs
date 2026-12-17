//! Open in Firefox (Task 45j): the one path the menu item "Open in
//! Firefox", the known-sites bar's button and the refusal screen's "Open
//! Firefox" button all take.
//!
//! What goes is `pikko_browser_core::handoff`'s: the page's address and
//! nothing else, to a Firefox private window from a private window.
//!
//! Firefox is never the browser's child. It starts as a systemd unit of its
//! own (`app-pikko-firefox-<rand>.service`), the way the shell starts apps,
//! so it never shares Plutos Browser's cgroup: the compositor names its
//! windows as Firefox's, never as the browser's, and they never get the
//! browser's rights. The unit runs the hand-off's words directly (no shell),
//! with the browser's environment less what the shell never passes to an
//! app. When the unit can't be made, Firefox is not opened at all (there is
//! no fallback that starts it from the browser).

use std::fmt;

use pikko_browser_core::Origin;
use pikko_browser_core::handoff::{self, Handoff, Needs};
use pikko_shell_core::appstart::{app_env, app_unit_name};

#[path = "../../../shell/src/app_unit.rs"]
mod app_unit;

/// The known-sites bar.
pub const BAR: &str = "This site needs features Plutos Browser doesn't have yet. Open in Firefox?";
/// The bar's button and the menu item.
pub const OPEN_IN_FIREFOX: &str = "Open in Firefox";
/// When there is no `firefox` to run.
pub const MISSING: &str = "Firefox isn't installed.";
/// When Firefox's own unit couldn't be made.
pub const NO_UNIT: &str =
    "Firefox couldn't be started apart from Plutos Browser, so it wasn't opened.";
/// The desktop entry Firefox's unit is named after.
pub const FIREFOX_DESKTOP_ID: &str = "firefox.desktop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirefoxError {
    /// The page isn't a web page (a file, `about:`, the browser's own):
    /// nothing is handed over.
    NotWeb,
    /// No `firefox` on `PATH`.
    Missing,
    /// systemd didn't make Firefox's own unit: nothing was started.
    NoUnit,
}

impl fmt::Display for FirefoxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FirefoxError::NotWeb => "Only web pages can be opened in Firefox.",
            FirefoxError::Missing => MISSING,
            FirefoxError::NoUnit => NO_UNIT,
        })
    }
}

impl std::error::Error for FirefoxError {}

/// Whether the tab at `url` shows the known-sites bar, and why.
pub fn bar_for(url: &str) -> Option<Needs> {
    Origin::from_url(url).and_then(|o| handoff::known_site(&o))
}

/// What systemd is asked to start for a hand-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// `app-pikko-firefox-<rand>.service`.
    pub unit: String,
    /// `firefox`'s absolute path, from `PATH` in `env`.
    pub program: String,
    /// The words, the program's name first: `firefox [--private-window] [address]`.
    pub argv: Vec<String>,
    /// The browser's environment less what the shell never passes to an app
    /// (`PIKKO_*` among them), on the same Wayland socket.
    pub env: Vec<(String, String)>,
}

/// The unit for `h`, from the browser's environment `base`. `Missing` when
/// `PATH` in `base` has no `firefox`.
pub fn launch_plan(
    h: &Handoff,
    base: &[(String, String)],
    rand: u32,
) -> Result<Launch, FirefoxError> {
    let display = base
        .iter()
        .find(|(k, _)| k == "WAYLAND_DISPLAY")
        .map(|(_, v)| v.clone());
    let mut env = app_env(base, display.as_deref().unwrap_or(""), None);
    if display.is_none() {
        env.retain(|(k, _)| k != "WAYLAND_DISPLAY");
    }
    let program = app_unit::program_path(h.program, &env).ok_or(FirefoxError::Missing)?;
    let mut argv = vec![h.program.to_owned()];
    argv.extend(h.args.iter().cloned());
    Ok(Launch {
        unit: app_unit_name(FIREFOX_DESKTOP_ID, rand),
        program,
        argv,
        env,
    })
}

/// Four random bytes for the unit's name (a time-based value if the kernel
/// can't give any).
fn unit_rand() -> u32 {
    use std::io::Read;
    let mut b = [0u8; 4];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok()
    {
        return u32::from_ne_bytes(b);
    }
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    t ^ std::process::id()
}

/// Starts the hand-off as Firefox's own systemd unit, on the session bus's
/// user manager. Returns once systemd has taken the unit; any error from it
/// means nothing was started.
pub fn run(h: &Handoff) -> Result<(), FirefoxError> {
    let base: Vec<(String, String)> = std::env::vars().collect();
    let l = launch_plan(h, &base, unit_rand())?;
    zbus::block_on(app_unit::start_service(
        &l.unit,
        FIREFOX_DESKTOP_ID,
        &l.program,
        &l.argv,
        &l.env,
        None,
    ))
    .map_err(|_| FirefoxError::NoUnit)
}

/// The menu item and the known-sites bar: the front tab's address, to
/// Firefox's private window when the tab is in a private window. Never
/// falls back from a private window to a normal one.
pub fn open_in_firefox(url: &str, private: bool) -> Result<(), FirefoxError> {
    let h = handoff::handoff(url, private).ok_or(FirefoxError::NotWeb)?;
    run(&h)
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
    run(&refusal_handoff(url, private))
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
