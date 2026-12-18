//! The never-show list as the shell's PAP trees need it (Task 15): a
//! never-show app's dock item and its name in the menu bar are left out of
//! what the assistant reads, so the shell never says by name that one is
//! installed or running (the helper already hides its windows whole).
//!
//! The list is the helper's: the built-in apps (`NeverShow::default` in
//! pikko-agent, also Settings' `DEFAULT_IDS` and `DEFAULT_NAMES`) plus
//! `~/.config/pikko/never-show.toml` (`bundle_ids`, `app_names`). An app
//! matches as the helper matches it: by id (a `.desktop` id or a Wayland
//! app id, any capitals), or by name ("1Password", "1Password 7").
//!
//! A list that can't be read or isn't written correctly hides every app:
//! guessing could name a hidden one. A missing file is the built-in list.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use pikko_bridge::DockApp;
use serde::Deserialize;

use crate::toplevel::Toplevel;

/// The built-in never-show apps, by id.
pub const BUILT_IN_IDS: [&str; 8] = [
    "com.1password.1password",
    "com.bitwarden.desktop",
    "org.keepassxc.KeePassXC",
    "com.apple.keychainaccess",
    "com.apple.Passwords",
    "org.gnome.seahorse.Application",
    "org.gnome.World.Secrets",
    "org.pikkoos.shell.bar",
];
/// The built-in never-show apps, by name.
pub const BUILT_IN_NAMES: [&str; 7] = [
    "1Password",
    "Bitwarden",
    "KeePassXC",
    "Keychain Access",
    "Passwords",
    "Passwords and Keys",
    "Secrets",
];
/// The file is small; a bigger one isn't read (and hides every app).
pub const MAX_FILE: u64 = 64 * 1024;

/// Which apps are never named to the assistant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeverShow {
    ids: Vec<String>,
    names: Vec<String>,
    /// The list couldn't be read: every app is hidden.
    all: bool,
}

impl Default for NeverShow {
    fn default() -> Self {
        NeverShow {
            ids: BUILT_IN_IDS.map(String::from).to_vec(),
            names: BUILT_IN_NAMES.map(String::from).to_vec(),
            all: false,
        }
    }
}

impl NeverShow {
    /// The list from reading the file: missing is the built-in list; an
    /// error or a file not written correctly hides every app.
    pub fn from_read(read: std::io::Result<String>) -> NeverShow {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Raw {
            bundle_ids: Vec<String>,
            app_names: Vec<String>,
        }
        let text = match read {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return NeverShow::default(),
            Err(_) => return NeverShow::everything(),
        };
        let Ok(raw) = toml::from_str::<Raw>(&text) else {
            return NeverShow::everything();
        };
        let mut me = NeverShow::default();
        me.ids
            .extend(raw.bundle_ids.into_iter().filter(|s| !s.trim().is_empty()));
        me.names
            .extend(raw.app_names.into_iter().filter(|s| !s.trim().is_empty()));
        me
    }

    /// Hides every app (the list couldn't be read).
    pub fn everything() -> NeverShow {
        NeverShow {
            all: true,
            ..NeverShow::default()
        }
    }

    /// The ids on the list (the built-in ones first).
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The list couldn't be read: every app counts as on it.
    pub fn hides_everything(&self) -> bool {
        self.all
    }

    /// Whether the app with id `id` (a `.desktop` id or an app id) is on
    /// the list.
    pub fn hides_id(&self, id: &str) -> bool {
        let lower = id.trim().to_lowercase();
        let id = lower.strip_suffix(".desktop").unwrap_or(&lower);
        self.all || (!id.is_empty() && self.ids.iter().any(|b| b.eq_ignore_ascii_case(id)))
    }

    /// Whether the app named `name` is on the list: the name, or the name
    /// then a space and more ("1Password 7").
    pub fn hides_name(&self, name: &str) -> bool {
        let lower = name.trim().trim_end_matches(".app").trim().to_lowercase();
        self.all
            || (!lower.is_empty()
                && self.names.iter().any(|a| {
                    let a = a.trim().to_lowercase();
                    !a.is_empty()
                        && (lower == a
                            || lower
                                .strip_prefix(&a)
                                .is_some_and(|rest| rest.starts_with(' ')))
                }))
    }

    /// Whether an app (its id when known, and its name) is on the list.
    pub fn hides_app(&self, id: Option<&str>, name: &str) -> bool {
        id.is_some_and(|id| self.hides_id(id)) || self.hides_name(name)
    }
}

/// Marks the dock's apps that are on the list (`never_show`): by their
/// `.desktop` id, their name, or any of their windows' app ids.
pub fn mark_dock(apps: &mut [DockApp], windows: &[Toplevel], list: &NeverShow) {
    for app in apps {
        let by_window = app.windows.iter().any(|id| {
            windows
                .iter()
                .any(|w| w.id == *id && list.hides_id(&w.app_id))
        });
        let hidden = by_window || list.hides_app(app.desktop_id.as_deref(), &app.name);
        app.never_show = hidden.then_some(true);
    }
}

/// A file's modification time and size, when it exists.
type Stamp = Option<(SystemTime, u64)>;

/// The names among `names` (apps using the camera or the microphone) that
/// are on the list, each once, in order.
pub fn never_show_names<'a>(
    names: impl IntoIterator<Item = &'a String>,
    list: &NeverShow,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        if list.hides_app(Some(n), n) && !out.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// `~/.config/pikko/never-show.toml`, read again whenever it changes.
#[derive(Debug)]
pub struct NeverShowFile {
    path: Option<PathBuf>,
    cache: RefCell<Option<(Stamp, NeverShow)>>,
}

impl Default for NeverShowFile {
    /// The user's file (`$HOME`); with no `$HOME`, every app is hidden.
    fn default() -> Self {
        let path = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join(".config/pikko/never-show.toml"));
        NeverShowFile {
            path,
            cache: RefCell::new(None),
        }
    }
}

impl NeverShowFile {
    pub fn at(path: &Path) -> NeverShowFile {
        NeverShowFile {
            path: Some(path.to_owned()),
            cache: RefCell::new(None),
        }
    }

    /// The list now (the file is read again when its time or size changed).
    pub fn current(&self) -> NeverShow {
        let Some(path) = &self.path else {
            return NeverShow::everything();
        };
        let stamp = std::fs::metadata(path)
            .ok()
            .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
        if let Some((s, list)) = &*self.cache.borrow()
            && *s == stamp
            && stamp.is_some()
        {
            return list.clone();
        }
        let list = match stamp {
            Some((_, len)) if len > MAX_FILE => NeverShow::everything(),
            _ => NeverShow::from_read(std::fs::read_to_string(path)),
        };
        *self.cache.borrow_mut() = Some((stamp, list.clone()));
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    fn win(id: u32, app_id: &str) -> Toplevel {
        Toplevel {
            id,
            app_id: app_id.into(),
            title: "Vault - Private".into(),
            activated: false,
            minimised: false,
            maximised: false,
            outputs: Vec::new(),
        }
    }

    fn app(desktop_id: Option<&str>, name: &str, windows: Vec<u32>) -> DockApp {
        DockApp {
            desktop_id: desktop_id.map(String::from),
            name: name.into(),
            detail: None,
            windows,
            active_window: None,
            never_show: None,
        }
    }

    #[test]
    fn built_in_apps_are_hidden_by_id_and_name() {
        let l = NeverShow::default();
        assert!(l.hides_id("org.keepassxc.KeePassXC.desktop"));
        assert!(l.hides_id("ORG.KEEPASSXC.KEEPASSXC"));
        assert!(l.hides_name("1Password 7"));
        assert!(l.hides_name("Bitwarden"));
        assert!(!l.hides_name("1Passwordish"));
        assert!(!l.hides_id("org.gnome.Nautilus.desktop"));
        assert!(!l.hides_app(Some("firefox_firefox.desktop"), "Firefox"));
        assert!(!l.hides_id(""));
        assert!(!l.hides_name(""));
    }

    #[test]
    fn the_file_adds_to_the_list_and_a_bad_one_hides_everything() {
        let l = NeverShow::from_read(Ok(
            "bundle_ids = [\"org.pikkoos.CcPractice\"]\napp_names = [\"Vault\"]\ntitle_words = [\"x\"]".into(),
        ));
        assert!(l.hides_id("org.pikkoos.CcPractice"));
        assert!(l.hides_name("Vault"));
        assert!(l.hides_name("Secrets"), "the built-in list stays");
        assert_eq!(
            NeverShow::from_read(Err(Error::from(ErrorKind::NotFound))),
            NeverShow::default()
        );
        for bad in [
            NeverShow::from_read(Err(Error::from(ErrorKind::PermissionDenied))),
            NeverShow::from_read(Ok("bundle_ids = 3".into())),
        ] {
            assert!(bad.hides_app(Some("org.gnome.Nautilus.desktop"), "Files"));
        }
    }

    #[test]
    fn dock_items_are_marked_by_id_name_or_window() {
        let l = NeverShow::from_read(Ok("bundle_ids = [\"org.pikkoos.CcPractice\"]".into()));
        let windows = [
            win(3, "org.pikkoos.CcPractice"),
            win(5, "org.gnome.TextEditor"),
        ];
        let mut apps = [
            app(Some("org.gnome.Nautilus.desktop"), "Files", vec![]),
            app(Some("org.keepassxc.KeePassXC.desktop"), "KeePassXC", vec![]),
            app(None, "CcPractice", vec![3]),
            app(Some("org.gnome.TextEditor.desktop"), "Text Editor", vec![5]),
            app(None, "Secrets", vec![]),
        ];
        mark_dock(&mut apps, &windows, &l);
        let marked: Vec<Option<bool>> = apps.iter().map(|a| a.never_show).collect();
        assert_eq!(marked, [None, Some(true), Some(true), None, Some(true)]);
    }

    #[test]
    fn capture_apps_on_the_list_are_named_once() {
        let l = NeverShow::default();
        let camera = ["Firefox".to_owned(), "KeePassXC".to_owned()];
        let mic = [
            "KeePassXC".to_owned(),
            "Bitwarden".to_owned(),
            "Notes".to_owned(),
        ];
        assert_eq!(
            never_show_names(camera.iter().chain(&mic), &l),
            ["KeePassXC", "Bitwarden"]
        );
        assert!(never_show_names(&["Notes".to_owned()], &l).is_empty());
    }

    #[test]
    fn the_file_is_read_again_when_it_changes() {
        let dir = std::env::temp_dir().join(format!("pikko-nevershow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("never-show.toml");
        let _ = std::fs::remove_file(&path);
        let f = NeverShowFile::at(&path);
        assert!(!f.current().hides_name("Vault"));
        std::fs::write(&path, "app_names = [\"Vault\"]").unwrap();
        assert!(f.current().hides_name("Vault"));
        std::fs::write(&path, "app_names = [\"Vault\", \"Safe box\"]").unwrap();
        assert!(f.current().hides_name("Safe box"));
        std::fs::write(&path, "nonsense = [").unwrap();
        assert!(f.current().hides_name("Files"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
