//! Where the Apps grid's apps come from (design 9.2.8).
//!
//! [`AppSource`] gives the three sections: built-in apps, made apps and web
//! apps. Production ([`Installed`]) reads the installed `.desktop` entries
//! GIO would show: built-in ones are the entries with `X-Pikko-Builtin=true`,
//! web apps the ones with `X-Pikko-WebApp=true` (the ready-made ones and the
//! websites a person added in the App store). Made apps arrive with agentd
//! phase 2, so that section is empty until then (the page hides an empty
//! section).
//!
//! Removing a web app only writes or deletes a small file of ours in the
//! person's own launchers folder ([`pikko_webapps`]), so it needs no
//! approval; the App store puts a ready-made one back.
//!
//! Names come from `.desktop` files, which are outside text: they are made
//! plain and short before they reach the page. Nothing here sends anything
//! anywhere.

use std::io;
use std::path::Path;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_bridge::AppKind;
use pikko_shell_core::menubar::plain_text;

use pikko_webapps::ready;

use super::apps;

/// The App Store's desktop entry: "Get more apps" shows only when it exists.
pub const APP_STORE_ID: &str = "org.pikkoos.AppStore.desktop";

/// The `.desktop` key that marks an app Pikko ships.
pub const BUILTIN_KEY: &str = "X-Pikko-Builtin";

/// The longest app name the grid shows.
const NAME_MAX: usize = 40;

/// What the host says when asked to remove an app before phase 2 exists.
pub const REMOVE_NOT_READY: &str = "Removing apps isn't ready yet. It's coming in a later update.";
/// Built-in apps stay: they have no remove.
pub const BUILTIN_STAYS: &str = "Built-in apps can't be removed.";
/// A web app's launcher is somebody else's file.
pub const NOT_OURS: &str = "Plutos didn't make that one, so I left it alone.";
/// The launchers folder can't be written.
pub const NOT_REMOVED: &str = "I couldn't remove that app.";
/// An id the grid never listed.
pub const NOT_LISTED: &str = "That isn't in the list any more. Look again.";

/// One app in the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppItem {
    pub desktop_id: String,
    pub name: String,
    pub pinned: bool,
    pub kind: AppKind,
}

/// The grid's three sections, each by name.
pub trait AppSource {
    fn builtin(&self) -> Vec<AppItem>;
    fn made(&self) -> Vec<AppItem>;
    fn web(&self) -> Vec<AppItem>;
}

/// The installed apps; `pinned` is the dock's pinned list.
pub struct Installed {
    pub pinned: Vec<String>,
}

impl AppSource for Installed {
    fn builtin(&self) -> Vec<AppItem> {
        self.marked(BUILTIN_KEY, AppKind::Builtin)
    }

    // Made apps arrive with agentd phase 2.
    fn made(&self) -> Vec<AppItem> {
        Vec::new()
    }

    fn web(&self) -> Vec<AppItem> {
        self.marked(pikko_webapps::KEY, AppKind::Web)
    }
}

impl Installed {
    /// The installed apps whose entry has `key=true`, by name.
    fn marked(&self, key: &str, kind: AppKind) -> Vec<AppItem> {
        let mut items: Vec<AppItem> = gio::AppInfo::all()
            .into_iter()
            .filter(|a| a.should_show())
            .filter_map(|a| {
                let id = a.id()?.to_string();
                let desktop = gio_unix::DesktopAppInfo::new(&id)?;
                is_true_flag(desktop.string(key).as_deref()).then(|| AppItem {
                    name: clean_name(a.name().as_str(), &id),
                    pinned: self.pinned.contains(&id),
                    desktop_id: id,
                    kind,
                })
            })
            .collect();
        sort_items(&mut items);
        items
    }
}

/// Whether a mark's value (`X-Pikko-Builtin`, `X-Pikko-WebApp`) is set
/// (exactly "true", as the desktop-entry spec writes a boolean).
pub fn is_true_flag(value: Option<&str>) -> bool {
    value == Some("true")
}

/// A name for the page: plain and short; the desktop id when the entry has
/// no usable name.
pub fn clean_name(name: &str, desktop_id: &str) -> String {
    let n = plain_text(name, NAME_MAX);
    if n.is_empty() {
        plain_text(desktop_id.trim_end_matches(".desktop"), NAME_MAX)
    } else {
        n
    }
}

/// By name, without regard to case, then by id (a stable order).
pub fn sort_items(items: &mut [AppItem]) {
    items.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.desktop_id.cmp(&b.desktop_id))
    });
}

/// Whether "Get more apps" shows: the App Store entry is installed.
pub fn store_installed() -> bool {
    apps::launchable().iter().any(|id| id == APP_STORE_ID)
}

/// Whether the host can make an app from a description. Not before agentd
/// phase 2: the grid's box then answers in-page and sends nothing.
pub fn can_make() -> bool {
    false
}

/// Removes the made or web app `id`: only one `source` lists, never a
/// built-in one. A made app's removal is agentd phase 2's; until then the
/// answer says so and nothing changes.
pub fn remove(source: &dyn AppSource, id: &str) -> Result<(), &'static str> {
    if source.builtin().iter().any(|a| a.desktop_id == id) {
        return Err(BUILTIN_STAYS);
    }
    if source.web().iter().any(|a| a.desktop_id == id) {
        return remove_web(&glib::user_data_dir().join("applications"), id);
    }
    if source.made().iter().any(|a| a.desktop_id == id) {
        return Err(REMOVE_NOT_READY);
    }
    Err(NOT_LISTED)
}

/// Takes a ready-made web app out of `launchers`' view, or deletes a website
/// the person added. The website and the sign-in there are not touched.
fn remove_web(launchers: &Path, id: &str) -> Result<(), &'static str> {
    let done = match ready::by_desktop_id(id) {
        Some(app) => app.take_out(launchers),
        None => pikko_webapps::remove(launchers, id.trim_end_matches(".desktop")),
    };
    done.map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::InvalidInput => NOT_OURS,
        io::ErrorKind::NotFound => NOT_LISTED,
        _ => NOT_REMOVED,
    })
}
