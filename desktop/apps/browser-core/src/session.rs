//! The session file, `<profile>/session.json`: every window's tabs, which
//! one is in front, and each tab's back list, so a crash or a restart after
//! an update brings them back. It is written on every tab change, to a
//! temporary file that is then renamed over the old one, so a crash at any
//! moment leaves either the old session or the new one, never half of one.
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedTab {
    /// The address, or empty for a new tab that showed nothing.
    pub url: String,
    pub title: String,
    /// `WebView::session_state`, serialized.
    pub state: Vec<u8>,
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
    /// Base64.
    #[serde(default)]
    state: String,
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
                            url: t.url.clone(),
                            title: t.title.clone(),
                            state: base64_encode(&t.state),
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
                if !(t.url.is_empty() || is_web(&t.url)) {
                    return None;
                }
                tabs.push(SavedTab {
                    url: t.url,
                    title: t.title,
                    state: base64_decode(&t.state)?,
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

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (i, quad) in bytes.chunks(4).enumerate() {
        let last = i == bytes.len() / 4 - 1;
        let pad = quad.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &quad[..4 - pad] {
            n = (n << 6) | value(c)?;
        }
        n <<= 6 * pad as u32;
        let got = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&got[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for n in 0..70usize {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 % 256) as u8).collect();
            assert_eq!(
                base64_decode(&base64_encode(&data)).as_deref(),
                Some(&data[..]),
                "{n}"
            );
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_decode("Zm8="), Some(b"fo".to_vec()));
        assert_eq!(base64_decode("Zm8"), None);
        assert_eq!(base64_decode("Z=8="), None);
        assert_eq!(base64_decode("Zm8=Zm8="), None);
    }
}
