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
//! on the apps' Wayland socket from `pikko/apps.env` (as the shell's
//! terminal launcher finds it), never the browser's own socket, with the
//! browser's environment less what the shell never passes to an app and
//! less `PLUTOS_*`. When the apps' socket can't be found, or the unit can't
//! be made in time, Firefox is not opened at all (there is no fallback that
//! starts it from the browser).
//!
//! Success means systemd accepted the unit. A start that fails after that
//! (Firefox crashing at once, say) is not reported back.

use std::fmt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use pikko_browser_core::Origin;
use pikko_browser_core::handoff::{self, Handoff, Needs};
use pikko_shell_core::appstart::{app_env, app_unit_name};
use pikko_shell_core::shellctl::apps_display;

// The shell's launcher: `program_path` and `service_props` are used here;
// `start_service` is not (its connection has no timeout).
#[allow(dead_code)]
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
/// When the apps' screen socket can't be found.
pub const NO_SCREEN: &str =
    "Plutos can't find the screen connection for apps, so Firefox wasn't opened.";
/// The desktop entry Firefox's unit is named after.
pub const FIREFOX_DESKTOP_ID: &str = "firefox.desktop";
/// How long systemd has to answer before the hand-off gives up (and starts
/// nothing).
pub const UNIT_TIMEOUT: Duration = Duration::from_secs(10);
/// Variables Firefox never gets, besides what the shell drops for every app.
const DROP_PREFIXES: [&str; 1] = ["PLUTOS_"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirefoxError {
    /// The page isn't a web page (a file, `about:`, the browser's own):
    /// nothing is handed over.
    NotWeb,
    /// No runnable `firefox` on `PATH`.
    Missing,
    /// The apps' Wayland socket wasn't found: nothing was started.
    NoScreen,
    /// systemd didn't make Firefox's own unit (or didn't answer in time):
    /// nothing was started.
    NoUnit,
}

impl fmt::Display for FirefoxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FirefoxError::NotWeb => "Only web pages can be opened in Firefox.",
            FirefoxError::Missing => MISSING,
            FirefoxError::NoScreen => NO_SCREEN,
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
    /// An app's environment: the browser's less what the shell never passes
    /// to an app and less `PLUTOS_*`, on the apps' Wayland socket, with this
    /// launch's activation token.
    pub env: Vec<(String, String)>,
}

/// The apps' Wayland socket name from `<runtime_dir>/pikko/apps.env`
/// (`WAYLAND_DISPLAY=wayland-<N>`, written by pikko-session-start), read as
/// the shell's terminal launcher reads it. Anything else is `None`.
pub fn apps_display_in(runtime_dir: &Path) -> Option<String> {
    std::fs::read_to_string(runtime_dir.join("pikko/apps.env"))
        .ok()
        .and_then(|t| apps_display(&t))
}

fn apps_display_now() -> Option<String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?;
    apps_display_in(Path::new(&runtime))
}

fn runnable(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The unit for `h`, from the browser's environment `base`, the apps'
/// socket and this launch's activation token. `Missing` when `PATH` in
/// `base` has no runnable `firefox`; `NoScreen` when there is no apps'
/// socket.
pub fn launch_plan(
    h: &Handoff,
    base: &[(String, String)],
    apps_socket: Option<&str>,
    activation_token: Option<&str>,
    rand: u32,
) -> Result<Launch, FirefoxError> {
    // Red: the browser's own socket, no token, PLUTOS_ kept, no exec check.
    let _ = (apps_socket, activation_token, DROP_PREFIXES, runnable as fn(&str) -> bool);
    let program = app_unit::program_path(h.program, base).ok_or(FirefoxError::Missing)?;
    let own = base
        .iter()
        .find(|(k, _)| k == "WAYLAND_DISPLAY")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let env = app_env(base, &own, None);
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

/// `StartTransientUnit(unit, "fail", …)` on the session bus, with the
/// shell's properties for an app's service, answered within
/// [`UNIT_TIMEOUT`].
fn start_unit(l: &Launch) -> Result<(), FirefoxError> {
    zbus::block_on(async {
        // Red: no timeout.
        let conn = zbus::Connection::session().await?;
        let props = app_unit::service_props(FIREFOX_DESKTOP_ID, &l.program, &l.argv, &l.env, None);
        let aux: Vec<(&str, Vec<(&str, zbus::Variant)>)> = Vec::new();
        conn.call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StartTransientUnit",
            &(l.unit.as_str(), "fail", props, aux),
        )
        .await?;
        Ok::<(), zbus::Error>(())
    })
    .map_err(|_| FirefoxError::NoUnit)
}

/// Starts the hand-off as Firefox's own systemd unit, on the session bus's
/// user manager. Blocks for at most about [`UNIT_TIMEOUT`]: the browser
/// calls it through [`in_background`], never on the GTK thread. Returns
/// once systemd has accepted the unit; any error means nothing was started.
pub fn run(h: &Handoff, activation_token: Option<&str>) -> Result<(), FirefoxError> {
    let base: Vec<(String, String)> = std::env::vars().collect();
    let l = launch_plan(
        h,
        &base,
        apps_display_now().as_deref(),
        activation_token,
        unit_rand(),
    )?;
    start_unit(&l)
}

/// The menu item and the known-sites bar: the front tab's address, to
/// Firefox's private window when the tab is in a private window. Never
/// falls back from a private window to a normal one.
pub fn open_in_firefox(
    url: &str,
    private: bool,
    activation_token: Option<&str>,
) -> Result<(), FirefoxError> {
    let h = handoff::handoff(url, private).ok_or(FirefoxError::NotWeb)?;
    run(&h, activation_token)
}

/// What the refusal screen's button hands over: the address the person
/// asked for when it is a web page's, else Firefox alone.
pub fn refusal_handoff(url: Option<&str>, private: bool) -> Handoff {
    url.and_then(|u| handoff::handoff(u, private))
        .unwrap_or_else(|| handoff::firefox_alone(private))
}

/// The refusal screen's "Open Firefox" ("This computer can't run web pages
/// safely.").
pub fn open_firefox(
    url: Option<&str>,
    private: bool,
    activation_token: Option<&str>,
) -> Result<(), FirefoxError> {
    run(&refusal_handoff(url, private), activation_token)
}

/// Runs `open` (a call to [`open_in_firefox`] or [`open_firefox`]) on a
/// thread of its own and gives its result to `reply` there; the GTK side
/// passes it back to the main loop. `Err` when no thread could be made
/// (nothing was started; the chrome then shows [`NO_UNIT`]).
pub fn in_background<F, R>(open: F, reply: R) -> std::io::Result<()>
where
    F: FnOnce() -> Result<(), FirefoxError> + Send + 'static,
    R: FnOnce(Result<(), FirefoxError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("open-in-firefox".into())
        .spawn(move || reply(open()))
        .map(|_| ())
}

/// This launch's activation token, so the compositor brings Firefox's
/// window to the front: GDK's, from the browser's own focused window. Call
/// on the GTK thread, before [`in_background`]; `None` without a display.
pub fn activation_token() -> Option<String> {
    use gtk4::gio::prelude::*;
    use gtk4::prelude::*;
    let display = gtk4::gdk::Display::default()?;
    display
        .app_launch_context()
        .startup_notify_id(None::<&gtk4::gio::AppInfo>, &[])
        .map(|t| t.to_string())
}

/// Test rig only: `pikko-browser --test-firefox menu|refusal [--private]
/// [--token TOKEN] [ADDRESS]` takes the same path as the menu item (`menu`)
/// or the refusal screen's button (`refusal`), through [`in_background`],
/// prints what the person would read when it fails, and exits 0 when
/// Firefox's unit was accepted. Until the window (Task 45b) and the menu
/// (45d) are on this branch, `t_browser_firefox.sh` drives the path with
/// it. `None` when the first word isn't `--test-firefox`.
#[cfg(feature = "test-hooks")]
pub fn hook_main(mut args: impl Iterator<Item = String>) -> Option<std::process::ExitCode> {
    use std::process::ExitCode;
    const USAGE: &str =
        "usage: pikko-browser --test-firefox menu|refusal [--private] [--token TOKEN] [ADDRESS]";
    if args.next().as_deref() != Some("--test-firefox") {
        return None;
    }
    let from = args.next();
    let mut rest: Vec<String> = args.collect();
    let private = rest.first().is_some_and(|a| a == "--private");
    if private {
        rest.remove(0);
    }
    let mut token = None;
    if rest.first().is_some_and(|a| a == "--token") && rest.len() >= 2 {
        token = Some(rest.remove(1));
        rest.remove(0);
    }
    if rest.len() > 1 {
        eprintln!("{USAGE}");
        return Some(ExitCode::from(2));
    }
    let address = rest.pop();
    let open: Box<dyn FnOnce() -> Result<(), FirefoxError> + Send> =
        match (from.as_deref(), address) {
            (Some("menu"), Some(a)) => {
                Box::new(move || open_in_firefox(&a, private, token.as_deref()))
            }
            (Some("refusal"), a) => {
                Box::new(move || open_firefox(a.as_deref(), private, token.as_deref()))
            }
            _ => {
                eprintln!("{USAGE}");
                return Some(ExitCode::from(2));
            }
        };
    let (tx, rx) = std::sync::mpsc::channel();
    let result = match in_background(open, move |r| {
        let _ = tx.send(r);
    }) {
        Ok(()) => rx.recv().unwrap_or(Err(FirefoxError::NoUnit)),
        Err(_) => Err(FirefoxError::NoUnit),
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    })
}
