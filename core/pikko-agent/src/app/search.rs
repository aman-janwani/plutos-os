//! Finding files by name in the allowed folders. The names are read into
//! memory by [`NameIndex::refresh`], which may take a while and runs off the
//! async threads; [`NameIndex::find`] only looks at what was read, so typing
//! never waits for the disk.
//!
//! The names found go only to the app that asked: nothing here logs a name
//! or announces one to subscribers.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use unicode_normalization::UnicodeNormalization;

use crate::ipc::{FileHit, Folder};

/// The most names read; more are left out.
const MAX_NAMES: usize = 200_000;
/// How deep below an allowed folder names are read.
const MAX_DEPTH: usize = 12;

/// Folders that macOS shows as one file. What is inside them isn't the
/// person's own files, so only the package itself is found.
const PACKAGES: &[&str] = &[
    "app",
    "appex",
    "band",
    "bundle",
    "docarchive",
    "fcpbundle",
    "framework",
    "imovielibrary",
    "kext",
    "key",
    "logicx",
    "mpkg",
    "musiclibrary",
    "numbers",
    "pages",
    "photoslibrary",
    "pkg",
    "playground",
    "plugin",
    "rtfd",
    "scptd",
    "sparsebundle",
    "tvlibrary",
    "xcarchive",
    "xcodeproj",
    "xcworkspace",
    "xpc",
];

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The best matches, best first.
    pub files: Vec<FileHit>,
    /// False until the names have been read once.
    pub ready: bool,
    /// Allowed folders that could not be opened at the last reading.
    pub refused: Vec<Folder>,
}

/// The names in the allowed folders, as last read.
#[derive(Default)]
pub struct NameIndex {
    last: RwLock<Option<Arc<Names>>>,
}

struct Names {
    entries: Vec<Entry>,
    refused: Vec<Folder>,
    /// When the reading started.
    read_at: Instant,
}

struct Entry {
    path: String,
    /// The name in NFC and lower case, as it is compared.
    key: String,
    /// Seconds since the Unix epoch.
    modified: Option<i64>,
}

impl NameIndex {
    /// Reads the names in `folders` again, and then uses them in place of the
    /// old ones. Blocks while it reads: call it off the async threads.
    pub fn refresh(&self, folders: Vec<(Folder, PathBuf)>) {
        let names = Arc::new(read(folders));
        *self.last.write().unwrap_or_else(|e| e.into_inner()) = Some(names);
    }

    /// How long ago the names now used started to be read; `None` before the
    /// first reading is done.
    pub fn age(&self) -> Option<Duration> {
        self.names().map(|n| n.read_at.elapsed())
    }

    /// At most `limit` files whose names have every word of `query`. Files
    /// gone since the reading are left out.
    pub fn find(&self, query: &str, limit: usize) -> Found {
        self.find_where(query, limit, |_| true)
    }

    /// Like [`find`](Self::find), with only the paths `keep` says yes to.
    pub(crate) fn find_where(
        &self,
        query: &str,
        limit: usize,
        keep: impl Fn(&str) -> bool,
    ) -> Found {
        let Some(names) = self.names() else {
            return Found {
                files: vec![],
                ready: false,
                refused: vec![],
            };
        };
        let query = normal(query);
        let words: Vec<&str> = words(&query).collect();
        let mut files = Vec::new();
        if !words.is_empty() && limit > 0 {
            // Those where all words start a word, then the newest, then in
            // the order they were read. Plain numbers, so sorting even every
            // name stays quick.
            let mut hits: Vec<(bool, i64, usize)> = names
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let starts = matches(&e.key, &words)?;
                    if !keep(&e.path) {
                        return None;
                    }
                    let newest = e.modified.map_or(i64::MAX, |m| m.saturating_neg());
                    Some((!starts, newest, i))
                })
                .collect();
            hits.sort_unstable();
            for (_, _, i) in hits {
                if let Some(hit) = still_there(&names.entries[i]) {
                    files.push(hit);
                    if files.len() == limit {
                        break;
                    }
                }
            }
        }
        Found {
            files,
            ready: true,
            refused: names.refused.clone(),
        }
    }

    fn names(&self) -> Option<Arc<Names>> {
        self.last.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// `None` when some word of the query isn't in `key`; otherwise whether every
/// word starts a word of it.
fn matches(key: &str, words: &[&str]) -> Option<bool> {
    let mut all_start = true;
    for w in words {
        let mut inside = false;
        let mut starts = false;
        for (at, _) in key.match_indices(w) {
            inside = true;
            // The whole letter before it: one byte of a longer one can look
            // like a space on its own.
            if key[..at].chars().next_back().is_none_or(is_separator) {
                starts = true;
                break;
            }
        }
        if !inside {
            return None;
        }
        all_start &= starts;
    }
    Some(all_start)
}

/// The file as it is now, or `None` when it is gone or no longer a plain
/// file or folder.
fn still_there(e: &Entry) -> Option<FileHit> {
    let meta = std::fs::symlink_metadata(&e.path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    Some(FileHit {
        path: e.path.clone(),
        size: meta.is_file().then_some(meta.len()),
        modified: seconds(&meta).or(e.modified),
    })
}

/// Lower case, then NFC: macOS may give names with split accents.
fn normal(text: &str) -> String {
    text.to_lowercase().nfc().collect()
}

/// Words split at spaces and `. _ - ( ) [ ] ,` only, so a Tamil vowel sign
/// or an emoji never splits one.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_separator).filter(|w| !w.is_empty())
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '.' | '_' | '-' | '(' | ')' | '[' | ']' | ',')
}

fn seconds(meta: &std::fs::Metadata) -> Option<i64> {
    let t = meta.modified().ok()?;
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(e) => i64::try_from(e.duration().as_secs()).ok().map(|s| -s),
    }
}

/// Reads the names below `folders`, the shallow ones first, so a very big
/// folder leaves out its deepest names rather than another folder.
fn read(folders: Vec<(Folder, PathBuf)>) -> Names {
    let read_at = Instant::now();
    let mut entries = Vec::new();
    let mut refused = Vec::new();
    let mut todo: VecDeque<(PathBuf, usize, Option<Folder>)> = folders
        .into_iter()
        .map(|(folder, path)| (path, 0, Some(folder)))
        .collect();
    while let Some((dir, depth, top)) = todo.pop_front() {
        let list = match std::fs::read_dir(&dir) {
            Ok(list) => list,
            Err(e) => {
                // Only an allowed folder itself is named; one that isn't there
                // has nothing to find and isn't refused.
                if let Some(folder) = top
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    refused.push(folder);
                }
                continue;
            }
        };
        for item in list.flatten() {
            if entries.len() == MAX_NAMES {
                return Names {
                    entries,
                    refused,
                    read_at,
                };
            }
            let name = item.file_name();
            // A name that isn't text can't be sent to the app as it is.
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') {
                continue;
            }
            // Never follows a link: it could lead out of the allowed folders.
            let Ok(meta) = item.metadata() else { continue };
            if meta.file_type().is_symlink() || hidden(&meta) {
                continue;
            }
            let path = item.path();
            let Some(text) = path.to_str() else { continue };
            entries.push(Entry {
                path: text.to_owned(),
                key: normal(name),
                modified: seconds(&meta),
            });
            if meta.is_dir() && depth + 1 < MAX_DEPTH && !package(name) {
                todo.push_back((path, depth + 1, None));
            }
        }
    }
    Names {
        entries,
        refused,
        read_at,
    }
}

fn package(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((_, ext)) => PACKAGES.iter().any(|p| p.eq_ignore_ascii_case(ext)),
        None => false,
    }
}

/// Finder's own hidden flag, as on `~/Library`.
#[cfg(target_os = "macos")]
fn hidden(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    meta.st_flags() & libc::UF_HIDDEN != 0
}

#[cfg(not(target_os = "macos"))]
fn hidden(_: &std::fs::Metadata) -> bool {
    false
}
