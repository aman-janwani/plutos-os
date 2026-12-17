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

/// How much one reading may take in.
struct Limits {
    /// The most names kept; more are left out.
    names: usize,
    /// The most entries looked at, kept or skipped (a folder of a million
    /// hidden files must not keep a reading going).
    looked: usize,
}

const LIMITS: Limits = Limits {
    names: 200_000,
    looked: 800_000,
};
/// How deep below an allowed folder names are read.
const MAX_DEPTH: usize = 12;
/// A search looks for at most this many files per file shown, to see that
/// they are still there. A folder emptied since the reading then means fewer
/// files shown, not a look at every name in it.
const LOOKS_PER_RESULT: usize = 4;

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
    folder: Folder,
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
        let names = Arc::new(read(folders, &LIMITS, &device));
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

    /// Like [`find`](Self::find), with only files in the folders `keep`
    /// says yes to.
    pub(crate) fn find_where(
        &self,
        query: &str,
        limit: usize,
        keep: impl Fn(Folder) -> bool,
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
                    if !keep(e.folder) {
                        return None;
                    }
                    let newest = e.modified.map_or(i64::MAX, |m| m.saturating_neg());
                    Some((!starts, newest, i))
                })
                .collect();
            hits.sort_unstable();
            let looks = limit.saturating_mul(LOOKS_PER_RESULT);
            for (_, _, i) in hits.into_iter().take(looks) {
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

/// Lower case, then NFC: macOS may give names with split accents. This is
/// deliberately the brief's "lower case", not full case folding or NFKC:
/// "Straße" isn't found by "strasse", nor "ﬁle" by "file".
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

/// Reads the names below `folders`. Each folder is read shallow names
/// first, and the folders take turns: each turn gives every folder not yet
/// read to the end an equal share of the names still allowed. So a huge
/// folder leaves out its deepest names, never another folder's.
fn read(folders: Vec<(Folder, PathBuf)>, limits: &Limits, device: &Device) -> Names {
    let read_at = Instant::now();
    let mut entries = Vec::new();
    let mut walks: Vec<Walk> = folders.into_iter().map(Walk::new).collect();
    let mut looked = 0;
    loop {
        let going = walks.iter().filter(|w| !w.done).count();
        let left = limits.names - entries.len();
        if going == 0 || left == 0 || looked >= limits.looked {
            break;
        }
        let share = (left / going).max(1);
        for walk in walks.iter_mut().filter(|w| !w.done) {
            let left = limits.names - entries.len();
            if left == 0 {
                break;
            }
            walk.step(&mut entries, share.min(left), &mut looked, limits, device);
        }
    }
    Names {
        entries,
        refused: walks
            .iter()
            .filter(|w| w.refused)
            .map(|w| w.folder)
            .collect(),
        read_at,
    }
}

/// How far one allowed folder has been read.
struct Walk {
    folder: Folder,
    /// The disk the allowed folder is on, once it is open.
    disk: Option<u64>,
    /// Folders still to read, and how deep their names are.
    todo: VecDeque<(PathBuf, usize)>,
    /// The folder being read now.
    open: Option<(std::fs::ReadDir, usize)>,
    done: bool,
    refused: bool,
}

impl Walk {
    fn new((folder, path): (Folder, PathBuf)) -> Walk {
        Walk {
            folder,
            disk: None,
            todo: VecDeque::from([(path, 1)]),
            open: None,
            done: false,
            refused: false,
        }
    }

    /// Reads until `share` names are kept, or this folder ends, or it has
    /// looked at four entries per name of its share (hidden ones too).
    fn step(
        &mut self,
        entries: &mut Vec<Entry>,
        share: usize,
        looked: &mut usize,
        limits: &Limits,
        device: &Device,
    ) {
        let (mut kept, mut seen) = (0, 0);
        let most_seen = share.saturating_mul(4);
        while kept < share && seen < most_seen && *looked < limits.looked {
            let Some((list, depth)) = &mut self.open else {
                let Some((dir, depth)) = self.todo.pop_front() else {
                    self.done = true;
                    return;
                };
                let root = self.disk.is_none();
                match std::fs::read_dir(&dir) {
                    Ok(list) => {
                        if root {
                            // The allowed folder itself may be a link (to
                            // another disk too); what is inside it isn't followed.
                            let meta = std::fs::metadata(&dir);
                            self.disk = Some(meta.map_or(0, |m| device(&dir, &m)));
                        }
                        self.open = Some((list, depth));
                    }
                    // Only an allowed folder itself is named; one that isn't
                    // there has nothing to find and isn't refused.
                    Err(e) if root => {
                        self.refused = e.kind() != std::io::ErrorKind::NotFound;
                        self.done = true;
                        return;
                    }
                    Err(_) => {}
                }
                continue;
            };
            let depth = *depth;
            let item = match list.next() {
                Some(Ok(item)) => item,
                // An error ends this folder's list; the others go on.
                Some(Err(_)) | None => {
                    self.open = None;
                    continue;
                }
            };
            seen += 1;
            *looked += 1;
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
                folder: self.folder,
                path: text.to_owned(),
                key: normal(name),
                modified: seconds(&meta),
            });
            kept += 1;
            // Never into another disk, such as a network share that may not
            // answer, nor into a package.
            if meta.is_dir()
                && depth < MAX_DEPTH
                && !package(name)
                && Some(device(&path, &meta)) == self.disk
            {
                self.todo.push_back((path, depth + 1));
            }
        }
    }
}

/// Which disk something is on; tests pretend some folders are elsewhere.
type Device = dyn Fn(&std::path::Path, &std::fs::Metadata) -> u64;

#[cfg(unix)]
fn device(_: &std::path::Path, meta: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(meta)
}

#[cfg(not(unix))]
fn device(_: &std::path::Path, _: &std::fs::Metadata) -> u64 {
    0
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn file(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(path).unwrap();
    }

    fn keys(names: &Names) -> Vec<&str> {
        let mut keys: Vec<&str> = names.entries.iter().map(|e| e.key.as_str()).collect();
        keys.sort();
        keys
    }

    fn folders(home: &Path) -> Vec<(Folder, PathBuf)> {
        Folder::ALL
            .iter()
            .map(|f| (*f, home.join(f.name())))
            .collect()
    }

    /// A disk mounted inside Downloads, as a network share or a USB stick can
    /// be: its name is found, but nothing on it is read.
    #[test]
    fn another_disk_inside_a_folder_is_not_entered() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("Downloads");
        file(&d.join("rental contract.pdf"));
        file(&d.join("Backup disk/rental flat.pdf"));
        file(&d.join("trips/rental car.pdf"));
        let elsewhere = |path: &Path, meta: &std::fs::Metadata| {
            if path.ends_with("Backup disk") {
                u64::MAX
            } else {
                device(path, meta)
            }
        };
        let names = read(folders(dir.path()), &LIMITS, &elsewhere);
        assert_eq!(
            keys(&names),
            [
                "backup disk",
                "rental car.pdf",
                "rental contract.pdf",
                "trips"
            ]
        );
    }

    /// The names allowed are shared: a huge Downloads doesn't leave
    /// Documents out, and a folder that can't be opened is still named.
    #[cfg(unix)]
    #[test]
    fn a_huge_folder_leaves_room_for_the_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let h = dir.path();
        for i in 0..50 {
            file(&h.join(format!("Downloads/holiday {i}.jpg")));
        }
        file(&h.join("Documents/rental contract.pdf"));
        file(&h.join("Documents/street party.docx"));
        std::fs::create_dir_all(h.join("Desktop")).unwrap();
        let shut = h.join("Desktop");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read_dir(&shut).is_ok();
        let small = Limits {
            names: 10,
            looked: 1_000,
        };
        let names = read(folders(h), &small, &device);
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(names.entries.len(), 10);
        let keys = keys(&names);
        assert!(keys.contains(&"rental contract.pdf"), "{keys:?}");
        assert!(keys.contains(&"street party.docx"), "{keys:?}");
        if !readable {
            assert_eq!(names.refused, vec![Folder::Desktop]);
        }
    }

    /// Hidden files are skipped but still looked at; a folder full of them
    /// can't keep a reading going, nor take another folder's turn.
    #[test]
    fn a_folder_of_hidden_files_ends_the_reading() {
        let dir = tempfile::tempdir().unwrap();
        let h = dir.path();
        for i in 0..100 {
            file(&h.join(format!("Downloads/.cache {i}")));
        }
        file(&h.join("Downloads/after/late.pdf"));
        file(&h.join("Documents/rental contract.pdf"));
        let small = Limits {
            names: 10,
            looked: 40,
        };
        let names = read(folders(h), &small, &device);
        let keys = keys(&names);
        assert!(keys.contains(&"rental contract.pdf"), "{keys:?}");
        assert!(!keys.contains(&"late.pdf"), "{keys:?}");
    }
}
