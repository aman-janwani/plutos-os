//! **Force quit an app…** (the Pikko menu), the rules, with no GTK and no
//! bus: which of the user manager's units are apps the person may force
//! quit, how they are listed, and which units a chosen app owns.
//!
//! - Every app the shell starts runs in a unit of its own,
//!   `app-pikko-<id>@<rand>.service` ([`crate::appstart::app_unit_name`]) or
//!   `app-pikko-<id>-<rand>.scope` ([`crate::dock::app_scope_name`]), `<id>`
//!   being the desktop id without `.desktop`, systemd-escaped, `<rand>` 8 hex
//!   digits (a scope's are decimal, which are hex too). A service named
//!   `app-pikko-<id>-<rand>.service`, as a shell before the `@` form named
//!   it, may still be running and counts too. Only a unit with exactly one
//!   of these shapes is ever listed or stopped: the shell's own unit, the
//!   session's, agentd's, the greeter's and the lock screen's have none.
//! - On top of the shape, a short list of ids is **never** quit
//!   ([`NEVER`]), whatever unit carries it, and an app must be one the
//!   shell would launch (it has a name) to be listed.
//! - The page names an app by its desktop id (an opaque handle from the
//!   list); the host looks the units up again when it is asked, and stops
//!   exactly the units of that id found then ([`units_of`]), never a
//!   process id, never a name the page made up.

use crate::menubar::plain_text;

/// An app's name in the list is cut to this many characters.
pub const MAX_NAME: usize = 48;

/// Desktop ids (lower case, without `.desktop`) that are never force
/// quit, even if some unit carried them: the shell, the session, agentd,
/// the greeter and the lock screen, and the compositor.
pub const NEVER: [&str; 14] = [
    "pikko-shell",
    "org.pikkoos.shell",
    "pikko-session",
    "org.pikkoos.session",
    "pikko-agentd",
    "org.pikkoos.agentd",
    "pikko-greeter",
    "org.pikkoos.greeter",
    "pikko-lock",
    "org.pikkoos.lock",
    "pikko-login",
    "labwc",
    "greetd",
    "systemd",
];

/// The words when the app isn't one that can be force quit (gone already,
/// or never an app of the shell's).
pub const NOT_RUNNING: &str = "That app isn't running any more.";

/// One running app, as the dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    /// The desktop id with `.desktop`: the handle for [`units_of`].
    pub id: String,
    /// The app's name, plain text.
    pub name: String,
}

/// Undoes systemd's `\xNN` escapes; `None` for any other backslash or a
/// result that isn't UTF-8.
fn unescape(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            if b.get(i + 1) != Some(&b'x') {
                return None;
            }
            let hex = s.get(i + 2..i + 4)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The desktop id (with `.desktop`) of the app that runs in `unit`, or
/// `None` unless `unit` is exactly `app-pikko-<id>@<8 hex>.service`,
/// `app-pikko-<id>-<8 hex>.service` or `app-pikko-<id>-<8 hex>.scope` with a
/// plain id.
pub fn unit_app_id(unit: &str) -> Option<String> {
    let rest = unit.strip_prefix("app-pikko-")?;
    let (escaped, rand) = match rest.strip_suffix(".service") {
        Some(service) => service
            .rsplit_once('@')
            .or_else(|| service.rsplit_once('-'))?,
        None => rest.strip_suffix(".scope")?.rsplit_once('-')?,
    };
    if rand.len() != 8 || !rand.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    // The escaped id has no raw '-' or '@' (they are written \x2d and
    // \x40), so what is left before the random part is the whole id.
    if escaped.is_empty() || escaped.contains(['-', '@']) {
        return None;
    }
    let id = unescape(escaped)?;
    let plain = !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'+'));
    if !plain || never(&id) {
        return None;
    }
    Some(format!("{id}.desktop"))
}

/// Whether `id` (with or without `.desktop`) is on the never list.
pub fn never(id: &str) -> bool {
    let id = id
        .strip_suffix(".desktop")
        .unwrap_or(id)
        .to_ascii_lowercase();
    NEVER.contains(&id.as_str())
}

/// The apps running in `units` (unit names from the user manager), one row
/// per app however many units it has, by name. `name_of` gives the name of
/// an installed app the shell would launch by its desktop id with
/// `.desktop` (`None`: not listed). Units that aren't apps' are skipped.
pub fn running(units: &[String], name_of: impl Fn(&str) -> Option<String>) -> Vec<RunningApp> {
    let mut apps: Vec<RunningApp> = Vec::new();
    for unit in units {
        let Some(id) = unit_app_id(unit) else {
            continue;
        };
        if apps.iter().any(|a| a.id == id) {
            continue;
        }
        let Some(name) = name_of(&id) else { continue };
        let name = plain_text(&name, MAX_NAME);
        if name.is_empty() {
            continue;
        }
        apps.push(RunningApp { id, name });
    }
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    apps
}

/// The units of the app `id` among `units`: exactly those whose own id is
/// `id`. Refused ([`NOT_RUNNING`]) when `id` is on the never list, isn't a
/// plain desktop id, or has no unit running.
pub fn units_of(units: &[String], id: &str) -> Result<Vec<String>, &'static str> {
    if !id.ends_with(".desktop") || never(id) {
        return Err(NOT_RUNNING);
    }
    let found: Vec<String> = units
        .iter()
        .filter(|u| unit_app_id(u).as_deref() == Some(id))
        .cloned()
        .collect();
    if found.is_empty() {
        Err(NOT_RUNNING)
    } else {
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> String {
        s.to_owned()
    }

    #[test]
    fn an_app_unit_gives_its_desktop_id() {
        assert_eq!(
            unit_app_id("app-pikko-org.pikkoos.Notes@0a1b2c3d.service").as_deref(),
            Some("org.pikkoos.Notes.desktop")
        );
        // A service an older shell started, before the @ form.
        assert_eq!(
            unit_app_id("app-pikko-org.pikkoos.Notes-0a1b2c3d.service").as_deref(),
            Some("org.pikkoos.Notes.desktop")
        );
        assert_eq!(
            unit_app_id("app-pikko-org.pikkoos.Notes-01234567.scope").as_deref(),
            Some("org.pikkoos.Notes.desktop")
        );
        // What the shell names its units, read back.
        for rand in [0, 0x0a1b_2c3d, u32::MAX] {
            for id in [
                "org.pikkoos.Notes.desktop",
                "my-app_1.desktop",
                "foot.desktop",
            ] {
                let service = crate::appstart::app_unit_name(id, rand);
                let scope = crate::dock::app_scope_name(id, rand);
                assert_eq!(unit_app_id(&service).as_deref(), Some(id), "{service}");
                assert_eq!(unit_app_id(&scope).as_deref(), Some(id), "{scope}");
            }
        }

        assert_eq!(
            unit_app_id("app-pikko-org.pikkoos.Notes-0a1b2c3d.scope").as_deref(),
            Some("org.pikkoos.Notes.desktop")
        );
        // A dash in the id is written \x2d.
        assert_eq!(
            unit_app_id(r"app-pikko-org.gnome.gedit\x2dx-0a1b2c3d.service").as_deref(),
            Some("org.gnome.gedit-x.desktop")
        );
    }

    #[test]
    fn only_units_of_that_exact_shape_are_apps() {
        for bad in [
            "pikko-shell.service",
            "pikko-agentd.service",
            "pikko-greeter-switch.service",
            "pikko-lock.service",
            "session-3.scope",
            "app.slice",
            "app-pikko-.service",
            "app-pikko--0a1b2c3d.service",
            "app-pikko-notes.service",
            "app-pikko-notes-0a1b2c3d.mount",
            "app-pikko-notes@0a1b2c3d.scope",
            "app-pikko-notes@0a1b2c3d.mount",
            "app-pikko-notes@.service",
            "app-pikko-@0a1b2c3d.service",
            "app-pikko-notes@0A1B2C3D.service",
            "app-pikko-notes@0a1b2c3.service",
            "app-pikko-notes@0a1b2c3d4.service",
            "app-pikko-no@tes@0a1b2c3d.service",
            "app-pikko-no-tes@0a1b2c3d.service",
            "app-pikko-notes@0a1b-2c3d.service",
            "app-pikko-notes-0A1B2C3D.service",
            "app-pikko-notes-0a1b2c3.service",
            "app-pikko-notes-0a1b2c3d4.service",
            "app-pikko-no-tes-0a1b2c3d.service",
            "app-pikko-no/tes-0a1b2c3d.service",
            r"app-pikko-no\x2ftes-0a1b2c3d.service",
            r"app-pikko-no\x20tes-0a1b2c3d.service",
            r"app-pikko-no\ntes-0a1b2c3d.service",
            r"app-pikko-notes\x-0a1b2c3d.service",
            "xapp-pikko-notes-0a1b2c3d.service",
            "../app-pikko-notes-0a1b2c3d.service",
            "",
        ] {
            assert_eq!(unit_app_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_shell_the_session_agentd_and_the_greeter_are_never_quit() {
        for id in [
            "pikko-shell",
            "org.pikkoos.Shell",
            "pikko-session",
            "pikko-agentd",
            "org.pikkoos.Agentd",
            "pikko-greeter",
            "pikko-lock",
            "labwc",
            "greetd",
            "systemd",
            "PIKKO-SHELL",
        ] {
            let unit = format!("app-pikko-{id}-0a1b2c3d.service");
            assert_eq!(unit_app_id(&unit), None, "{id}");
            let service = format!("app-pikko-{id}@0a1b2c3d.service");
            assert_eq!(unit_app_id(&service), None, "{id}");
            assert!(never(id), "{id}");
            assert!(never(&format!("{id}.desktop")), "{id}");
            let units = vec![unit];
            assert_eq!(units_of(&units, &format!("{id}.desktop")), Err(NOT_RUNNING));
            assert!(running(&units, |_| Some("Shell".into())).is_empty());
        }
        // An ordinary app that merely has such a word in its name is fine.
        assert!(!never("org.pikkoos.Clock.desktop"));
        assert!(!never("firefox.desktop"));
    }

    #[test]
    fn the_list_has_one_row_per_app_by_name_and_only_apps_with_a_name() {
        let units = vec![
            u("pikko-shell.service"),
            u("app-pikko-org.pikkoos.Notes@00000001.service"),
            u("app-pikko-firefox-00000002.scope"),
            u("app-pikko-org.pikkoos.Notes-00000003.service"),
            u("app-pikko-unknown-00000004.service"),
            u("app-pikko-org.pikkoos.Files-00000005.service"),
        ];
        let names = |id: &str| match id {
            "org.pikkoos.Notes.desktop" => Some("Notes".to_owned()),
            "firefox.desktop" => Some("Firefox".to_owned()),
            "org.pikkoos.Files.desktop" => Some("files\u{202e}\n".to_owned()),
            _ => None,
        };
        assert_eq!(
            running(&units, names),
            vec![
                RunningApp {
                    id: "org.pikkoos.Files.desktop".into(),
                    name: "files".into()
                },
                RunningApp {
                    id: "firefox.desktop".into(),
                    name: "Firefox".into()
                },
                RunningApp {
                    id: "org.pikkoos.Notes.desktop".into(),
                    name: "Notes".into()
                },
            ]
        );
        assert!(running(&[], names).is_empty());
    }

    #[test]
    fn a_long_name_is_cut() {
        let units = vec![u("app-pikko-big-00000001.service")];
        let long = "x".repeat(200);
        let apps = running(&units, |_| Some(long.clone()));
        assert!(apps[0].name.chars().count() <= MAX_NAME);
    }

    #[test]
    fn force_quit_takes_exactly_the_units_of_the_app_chosen() {
        let units = vec![
            u("app-pikko-org.pikkoos.Notes-00000001.service"),
            u("app-pikko-org.pikkoos.Notes-00000003.scope"),
            u("app-pikko-firefox-00000002.service"),
            u("pikko-shell.service"),
            u("app-pikko-org.pikkoos.NotesPlus-00000009.service"),
        ];
        assert_eq!(
            units_of(&units, "org.pikkoos.Notes.desktop"),
            Ok(vec![
                u("app-pikko-org.pikkoos.Notes-00000001.service"),
                u("app-pikko-org.pikkoos.Notes-00000003.scope"),
            ])
        );
        assert_eq!(
            units_of(&units, "firefox.desktop"),
            Ok(vec![u("app-pikko-firefox-00000002.service")])
        );
    }

    #[test]
    fn force_quit_refuses_what_is_not_a_running_app() {
        let units = vec![
            u("app-pikko-firefox-00000002.service"),
            u("pikko-shell.service"),
        ];
        for id in [
            "",
            "firefox",
            "chrome.desktop",
            "pikko-shell.service",
            "pikko-shell.desktop",
            "../firefox.desktop",
            "firefox.desktop\n",
            " firefox.desktop",
            "app-pikko-firefox-00000002.service",
        ] {
            assert_eq!(units_of(&units, id), Err(NOT_RUNNING), "{id:?}");
        }
        assert_eq!(units_of(&[], "firefox.desktop"), Err(NOT_RUNNING));
    }
}
