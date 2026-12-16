//! How the shell starts an app (the dock, the command bar, a file opened
//! from the desktop): as a transient systemd service of its own (Task 31).
//!
//! systemd starts the program from the entry's `Exec=` words, inside the
//! unit's own cgroup, so every process the app forks, even at once, is
//! never in the shell's unit. (A scope made after GIO had started the app
//! came too late for a child forked straight away.) No shell runs: the
//! words are split by GLib's shell-style parser and the field codes are
//! filled here ([`app_exec_argv`]). The environment is the shell's with
//! its own private parts taken out, on the apps' Wayland socket
//! ([`app_env`]).

use crate::dock::unit_app_part;

/// A file handed to an app: its path and its URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppFile {
    pub path: String,
    pub uri: String,
}

/// The app's unit: `app-pikko-<id>@<rand>.service`, systemd's
/// `app-<launcher>-<id>@<random>.service` form, `<id>` as
/// [`unit_app_part`] writes it and `<rand>` 8 hex digits. The compositor
/// (plutos_agent_v1) and the helper take the app's identity from this
/// name in its cgroup, so an app the dock starts is named by its desktop
/// id.
pub fn app_unit_name(desktop_id: &str, rand: u32) -> String {
    format!("app-pikko-{}@{rand:08x}.service", unit_app_part(desktop_id))
}

/// Field codes that are dropped (no file, or not used: `%i` icon, `%c`
/// name, `%k` location; `%d %D %n %N %v %m` are deprecated and ignored,
/// as the Desktop Entry spec says).
const DROPPED: [&str; 9] = ["%i", "%c", "%k", "%d", "%D", "%n", "%N", "%v", "%m"];

/// The program and its arguments from an entry's `Exec=` words (already
/// split): `%f`/`%u` become the first file's path/URI, `%F`/`%U` every
/// file's, each its own word (dropped with no files); `%%` is `%`. `None`
/// (the caller then lets GIO start it) for a field code inside a word, any
/// other `%`, files given to an entry with no file field code, or no
/// program.
pub fn app_exec_argv(words: &[String], files: &[AppFile]) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut took_files = false;
    for w in words {
        match w.as_str() {
            "%f" => {
                took_files = true;
                out.extend(files.first().map(|f| f.path.clone()));
            }
            "%F" => {
                took_files = true;
                out.extend(files.iter().map(|f| f.path.clone()));
            }
            "%u" => {
                took_files = true;
                out.extend(files.first().map(|f| f.uri.clone()));
            }
            "%U" => {
                took_files = true;
                out.extend(files.iter().map(|f| f.uri.clone()));
            }
            code if DROPPED.contains(&code) => {}
            _ => {
                if w.replace("%%", "").contains('%') {
                    return None;
                }
                out.push(w.replace("%%", "%"));
            }
        }
    }
    if !files.is_empty() && !took_files {
        return None;
    }
    // The program is the first word as written, never a file.
    let program_written = words
        .first()
        .is_some_and(|w| !w.starts_with('%') && !w.is_empty());
    (program_written && out.first().is_some_and(|p| !p.is_empty())).then_some(out)
}

/// Variables the shell never passes to an app: its Wayland connection (the
/// real, trusted socket), the compositor's and its own private ones, the
/// one-time activation tokens (each launch gets its own), and what systemd
/// gave the shell's own service.
const DROP: [&str; 14] = [
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "XDG_ACTIVATION_TOKEN",
    "DESKTOP_STARTUP_ID",
    "NOTIFY_SOCKET",
    "INVOCATION_ID",
    "JOURNAL_STREAM",
    "MANAGERPID",
    "SYSTEMD_EXEC_PID",
    "WATCHDOG_PID",
    "WATCHDOG_USEC",
    "MAINPID",
    "MEMORY_PRESSURE_WATCH",
    "MEMORY_PRESSURE_WRITE",
];
const DROP_PREFIXES: [&str; 3] = ["PIKKO_", "LABWC_", "LISTEN_"];

/// A name systemd takes in `Environment=` (letters, digits and `_`, not
/// starting with a digit).
fn plain_name(k: &str) -> bool {
    !k.is_empty()
        && !k.starts_with(|c: char| c.is_ascii_digit())
        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The environment an app gets: the shell's (`base`) without [`DROP`],
/// [`DROP_PREFIXES`] or names systemd would refuse, then `WAYLAND_DISPLAY`
/// set to the apps' socket and, when there is one, this launch's
/// activation token (as both `XDG_ACTIVATION_TOKEN` and
/// `DESKTOP_STARTUP_ID`, as GIO sets them).
pub fn app_env(
    base: &[(String, String)],
    apps_display: &str,
    activation_token: Option<&str>,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = base
        .iter()
        .filter(|(k, _)| {
            plain_name(k)
                && !DROP.contains(&k.as_str())
                && !DROP_PREFIXES.iter().any(|p| k.starts_with(p))
        })
        .cloned()
        .collect();
    env.push(("WAYLAND_DISPLAY".into(), apps_display.into()));
    if let Some(t) = activation_token {
        env.push(("XDG_ACTIVATION_TOKEN".into(), t.into()));
        env.push(("DESKTOP_STARTUP_ID".into(), t.into()));
    }
    env
}
