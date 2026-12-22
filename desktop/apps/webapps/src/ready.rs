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
