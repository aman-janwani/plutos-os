//! The session file, `<profile>/session.json`: every window's tabs, which
//! one is in front, and each tab's address, title and scroll, so a crash or
//! a restart after an update brings them back. Only http(s) addresses are
//! kept, never WebKit's saved state (its back list can hold what a form
//! sent, a password included): a restored tab loads its address with a GET.
//! It is written on every tab change, to a temporary file that is then
//! renamed over the old one, so a crash at any moment leaves either the old
//! session or the new one, never half of one.
//!
//! The file carries a version and holds windows, each with its own tabs;
//! a tab has room for its flags (pinned, muted, its group). Fields a later
//! version adds are read as their defaults by this one, and fields this one
//! doesn't know are ignored, so the format grows without a break.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::text::is_web;

/// The most tabs a session file may bring back, over all its windows.
pub const MAX_SAVED_TABS: usize = 500;
/// The most windows a session file may bring back.
pub const MAX_SAVED_WINDOWS: usize = 50;
/// The session file's format.
pub const SESSION_VERSION: u32 = 1;
/// A session file bigger than this is not read.
pub const MAX_SESSION_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedTab {
    /// The address, or empty for a new tab that showed nothing.
    pub url: String,
    pub title: String,
    /// How far down the page was scrolled, in CSS pixels.
    pub scroll: u32,
    pub pinned: bool,
    pub muted: bool,
    /// The tab group it is in (tab groups arrive later).
    pub group: Option<u32>,
}

/// One window's tabs, in strip order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWindow {
    pub id: u32,
    pub tabs: Vec<SavedTab>,
    /// The front tab's index in `tabs`.
    pub front: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSession {
    pub windows: Vec<SavedWindow>,
}

#[derive(Serialize, Deserialize)]
struct Wire {
    version: u32,
    windows: Vec<WireWindow>,
}

#[derive(Serialize, Deserialize)]
struct WireWindow {
    id: u32,
    front: usize,
    tabs: Vec<WireTab>,
}

#[derive(Serialize, Deserialize)]
struct WireTab {
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    scroll: u32,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    group: Option<u32>,
}

pub struct SessionFile;

impl SessionFile {
    /// Where [`SessionFile::save`] writes before the rename.
    pub fn temp_path(path: &Path) -> PathBuf {
        let mut name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(".tmp");
        path.with_file_name(name)
    }

    /// Writes the session whole: a temporary file (the person's alone),
    /// flushed to disk, then renamed over the old one.
    pub fn save(path: &Path, session: &SavedSession) -> io::Result<()> {
        let wire = Wire {
            version: SESSION_VERSION,
            windows: session
                .windows
                .iter()
                .map(|w| WireWindow {
                    id: w.id,
                    front: w.front,
                    tabs: w
                        .tabs
                        .iter()
                        .map(|t| WireTab {
                            url: web_or_blank(&t.url),
                            title: t.title.clone(),
                            scroll: t.scroll,
                            pinned: t.pinned,
                            muted: t.muted,
                            group: t.group,
                        })
                        .collect(),
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&wire).map_err(io::Error::other)?;
        write_atomically(path, &bytes)
    }

    /// The last whole session, or `None` when there is none, it is damaged,
    /// or it is from a newer format. Only web addresses (and empty new tabs)
    /// are brought back, and a window without tabs is left out.
    pub fn load(path: &Path) -> Option<SavedSession> {
        if fs::metadata(path).ok()?.len() > MAX_SESSION_BYTES {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        let wire: Wire = serde_json::from_slice(&bytes).ok()?;
        if wire.version != SESSION_VERSION || wire.windows.len() > MAX_SAVED_WINDOWS {
            return None;
        }
        let mut count = 0;
        let mut windows = Vec::new();
        for w in wire.windows {
            if w.tabs.is_empty() {
                continue;
            }
            count += w.tabs.len();
            if count > MAX_SAVED_TABS {
                return None;
            }
            let mut tabs = Vec::with_capacity(w.tabs.len());
            for t in w.tabs {
                // A tab that isn't a web page comes back blank; the others stay.
                tabs.push(SavedTab {
                    url: web_or_blank(&t.url),
                    title: t.title,
                    scroll: t.scroll,
                    pinned: t.pinned,
                    muted: t.muted,
                    group: t.group,
                });
            }
            let front = w.front.min(tabs.len() - 1);
            windows.push(SavedWindow {
                id: w.id,
                tabs,
                front,
            });
        }
        (!windows.is_empty()).then_some(SavedSession { windows })
    }
}

/// A web address as it is, anything else as a blank tab.
fn web_or_blank(url: &str) -> String {
    if is_web(url) {
        url.to_string()
    } else {
        String::new()
    }
}

/// Writes `bytes` to `path` through a temporary file and a rename, so the
/// file is always whole. The file is the person's alone (0600).
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = SessionFile::temp_path(path);
    let result = (|| -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        // The rename itself reaches the disk with the folder.
        if let Some(dir) = path.parent()
            && let Ok(d) = File::open(dir)
        {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() && tmp.is_file() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
