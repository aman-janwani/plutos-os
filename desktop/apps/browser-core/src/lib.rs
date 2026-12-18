//! Plutos Browser's core: what needs no display. GTK-free, so it builds and
//! tests on every platform (a Mac port later is mostly a new view layer).
//!
//! Task 45b brings [`Origin`] (what keys a site's zoom, permissions and saved
//! passwords) and [`Profile`] (where the lasting session keeps its files).
//! Tabs, history, bookmarks, sleep, sites and the Firefox hand-off join it in
//! later tasks.

mod origin;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use origin::{Origin, full_web_address};

/// Where the browser's lasting session keeps cookies, storage and its cache.
/// Private windows (Task 45e) keep nothing here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Cookies, page storage and (later) history and bookmarks:
    /// `~/.local/share/pikko/browser`.
    pub data: PathBuf,
    /// The page cache, safe to delete: `~/.cache/pikko/browser`.
    pub cache: PathBuf,
}

impl Profile {
    /// The person's own folders: `$XDG_DATA_HOME` and `$XDG_CACHE_HOME` when
    /// they are set to absolute paths, else `~/.local/share` and `~/.cache`.
    pub fn default_dirs() -> Profile {
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        Profile::under(
            &home,
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            std::env::var_os("XDG_CACHE_HOME").as_deref(),
        )
    }

    /// [`Profile::default_dirs`] for a given home folder and XDG values.
    pub fn under(home: &Path, xdg_data: Option<&OsStr>, xdg_cache: Option<&OsStr>) -> Profile {
        let base = |xdg: Option<&OsStr>, fallback: &[&str]| -> PathBuf {
            match xdg.map(Path::new).filter(|p| p.is_absolute()) {
                Some(p) => p.to_path_buf(),
                None => fallback.iter().fold(home.to_path_buf(), |p, s| p.join(s)),
            }
        };
        Profile {
            data: base(xdg_data, &[".local", "share"]).join("pikko/browser"),
            cache: base(xdg_cache, &[".cache"]).join("pikko/browser"),
        }
    }
}
