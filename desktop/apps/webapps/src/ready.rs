//! The ready-made web apps: well-known websites that open from the launcher
//! as apps of their own, in Plutos Browser's engine
//! (`pikko-browser --web-app <id>`), each with its own window, app id,
//! icon and sign-in.
//!
//! The list is compiled in and never fetched. Each entry names somebody
//! else's website: the name only says which site opens. Plutos draws its own
//! icon for each one and never ships the site's logo, because GitHub and
//! Google both ask others not to use theirs as an app's icon without
//! permission, and [`ReadyApp::notice`] says that Plutos didn't make the site.
//!
//! What is left out, and why (WebKitGTK can't do it yet): video calls (Meet,
//! Teams, Zoom) and copy-protected video and music (Netflix, Spotify). A site
//! on the browser's known-sites list never belongs here; a test checks it.

use std::io;
use std::path::{Path, PathBuf};

/// The app ids of the ready-made web apps all start with this. The assistant
/// treats every one of them as a browser (`pap_tree::is_browser`): each page
/// needs its own yes.
pub const APP_ID_PREFIX: &str = "org.pikkoos.WebApp.";

/// Google's sign-in, which every Google app passes through.
const GOOGLE_SIGN_IN: &str = "accounts.google.com";

/// One ready-made web app.
#[derive(Debug, PartialEq, Eq)]
pub struct ReadyApp {
    /// The word after `--web-app`, and the name of its folder of cookies.
    pub id: &'static str,
    /// Its app id's last part: `org.pikkoos.WebApp.<part>`.
    pub part: &'static str,
    /// The site's own name, as people know it.
    pub name: &'static str,
    /// Who runs the site.
    pub owner: &'static str,
    /// Where it opens.
    pub start: &'static str,
    /// The hosts that are this app, each with every host below it. A link the
    /// person clicks to any other site opens in their web browser.
    pub sites: &'static [&'static str],
}

/// The list, by name.
pub const READY: &[ReadyApp] = &[
    ReadyApp {
        id: "github",
        part: "GitHub",
        name: "GitHub",
        owner: "GitHub",
        start: "https://github.com/",
        sites: &["github.com"],
    },
    ReadyApp {
        id: "gmail",
        part: "Gmail",
        name: "Gmail",
        owner: "Google",
        start: "https://mail.google.com/",
        sites: &["mail.google.com", GOOGLE_SIGN_IN],
    },
    ReadyApp {
        id: "google-calendar",
        part: "GoogleCalendar",
        name: "Google Calendar",
        owner: "Google",
        start: "https://calendar.google.com/",
        sites: &["calendar.google.com", GOOGLE_SIGN_IN],
    },
    ReadyApp {
        id: "google-drive",
        part: "GoogleDrive",
        name: "Google Drive",
        owner: "Google",
        start: "https://drive.google.com/",
        // Documents, sheets and slides open on docs.google.com.
        sites: &["drive.google.com", "docs.google.com", GOOGLE_SIGN_IN],
    },
    ReadyApp {
        id: "wikipedia",
        part: "Wikipedia",
        name: "Wikipedia",
        owner: "the Wikimedia Foundation",
        start: "https://www.wikipedia.org/",
        // Signing in passes through auth.wikimedia.org.
        sites: &["wikipedia.org", "wikimedia.org"],
    },
    ReadyApp {
        id: "youtube",
        part: "YouTube",
        name: "YouTube",
        owner: "Google",
        start: "https://www.youtube.com/",
        sites: &["youtube.com", GOOGLE_SIGN_IN],
    },
];

impl ReadyApp {
    /// `org.pikkoos.WebApp.GitHub`: the window's app id and the program's
    /// name on the session bus.
    pub fn app_id(&self) -> String {
        format!("{APP_ID_PREFIX}{}", self.part)
    }

    /// `org.pikkoos.WebApp.GitHub.desktop`.
    pub fn desktop_id(&self) -> String {
        format!("{}.desktop", self.app_id())
    }

    /// Whether `host` (lower-case ASCII) is one of this app's own sites.
    pub fn owns(&self, host: &str) -> bool {
        self.sites.iter().any(|s| {
            host == *s
                || host
                    .strip_suffix(s)
                    .is_some_and(|below| below.ends_with('.'))
        })
    }

    /// The site as a person would write it: `github.com`.
    pub fn site(&self) -> &'static str {
        let host = self.start.strip_prefix("https://").unwrap_or(self.start);
        let host = host.split('/').next().unwrap_or(host);
        host.strip_prefix("www.").unwrap_or(host)
    }

    /// Its desktop entry, as `pikko-apps` installs it
    /// (`desktop/apps/data`; a test holds the two together).
    pub fn entry(&self) -> String {
        let app_id = self.app_id();
        format!(
            "[Desktop Entry]\nType=Application\nName={}\n\
             Comment=A website run by {}, opened as an app\n\
             Exec=pikko-browser --web-app {}\nIcon={app_id}\nTerminal=false\n\
             Categories=Network;\nKeywords=web;website;internet;\nStartupNotify=true\n\
             StartupWMClass={app_id}\nDBusActivatable=false\n{}=true\n",
            self.name,
            self.owner,
            self.id,
            crate::KEY
        )
    }

    /// Takes the app out of the launcher for this person: a hidden entry of
    /// the same name in `dir`, their own launchers folder
    /// (`~/.local/share/applications`), which stands in for the installed
    /// one. The installed files and the sign-in stay. A file there that
    /// Plutos didn't make is left alone.
    pub fn take_out(&self, dir: &Path) -> io::Result<()> {
        self.ours_or_absent(dir)?;
        std::fs::create_dir_all(dir)?;
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={}\nHidden=true\n{}=true\n",
            self.name,
            crate::KEY
        );
        let tmp = dir.join(format!(".{}.tmp", self.app_id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, self.override_file(dir)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Puts an app that was taken out back in the launcher.
    pub fn put_back(&self, dir: &Path) -> io::Result<()> {
        if !self.ours_or_absent(dir)? {
            return Ok(());
        }
        std::fs::remove_file(self.override_file(dir))
    }

    /// Whether [`Self::take_out`] took it out.
    pub fn is_taken_out(&self, dir: &Path) -> bool {
        self.ours_or_absent(dir).unwrap_or(false)
    }

    fn override_file(&self, dir: &Path) -> PathBuf {
        dir.join(self.desktop_id())
    }

    /// Whether our hidden entry is there; an error when the file is
    /// somebody else's.
    fn ours_or_absent(&self, dir: &Path) -> io::Result<bool> {
        match std::fs::read_to_string(self.override_file(dir)) {
            Ok(text) if crate::is_ours(&text) && text.lines().any(|l| l == "Hidden=true") => {
                Ok(true)
            }
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "this entry was not made by Plutos",
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Who runs the site, and that Plutos doesn't.
    pub fn notice(&self) -> String {
        format!(
            "{} is a website run by {}. Plutos didn't make it, and isn't a partner of {}.",
            self.name, self.owner, self.owner
        )
    }
}

/// The app `id` names (exactly as it is written in [`READY`]).
pub fn by_id(id: &str) -> Option<&'static ReadyApp> {
    READY.iter().find(|a| a.id == id)
}

/// The app a desktop entry's id names.
pub fn by_desktop_id(desktop_id: &str) -> Option<&'static ReadyApp> {
    READY.iter().find(|a| a.desktop_id() == desktop_id)
}
