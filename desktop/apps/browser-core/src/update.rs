//! Updates (design 3.2). Ubuntu's security updates replace WebKitGTK under a
//! running browser, which keeps the old library loaded until it restarts. The
//! browser notes the library's file (device and inode) at start; dpkg writes
//! a new file and renames it over the old one, so a new inode at that path
//! means an update. It then shows "Restart to finish an update", and
//! restarts by itself, restoring its tabs, once that loses nothing.

use std::path::{Path, PathBuf};

use crate::tabs::TabState;

/// The library's file name, as `/proc/self/maps` shows it (with its version
/// after it).
pub const LIBRARY_NAME: &str = "libwebkitgtk-6.0.so";
/// How long nobody has used the browser before it may restart by itself.
pub const IDLE_BEFORE_RESTART_MS: u64 = 10 * 60 * 1000;

/// The path of WebKitGTK in a `/proc/<pid>/maps` text. A library replaced
/// since it was loaded is shown with " (deleted)" after it; that is dropped.
pub fn library_from_maps(maps: &str) -> Option<PathBuf> {
    maps.lines().find_map(|line| {
        let path = line
            .split_whitespace()
            .skip(5)
            .collect::<Vec<_>>()
            .join(" ");
        let path = path.strip_suffix(" (deleted)").unwrap_or(&path);
        let p = Path::new(path);
        let name = p.file_name()?.to_str()?;
        (p.is_absolute() && name.starts_with(LIBRARY_NAME)).then(|| p.to_path_buf())
    })
}

/// A file's (device, inode), or `None` when it can't be read.
pub fn file_id(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Watches the WebKitGTK library the browser started with.
#[derive(Debug, Clone)]
pub struct UpdateWatch {
    library: PathBuf,
    at_start: Option<(u64, u64)>,
}

impl UpdateWatch {
    /// Notes the library file as it is now.
    pub fn new(library: PathBuf) -> UpdateWatch {
        let at_start = file_id(&library);
        UpdateWatch { library, at_start }
    }

    pub fn library(&self) -> &Path {
        &self.library
    }

    /// The library file's (device, inode) now.
    pub fn now(&self) -> Option<(u64, u64)> {
        file_id(&self.library)
    }

    /// The file at the library's path is no longer the one loaded at start.
    /// A library that couldn't be read at start is never "changed".
    pub fn changed(&self, now: (u64, u64)) -> bool {
        self.at_start.is_some_and(|start| start != now)
    }
}

/// The browser may restart by itself: nobody used it for ten minutes, no
/// awake tab plays sound, and no awake page asks before it is closed.
pub fn may_restart(idle_ms: u64, tabs: &[TabState]) -> bool {
    idle_ms >= IDLE_BEFORE_RESTART_MS
        && !tabs
            .iter()
            .any(|t| t.awake && (t.playing || t.asks_before_close))
}
