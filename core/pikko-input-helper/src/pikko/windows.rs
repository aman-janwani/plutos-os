//! The compositor's window list as `pikko-labwc` reports it.

use pikko_agent::computer::Rect;

use super::atspi::AtspiApp;
use crate::walk::ListedWindow;

pub const STATE_FOCUSED: u32 = 1;
pub const STATE_MINIMISED: u32 = 2;
pub const STATE_MAXIMISED: u32 = 4;
pub const STATE_FULLSCREEN: u32 = 8;

/// One compositor window, fields as `pikko-labwc` sends them. `rect` is the
/// client area in layout points (R20).
#[derive(Debug, Clone, PartialEq)]
pub struct CompWindow {
    pub id: u32,
    pub pid: i32,
    pub app_id: String,
    pub title: String,
    pub rect: Rect,
    pub output: String,
    pub stacking: u32,
    pub state: u32,
}

impl CompWindow {
    pub fn focused(&self) -> bool {
        self.state & STATE_FOCUSED != 0
    }
    pub fn minimised(&self) -> bool {
        self.state & STATE_MINIMISED != 0
    }
    pub fn maximised(&self) -> bool {
        self.state & STATE_MAXIMISED != 0
    }
    pub fn fullscreen(&self) -> bool {
        self.state & STATE_FULLSCREEN != 0
    }
}

/// The app id a systemd scope or Snap scope names, from the text of
/// `/proc/<pid>/cgroup` (or one cgroup path).
///
/// - `app-flatpak-<id>-<n>.scope`, `app-<launcher>-<id>-<n>.scope` and
///   `app-<id>-<n>.scope` (`<n>` all digits) give `<id>` (systemd writes a
///   dash inside a name as `\x2d`; it is turned back).
/// - `app-<launcher>-<id>@<random>.service` and `app-<id>@<random>.service`
///   (`<random>` one or more ASCII letters or digits) give `<id>`: the
///   dock's apps run in `app-pikko-<id>@<8 hex>.service`.
/// - `snap.<name>.<app>-<uuid>.scope` gives `<name>`. A machine gets snapd
///   only when its first Snap app is installed (App Store decision 24).
///
/// Anything else, such as `session-3.scope`, `app-gnome-firefox.service`
/// (no `@` part) or `app-flatpak-x.service`, is `None`.
///
/// pikko-labwc names a window's app for its rights with this same rule in C
/// (os/pikko-labwc/patches/0012-plutos-agent.patch, `scope_app_id` in
/// plutos-agent.c). Both are checked against
/// tests/fixtures/scope-ids.json: change the rule in both, then the file.
pub fn scope_app_id(cgroup_text: &str) -> Option<String> {
    cgroup_text
        .lines()
        .flat_map(|line| line.rsplit('/'))
        .find_map(|segment| {
            segment
                .strip_suffix(".scope")
                .and_then(parse_scope_name)
                .or_else(|| {
                    segment
                        .strip_suffix(".service")
                        .and_then(parse_service_name)
                })
        })
}

/// `app[-<launcher>]-<id>@<random>` (a service's name without `.service`).
fn parse_service_name(name: &str) -> Option<String> {
    let (unit, random) = name.split_once('@')?;
    if random.is_empty() || !random.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let parts: Vec<&str> = unit.strip_prefix("app-")?.split('-').collect();
    let id = match parts.as_slice() {
        [_, id] | [id] => id,
        _ => return None,
    };
    let id = unescape_unit(id);
    (!id.is_empty()).then_some(id)
}

fn parse_scope_name(name: &str) -> Option<String> {
    if let Some(rest) = name.strip_prefix("snap.") {
        // Snap names have no dots, so the first dot ends the name; what follows
        // is `<app>-<uuid>`.
        let (snap, tail) = rest.split_once('.')?;
        let (app, uuid) = tail.split_once('-')?;
        return (!snap.is_empty() && !app.is_empty() && !uuid.is_empty()).then(|| snap.to_string());
    }
    let rest = name.strip_prefix("app-")?;
    let parts: Vec<&str> = rest.split('-').collect();
    let numeric = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let id = match parts.as_slice() {
        [_launcher, id, n] if numeric(n) => id,
        [id, n] if numeric(n) => id,
        _ => return None,
    };
    let id = unescape_unit(id);
    (!id.is_empty()).then_some(id)
}

/// Systemd's `\xNN` escapes in unit names.
fn unescape_unit(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("\\x") {
        out.push_str(&rest[..i]);
        let hex = rest
            .get(i + 2..i + 4)
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) if b.is_ascii() => {
                out.push(char::from(b));
                rest = &rest[i + 4..];
            }
            _ => {
                out.push_str("\\x");
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What `scope_app_id` says about a live process, from `/proc` (None if the
/// process is gone or is in no app scope).
pub fn proc_scope_app_id(pid: i32) -> Option<String> {
    // Test builds in the rig (no systemd): the unit a test app wrote for
    // itself, or the one `pap_lib.sh` gives an app, by pid.
    #[cfg(feature = "test-hooks")]
    for var in ["PIKKO_TEST_CGROUP_DIR", "PIKKO_LABWC_TEST_CGROUP_DIR"] {
        if let Some(dir) = std::env::var_os(var)
            && let Ok(text) =
                std::fs::read_to_string(std::path::Path::new(&dir).join(pid.to_string()))
        {
            return scope_app_id(&text);
        }
    }
    scope_app_id(&std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?)
}

/// One compositor window paired with the AT-SPI app that draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// `CompWindow::id`.
    pub window: u32,
    /// Index into the `apps` slice given to `match_windows`.
    pub app: usize,
}

/// Pairs windows with apps: by process id first, then, for sandboxed apps
/// whose window belongs to a proxy process, by the app id of the app's own
/// scope against the window's `app_id` (a Snap's may be `<name>_<name>`, so
/// the part before the first `_` counts too).
///
/// AT-SPI gives no window number, so each step must find exactly one app
/// (R15): two apps for one pid, or two with one scope id, match nothing. The
/// second list is every window left unmatched, which the caller hides whole.
pub fn match_windows(
    windows: &[CompWindow],
    apps: &[AtspiApp],
    app_scope: &dyn Fn(i32) -> Option<String>,
) -> (Vec<Match>, Vec<u32>) {
    let mut matched = Vec::new();
    let mut unmatched = Vec::new();
    for w in windows {
        let by_pid: Vec<usize> = (0..apps.len())
            .filter(|&i| w.pid != 0 && apps[i].pid == Some(w.pid))
            .collect();
        let candidates = if by_pid.is_empty() {
            let short = w.app_id.split('_').next().unwrap_or("");
            (0..apps.len())
                .filter(|&i| {
                    apps[i]
                        .pid
                        .and_then(app_scope)
                        .is_some_and(|id| !id.is_empty() && (id == w.app_id || id == short))
                })
                .collect()
        } else {
            by_pid
        };
        match candidates.as_slice() {
            [one] => matched.push(Match {
                window: w.id,
                app: *one,
            }),
            _ => unmatched.push(w.id),
        }
    }
    (matched, unmatched)
}

/// The same windows in the same places (Task 24): a capture taken between
/// two reads that agree shows no window the session didn't decide about.
/// Order doesn't count; id, place, size, stacking and state do.
pub fn same_windows(a: &[CompWindow], b: &[CompWindow]) -> bool {
    let key = |l: &[CompWindow]| {
        let mut v: Vec<_> = l
            .iter()
            .map(|w| {
                (
                    w.id,
                    w.rect.x.to_bits(),
                    w.rect.y.to_bits(),
                    w.rect.width.to_bits(),
                    w.rect.height.to_bits(),
                    w.stacking,
                    w.state,
                )
            })
            .collect();
        v.sort_unstable();
        v
    };
    key(a) == key(b)
}

/// The window as `hide_unread_windows` wants it. `exe` is the owning
/// process's executable ("" if unknown).
pub fn to_listed(w: &CompWindow, exe: &str) -> ListedWindow {
    ListedWindow {
        pid: w.pid,
        number: w.id,
        layer: i64::from(w.stacking),
        bounds: w.rect,
        bundle: w.app_id.clone(),
        exe: exe.to_string(),
        alpha: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikko_agent::computer::Rect;

    fn w(state: u32) -> CompWindow {
        CompWindow {
            id: 1,
            pid: 2,
            app_id: "a".into(),
            title: "t".into(),
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            output: "o".into(),
            stacking: 0,
            state,
        }
    }

    #[test]
    fn same_windows_sees_any_change() {
        let a = w(1);
        let one = std::slice::from_ref(&a);
        assert!(same_windows(one, one));
        let mut moved = a.clone();
        moved.rect.x = 5.0;
        assert!(!same_windows(one, &[moved]));
        let mut raised = a.clone();
        raised.stacking = 1;
        assert!(!same_windows(one, &[raised]));
        let mut other = a.clone();
        other.id = 9;
        let two = [a.clone(), other.clone()];
        assert!(!same_windows(one, &two));
        assert!(same_windows(&two, &[other, a]));
    }

    #[test]
    fn comp_window_state_bits_decode() {
        let none = w(0);
        assert!(!none.focused() && !none.minimised() && !none.maximised() && !none.fullscreen());
        assert!(w(1).focused() && !w(1).minimised());
        assert!(w(2).minimised() && !w(2).focused());
        assert!(w(4).maximised());
        assert!(w(8).fullscreen());
        let all = w(15);
        assert!(all.focused() && all.minimised() && all.maximised() && all.fullscreen());
    }

    #[test]
    fn scope_app_id_parses_flatpak_snap_and_app_scopes_and_rejects_others() {
        let at = |leaf: &str| {
            format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{leaf}")
        };
        assert_eq!(
            scope_app_id(&at("app-flatpak-org.gnome.TextEditor-4242.scope")).as_deref(),
            Some("org.gnome.TextEditor")
        );
        assert_eq!(
            scope_app_id(&at("app-gnome-org.gnome.Nautilus-1177.scope")).as_deref(),
            Some("org.gnome.Nautilus")
        );
        assert_eq!(
            scope_app_id(&at("app-org.gnome.Terminal-9.scope")).as_deref(),
            Some("org.gnome.Terminal")
        );
        assert_eq!(
            scope_app_id(&at(
                r"app-flatpak-org.onlyoffice.desktopeditors\x2dbeta-31.scope"
            ))
            .as_deref(),
            Some("org.onlyoffice.desktopeditors-beta")
        );
        let uuid = "0f6c1c1e-5d2b-4c53-9a53-2b4f3c8d7e11";
        assert_eq!(
            scope_app_id(&at(&format!("snap.firefox.firefox-{uuid}.scope"))).as_deref(),
            Some("firefox")
        );
        assert_eq!(
            scope_app_id(&at(&format!("snap.my-snap.daemon-{uuid}.scope"))).as_deref(),
            Some("my-snap")
        );
        // The first line with an app scope wins.
        let two =
            "1:name=systemd:/a/app-flatpak-one.app-1.scope\n0::/a/app-flatpak-two.app-2.scope";
        assert_eq!(scope_app_id(two).as_deref(), Some("one.app"));
        for other in [
            "",
            "0::/",
            "0::/user.slice/session-3.scope",
            "0::/user.slice/app-flatpak-org.gnome.TextEditor-4242.service",
            "0::/user.slice/app-flatpak-a-b-c-5.scope",
            "0::/user.slice/app-gnome-terminal.scope",
            "0::/user.slice/snap.firefox.scope",
            "0::/user.slice/snap..firefox-1.scope",
            "0::/user.slice/snap.firefox.-1.scope",
        ] {
            assert_eq!(scope_app_id(other), None, "{other}");
        }
    }
}
