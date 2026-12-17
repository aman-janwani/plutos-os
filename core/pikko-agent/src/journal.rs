//! The change journal (agent mode, docs/design/2026-12-13-agent-mode.md,
//! section 2): every change an agent run makes is written down before it
//! happens, so it can be reviewed, put back, or accepted, and so a crash
//! never leaves a file half changed. The Mac app's changes are kept here too,
//! as runs of kind [`RunKind::App`], with no review card.
//!
//! Layout, under one folder (0700, files 0600):
//!
//! ```text
//! index.json            the runs (a cache; rebuilt from runs/ when damaged)
//! runs/<run>.jsonl      one record per line, appended and fsynced first
//! blobs/<sha256>        before-copies of edited files
//! trash/<run>/<n>/      things the run moved out of the way, with their names
//! ```
//!
//! The order for every change is: write the entry as `planned` (fsync), take
//! any before-copy (fsync), do the change with one atomic step (a rename),
//! mark the entry `done` (fsync). If the process dies in between, the next
//! [`Journal::open`] looks at the disk and either completes the entry or
//! rolls it back, so each file is fully changed or not changed at all. A move
//! never replaces a file that appears at the last moment, and a run file is
//! never left with half a line for the next record to join.
//!
//! Nothing here is ever sent anywhere, and nothing is ever deleted except by
//! the 30-day sweep ([`Journal::sweep`]).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use pikko_ipc::{
    ChangeWhat, ConflictChoice, LineState, ReviewLine, ReviewStatus, ReviewView, UndoAsk, Via,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Days the originals are kept after the person accepts (or puts a line back).
pub const KEEP_DAYS: i64 = 30;
/// Days after which an unanswered review gets one nudge in the thread.
pub const NUDGE_DAYS: i64 = 14;
/// Days after which an unanswered review is closed as kept.
pub const UNREVIEWED_DAYS: i64 = 60;
const DAY: i64 = 86_400;
/// How often a move tries the next name when the one it chose was just taken.
const MOVE_TRIES: u32 = 20;

/// How much the journal may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// One before-copy (an edited file).
    pub per_file: u64,
    /// What one run may keep (before-copies and trashed files).
    pub per_run: u64,
    /// Changes one run may make, not counting the folders it makes.
    pub per_run_entries: usize,
    pub per_run_trashed: usize,
    /// New folders one of the Mac app's runs may make. Agent runs share
    /// `per_run_entries + per_run_folders` between folders and changes.
    pub per_run_folders: usize,
    /// The whole journal.
    pub total: u64,
    /// Also never more than a tenth of the free space on the journal's disk.
    pub free_tenth: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            per_file: 25 * 1024 * 1024,
            per_run: 200 * 1024 * 1024,
            per_run_entries: 300,
            per_run_trashed: 100,
            per_run_folders: 32,
            total: 2 * 1024 * 1024 * 1024,
            free_tenth: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JournalError {
    #[error("I need space to keep your originals. Free up some room or empty the undo history.")]
    Full,
    #[error("That file is too big for me to change and keep a way back, so I left it alone.")]
    TooBig,
    #[error("That is more changes than I make in one go, so I left the rest as they were.")]
    TooMany,
    /// More new folders than one of the Mac app's runs may make.
    #[error("That is more new folders than I make in one go, so I left the rest as they were.")]
    TooManyFolders,
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Io(String),
    #[error("That change isn't in my records.")]
    Unknown,
    #[error("That was already put back.")]
    AlreadyUndone,
    /// A failure injected by a test at a named step.
    #[error("stopped at {0}")]
    Injected(String),
}

impl From<io::Error> for JournalError {
    fn from(e: io::Error) -> Self {
        JournalError::Io(format!("A file operation didn't work ({e})"))
    }
}

/// How far one entry got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryState {
    Planned,
    Done,
    Failed,
    RolledBack,
}

/// What a file looked like when the run left it, to tell later whether the
/// person changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    pub size: u64,
    pub mtime_ns: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Op {
    Created {
        path: PathBuf,
        #[serde(default)]
        is_dir: bool,
        /// The temporary name a file is written under before it is linked in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tmp: Option<PathBuf>,
    },
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    Trashed {
        path: PathBuf,
        trash: PathBuf,
    },
    Edited {
        path: PathBuf,
        tmp: PathBuf,
        /// The sha256 of the file before; also the name of its blob.
        before: String,
    },
}

impl Op {
    pub fn what(&self) -> ChangeWhat {
        match self {
            Op::Created { .. } => ChangeWhat::Created,
            Op::Moved { .. } => ChangeWhat::Moved,
            Op::Trashed { .. } => ChangeWhat::Trashed,
            Op::Edited { .. } => ChangeWhat::Edited,
        }
    }

    /// Where the thing is after the change.
    fn place(&self) -> &Path {
        match self {
            Op::Created { path, .. } | Op::Edited { path, .. } | Op::Trashed { path, .. } => path,
            Op::Moved { to, .. } => to,
        }
    }

    /// Every path the change names (the journal's own folder excluded).
    fn touched(&self) -> Vec<&Path> {
        match self {
            Op::Created { path, .. } | Op::Edited { path, .. } | Op::Trashed { path, .. } => {
                vec![path]
            }
            Op::Moved { from, to } => vec![from, to],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Uuid,
    pub seq: u32,
    pub at: i64,
    pub op: Op,
    pub label: String,
    pub app: String,
    pub state: EntryState,
    pub line: LineState,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Fingerprint>,
    /// Bytes the journal holds for this entry (a blob or a trashed file).
    #[serde(default)]
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_at: Option<i64>,
    /// What the journal still holds after an undo (a file the undo moved aside).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained: Option<PathBuf>,
}

/// Who a run worked for. Run files written before there were kinds are
/// agent runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// A job in agent mode: its changes get a review card.
    #[default]
    Agent,
    /// Something the person asked for in the Mac app. No review card, no
    /// nudge; it keeps no copies, so its undo is never let go.
    App,
}

impl RunKind {
    fn is_agent(&self) -> bool {
        *self == RunKind::Agent
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunMeta {
    pub run: Uuid,
    /// Left out for agent runs, so their run files read as they always did.
    #[serde(default, skip_serializing_if = "RunKind::is_agent")]
    pub kind: RunKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<Uuid>,
    pub label: String,
    pub started: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    pub review: ReviewStatus,
    /// When the 30-day clock started: accept, or closed as kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<i64>,
    #[serde(default)]
    pub nudged: bool,
    /// Some of the run file could not be read.
    #[serde(default)]
    pub damaged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "e", rename_all = "snake_case")]
enum Rec {
    Run {
        meta: RunMeta,
    },
    Entry {
        entry: Entry,
    },
    State {
        id: Uuid,
        state: EntryState,
        #[serde(default)]
        after: Option<Fingerprint>,
        #[serde(default)]
        size: u64,
    },
    Line {
        id: Uuid,
        line: LineState,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        undone_at: Option<i64>,
        #[serde(default)]
        retained: Option<PathBuf>,
    },
    Review {
        status: ReviewStatus,
        #[serde(default)]
        accepted_at: Option<i64>,
    },
    Nudged,
    Ended {
        at: i64,
    },
    /// An undo is about to put `from` back at `to` without a one-step
    /// rename (a file system that can't). Its `Line` record follows; until
    /// then the next open finishes or rolls it back. Never written where the
    /// one-step rename works, so such run files read as before.
    PutBack {
        id: Uuid,
        from: PathBuf,
        to: PathBuf,
    },
}

struct Run {
    meta: RunMeta,
    entries: Vec<Entry>,
    /// Put-backs written down and not yet finished: entry -> (from, to).
    pending: BTreeMap<Uuid, (PathBuf, PathBuf)>,
}

impl Run {
    fn new(meta: RunMeta) -> Run {
        Run {
            meta,
            entries: vec![],
            pending: BTreeMap::new(),
        }
    }

    fn apply(&mut self, rec: Rec) {
        match rec {
            Rec::Run { meta } => self.meta = meta,
            Rec::PutBack { id, from, to } => {
                self.pending.insert(id, (from, to));
            }
            Rec::Entry { entry } => self.entries.push(entry),
            Rec::State {
                id,
                state,
                after,
                size,
            } => {
                if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                    e.state = state;
                    e.after = after;
                    e.size = size;
                }
            }
            Rec::Line {
                id,
                line,
                reason,
                undone_at,
                retained,
            } => {
                self.pending.remove(&id);
                if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                    e.line = line;
                    e.reason = reason;
                    if undone_at.is_some() {
                        e.undone_at = undone_at;
                    }
                    if retained.is_some() {
                        e.retained = retained;
                    }
                }
            }
            Rec::Review {
                status,
                accepted_at,
            } => {
                self.meta.review = status;
                if accepted_at.is_some() {
                    self.meta.accepted_at = accepted_at;
                }
            }
            Rec::Nudged => self.meta.nudged = true,
            Rec::Ended { at } => self.meta.ended = Some(at),
        }
    }
}

/// The run a change belongs to, carried by the task that makes it.
#[derive(Debug, Clone)]
pub struct RunCtx {
    pub run: Uuid,
    pub job: Option<Uuid>,
    pub label: String,
}

tokio::task_local! {
    /// The run the current task works for. The executor sets it around every
    /// tool it runs, so a tool never has to be told.
    pub static RUN: RunCtx;
}

/// The run of the current task, if it works for one.
pub fn current_run() -> Option<RunCtx> {
    RUN.try_with(|r| r.clone()).ok()
}

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Runs whose originals were let go (30 days after accept).
    pub purged: Vec<Uuid>,
    /// Open reviews that are 14 days old and have not been nudged yet:
    /// (run, job, how many changes).
    pub nudges: Vec<(Uuid, Option<Uuid>, usize)>,
    /// Open reviews closed as kept at day 60.
    pub closed_kept: Vec<Uuid>,
    pub freed_bytes: u64,
}

/// A step a test can stop at. In a debug build the same names can also be
/// asked for with `PIKKO_JOURNAL_FAILPOINT=name[:n]`, which aborts the whole
/// process (a kill) on the n-th time that step is reached.
#[derive(Debug, Clone)]
pub struct Failpoint {
    pub name: String,
    pub nth: u32,
}

struct Inner {
    runs: BTreeMap<Uuid, Run>,
}

type Notify = Arc<dyn Fn(Uuid) + Send + Sync>;
/// Called with the name of each step a change reaches (tests only).
pub type Hook = Arc<dyn Fn(&str) + Send + Sync>;
type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub struct Journal {
    dir: PathBuf,
    home: Option<PathBuf>,
    inner: Mutex<Inner>,
    limits: Limits,
    clock: Clock,
    notify: Mutex<Option<Notify>>,
    failpoint: Mutex<Option<Failpoint>>,
    env_failpoints: Vec<Failpoint>,
    hook: Mutex<Option<Hook>>,
    /// How often each step was reached since the journal was opened.
    hits: Mutex<BTreeMap<String, u32>>,
    /// Notes from the last open (a run file that was set aside).
    pub open_notes: Mutex<Vec<String>>,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(unix)]
fn private_dir(p: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if !p.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(p)?;
    }
    fs::set_permissions(p, fs::Permissions::from_mode(0o700))
}
#[cfg(not(unix))]
fn private_dir(p: &Path) -> io::Result<()> {
    fs::create_dir_all(p)
}

#[cfg(unix)]
fn private_file(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o600));
}
#[cfg(not(unix))]
fn private_file(_p: &Path) {}

fn mtime_ns(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

fn hash_file(p: &Path) -> io::Result<String> {
    let mut f = fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn fingerprint(p: &Path, with_hash: bool) -> io::Result<Fingerprint> {
    let meta = fs::symlink_metadata(p)?;
    Ok(Fingerprint {
        size: if meta.is_file() { meta.len() } else { 0 },
        mtime_ns: mtime_ns(&meta),
        hash: if with_hash && meta.is_file() {
            Some(hash_file(p)?)
        } else {
            None
        },
    })
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Nothing in it but what Finder leaves in every folder it shows.
fn dir_is_empty(p: &Path) -> bool {
    fs::read_dir(p)
        .map(|mut d| d.all(|e| matches!(e, Ok(e) if e.file_name() == ".DS_Store")))
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn rename_excl(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let f = std::ffi::CString::new(from.as_os_str().as_bytes())?;
    let t = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both are valid C strings that outlive the call.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
fn rename_excl(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let f = std::ffi::CString::new(from.as_os_str().as_bytes())?;
    let t = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both are valid C strings that outlive the call.
    let rc = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn rename_excl(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The file system (or the system) can't rename without replacing.
fn unsupported(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(unix)]
    {
        let code = e.raw_os_error();
        // EPERM: older seccomp profiles refuse renameat2 outright. A real
        // permission problem fails the fallback the same way.
        [
            libc::EINVAL,
            libc::ENOSYS,
            libc::ENOTSUP,
            libc::EOPNOTSUPP,
            libc::EPERM,
        ]
        .iter()
        .any(|c| code == Some(*c))
    }
    #[cfg(not(unix))]
    false
}

/// Two names for one file: a no-replace move cut short after the link.
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(x), Ok(y)) => x.is_file() && x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}
#[cfg(not(unix))]
fn same_file(_a: &Path, _b: &Path) -> bool {
    false
}

/// What a moved thing looked like, to tell at undo whether it changed. For
/// a folder in an app run, `hash` sums up what is inside it (names, sizes,
/// modified times), leaving out Finder's `.DS_Store`: the folder's own time
/// changes whenever Finder shows it. `None` there when it couldn't be read.
fn moved_print(p: &Path, kind: RunKind) -> io::Result<Fingerprint> {
    let mut fp = fingerprint(p, false)?;
    if kind == RunKind::App && fs::symlink_metadata(p)?.is_dir() {
        fp.hash = folder_digest(p).ok();
    }
    Ok(fp)
}

fn folder_digest(dir: &Path) -> io::Result<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_name() == ".DS_Store" {
                continue;
            }
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            if meta.is_dir() {
                out.push(format!("d {rel}"));
                walk(base, &path, out)?;
            } else {
                out.push(format!("f {rel} {} {}", meta.len(), mtime_ns(&meta)));
            }
        }
        Ok(())
    }
    let mut lines = Vec::new();
    walk(dir, dir, &mut lines)?;
    lines.sort();
    let mut h = Sha256::new();
    for l in &lines {
        h.update(l.as_bytes());
        h.update(b"\n");
    }
    Ok(hex(&h.finalize()))
}

/// The size of a file, or of everything in a folder.
fn tree_size(p: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(p) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(p)
            .map(|d| d.flatten().map(|e| tree_size(&e.path())).sum())
            .unwrap_or(0)
    } else {
        meta.len()
    }
}

/// `name`, or `name (2)`, `name (3)`... that doesn't exist in `dir`.
pub fn unique_in(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2u32..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !exists(p))
        .expect("an unused name")
}

/// Writes `bytes` to `path` through a temporary name, so a reader (or a
/// crash) sees the old file or the whole new one.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        private_file(&tmp);
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // the field types differ between systems
fn free_bytes(p: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `st` a valid out pointer.
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    (rc == 0).then(|| (st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}
#[cfg(not(unix))]
fn free_bytes(_p: &Path) -> Option<u64> {
    None
}

/// File kinds a rename must never turn a plain file into, or out of.
const RUNNABLE: &[&str] = &[
    "exe", "bat", "cmd", "com", "scr", "msi", "sh", "command", "app", "deb", "rpm", "appimage",
    "jar", "ps1", "vbs", "pkg", "dmg", "desktop",
];

pub fn is_runnable_ext(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| RUNNABLE.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// What a change counts towards in [`Limits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Counted {
    Change,
    Trash,
    Folder,
}

/// What a piece of new content is.
pub enum Content<'a> {
    Folder,
    Text(&'a [u8]),
    CopyOf(&'a Path),
}

/// The result of one change, for the tool to report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub entry: Uuid,
    pub run: Uuid,
    pub path: PathBuf,
}

/// What an undo did to one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoResult {
    pub line: LineState,
    pub reason: String,
}

impl Journal {
    /// Opens (and recovers) the journal in `dir`.
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Journal> {
        let dir = dir.into();
        private_dir(&dir)?;
        for sub in ["runs", "blobs", "trash"] {
            private_dir(&dir.join(sub))?;
        }
        // `name[:n]`, or several joined with commas.
        let env_failpoints = if cfg!(debug_assertions) {
            std::env::var("PIKKO_JOURNAL_FAILPOINT")
                .unwrap_or_default()
                .split(',')
                .filter(|v| !v.is_empty())
                .map(|v| {
                    let (name, nth) = v.split_once(':').unwrap_or((v, "1"));
                    Failpoint {
                        name: name.to_string(),
                        nth: nth.parse().unwrap_or(1),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let j = Journal {
            dir,
            home: None,
            inner: Mutex::new(Inner {
                runs: BTreeMap::new(),
            }),
            limits: Limits::default(),
            clock: Arc::new(unix_now),
            notify: Mutex::new(None),
            failpoint: Mutex::new(None),
            env_failpoints,
            hook: Mutex::new(None),
            hits: Mutex::new(BTreeMap::new()),
            open_notes: Mutex::new(Vec::new()),
        };
        j.load()?;
        Ok(j)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Home-relative folder names in review lines are made against this.
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home.canonicalize().unwrap_or(home));
        self
    }

    /// The home folder this journal was opened for, if it was told.
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// Called (outside any lock) with the run's id whenever its changes or its
    /// review change.
    pub fn on_change(&self, f: Notify) {
        *self.notify.lock().unwrap() = Some(f);
    }

    /// Stops the process (as an error) at the nth time step `name` is reached.
    pub fn set_failpoint(&self, fp: Option<Failpoint>) {
        *self.failpoint.lock().unwrap() = fp;
    }

    /// Calls `hook` with the name of each step a change reaches, before any
    /// failpoint there. Tests use it to change the disk at that moment.
    #[doc(hidden)]
    pub fn set_hook(&self, hook: Option<Hook>) {
        *self.hook.lock().unwrap() = hook;
    }

    fn hook(&self, name: &str) {
        let h = self.hook.lock().unwrap().clone();
        if let Some(h) = h {
            h(name);
        }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn fire(&self, run: Uuid) {
        let f = self.notify.lock().unwrap().clone();
        if let Some(f) = f {
            f(run);
        }
    }

    /// Counts one more time step `name` was reached.
    fn reached(&self, name: &str) -> u32 {
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let c = hits.entry(name.to_string()).or_insert(0);
        *c += 1;
        *c
    }

    /// The environment's failpoints kill the process at their step.
    fn env_kill(&self, name: &str, n: u32) {
        if self
            .env_failpoints
            .iter()
            .any(|f| f.name == name && f.nth == n)
        {
            std::process::abort();
        }
    }

    fn fp(&self, name: &str) -> Result<(), JournalError> {
        self.hook(name);
        let n = self.reached(name);
        if let Some(f) = self.failpoint.lock().unwrap().as_ref()
            && f.name == name
            && f.nth == n
        {
            return Err(JournalError::Injected(name.to_string()));
        }
        self.env_kill(name, n);
        Ok(())
    }

    /// A step inside a file operation: only the environment's failpoints
    /// (a kill) and the hook apply.
    fn kill_point(&self, name: &str) {
        self.hook(name);
        let n = self.reached(name);
        self.env_kill(name, n);
    }

    /// Tests can make the journal act as on a file system that can't rename
    /// without replacing (failpoint `no_rename_excl`, any count).
    fn no_rename_excl(&self) -> bool {
        let named = |f: &Failpoint| f.name == "no_rename_excl";
        self.failpoint.lock().unwrap().as_ref().is_some_and(named)
            || self.env_failpoints.iter().any(named)
    }

    /// Whether the `append_half` failpoint stops this append: `Some(true)`
    /// for a test's (an error), `Some(false)` for the environment's (a kill).
    fn append_fault(&self) -> Option<bool> {
        let n = self.reached("append_half");
        let hit = |f: &Failpoint| f.name == "append_half" && f.nth == n;
        if self.failpoint.lock().unwrap().as_ref().is_some_and(hit) {
            return Some(true);
        }
        self.env_failpoints.iter().any(hit).then_some(false)
    }

    /// Renames `from` to `to` only if nothing is at `to`: the check and the
    /// move are one step, so a file that appears at the last moment is never
    /// replaced (`AlreadyExists`). Where the file system can't do that, see
    /// [`Journal::rename_fallback`].
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        match self.try_rename_excl(from, to) {
            Some(r) => r,
            None => self.rename_fallback(from, to),
        }
    }

    /// The one-step rename, or `None` where the file system can't do it.
    fn try_rename_excl(&self, from: &Path, to: &Path) -> Option<io::Result<()>> {
        if self.no_rename_excl() {
            return None;
        }
        match rename_excl(from, to) {
            Err(e) if unsupported(&e) => None,
            other => Some(other),
        }
    }

    /// Without a one-step rename: a plain file is linked in (a link never
    /// replaces) and its old name removed. Where links can't be made (FAT
    /// and exFAT disks, some network shares) and for a folder, it is renamed
    /// after a last look, which a file appearing in that instant could beat.
    fn rename_fallback(&self, from: &Path, to: &Path) -> io::Result<()> {
        if exists(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if fs::symlink_metadata(from)?.is_file() {
            match fs::hard_link(from, to) {
                Ok(()) => {
                    self.kill_point("after_link");
                    if let Err(e) = fs::remove_file(from) {
                        let _ = fs::remove_file(to);
                        return Err(e);
                    }
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
                Err(_) => {}
            }
        }
        fs::rename(from, to)
    }

    /// Appends one record to a run file and waits for it to be on disk.
    fn append_line(&self, path: &Path, rec: &Rec) -> io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        private_file(path);
        let mut line = serde_json::to_vec(rec).map_err(io::Error::other)?;
        line.push(b'\n');
        let start = f.metadata()?.len();
        let written = (|| -> io::Result<()> {
            if let Some(as_error) = self.append_fault() {
                // A full disk: half the line reaches it.
                f.write_all(&line[..line.len() / 2])?;
                f.sync_all()?;
                if !as_error {
                    std::process::abort();
                }
                return Err(io::Error::new(
                    io::ErrorKind::StorageFull,
                    "stopped at append_half",
                ));
            }
            f.write_all(&line)?;
            f.sync_all()
        })();
        if let Err(e) = written {
            // Never leave part of a line for the next one to join.
            let _ = f.set_len(start);
            let _ = f.sync_all();
            return Err(e);
        }
        Ok(())
    }

    fn run_path(&self, run: Uuid) -> PathBuf {
        self.dir.join("runs").join(format!("{run}.jsonl"))
    }

    fn trash_dir(&self, run: Uuid) -> PathBuf {
        self.dir.join("trash").join(run.to_string())
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        self.dir.join("blobs").join(hash)
    }

    // ------------------------------------------------------------ loading

    fn load(&self) -> io::Result<()> {
        let index = self.dir.join("index.json");
        if let Ok(text) = fs::read_to_string(&index)
            && serde_json::from_str::<Vec<RunMeta>>(&text).is_err()
        {
            let _ = fs::rename(&index, self.dir.join("index.json.bad"));
            self.open_notes
                .lock()
                .unwrap()
                .push("The undo index was damaged, so I rebuilt it from my run records.".into());
        }
        let mut found = BTreeMap::new();
        for entry in fs::read_dir(self.dir.join("runs"))?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some(run) = self.read_run(&path) {
                found.insert(run.meta.run, run);
            }
        }
        self.lock().runs = found;
        self.recover();
        self.write_index();
        Ok(())
    }

    /// Reads one run file. Unreadable lines are skipped; a file with any (but
    /// a torn last line) is copied aside as `.bad` and the run says so.
    fn read_run(&self, path: &Path) -> Option<Run> {
        let bytes = fs::read(path).ok()?;
        let whole = Self::mend_last_line(path, &bytes);
        let text = String::from_utf8_lossy(&bytes[..whole]);
        let lines: Vec<&str> = text.lines().collect();
        let mut run: Option<Run> = None;
        let mut bad = false;
        for (i, l) in lines.iter().enumerate() {
            if l.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Rec>(l) {
                Ok(Rec::Run { meta }) => match run.as_mut() {
                    Some(r) => r.meta = meta,
                    None => run = Some(Run::new(meta)),
                },
                Ok(rec) => {
                    if let Some(r) = run.as_mut() {
                        r.apply(rec);
                    }
                }
                // A write cut short by a crash is only ever the last line.
                Err(_) if i + 1 == lines.len() && !text.ends_with('\n') => {}
                Err(_) => bad = true,
            }
        }
        if bad {
            let mut aside = path.as_os_str().to_owned();
            aside.push(".bad");
            let _ = fs::copy(path, PathBuf::from(aside));
            self.open_notes
                .lock()
                .unwrap()
                .push("I couldn't read some of what I did. I kept the part I could read.".into());
        }
        let mut run = run?;
        if bad {
            run.meta.damaged = true;
        }
        Some(run)
    }

    /// A crash or a full disk can leave the last line of a run file half
    /// written. A complete record only lacks its line end, which is added;
    /// anything else is cut off, so the next record starts on a line of its
    /// own. Returns how many of `bytes` are whole lines.
    fn mend_last_line(path: &Path, bytes: &[u8]) -> usize {
        if bytes.is_empty() || bytes.ends_with(b"\n") {
            return bytes.len();
        }
        let cut = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let Ok(mut f) = fs::OpenOptions::new().append(true).open(path) else {
            return cut;
        };
        if serde_json::from_slice::<Rec>(&bytes[cut..]).is_ok() {
            if f.write_all(b"\n").and_then(|()| f.sync_all()).is_ok() {
                return bytes.len();
            }
            return cut;
        }
        let _ = f.set_len(cut as u64);
        let _ = f.sync_all();
        cut
    }

    fn write_index(&self) {
        let metas: Vec<RunMeta> = self.lock().runs.values().map(|r| r.meta.clone()).collect();
        if let Ok(bytes) = serde_json::to_vec_pretty(&metas) {
            let _ = write_atomic(&self.dir.join("index.json"), &bytes);
        }
    }

    // ----------------------------------------------------------- recovery

    /// Finishes or rolls back every entry a crash left `planned`: after this
    /// each file is fully changed or not changed at all.
    fn recover(&self) {
        let mut guard = self.lock();
        let ids: Vec<(Uuid, Uuid)> = guard
            .runs
            .values()
            .flat_map(|r| {
                r.entries
                    .iter()
                    .filter(|e| e.state == EntryState::Planned)
                    .map(|e| (r.meta.run, e.id))
            })
            .collect();
        for (run, id) in ids {
            let Some(entry) = guard
                .runs
                .get(&run)
                .and_then(|r| r.entries.iter().find(|e| e.id == id))
                .cloned()
            else {
                continue;
            };
            let kind = guard
                .runs
                .get(&run)
                .map(|r| r.meta.kind)
                .unwrap_or_default();
            let (state, after, size) = self.reconcile(&entry, kind);
            let rec = Rec::State {
                id,
                state,
                after,
                size,
            };
            let _ = self.append_line(&self.run_path(run), &rec);
            if let Some(r) = guard.runs.get_mut(&run) {
                r.apply(rec);
            }
        }
        // Put-backs a crash cut short: two names for one file lose the new
        // one; one that got there is recorded as put back.
        let pending: Vec<(Uuid, Uuid, PathBuf, PathBuf)> = guard
            .runs
            .values()
            .flat_map(|r| {
                r.pending
                    .iter()
                    .map(|(id, (from, to))| (r.meta.run, *id, from.clone(), to.clone()))
            })
            .collect();
        for (run, id, from, to) in pending {
            let Some(e) = guard
                .runs
                .get(&run)
                .and_then(|r| r.entries.iter().find(|e| e.id == id))
                .cloned()
            else {
                continue;
            };
            let rec = if same_file(&from, &to) {
                let _ = fs::remove_file(&to);
                None
            } else if exists(&to) && !exists(&from) {
                Some(Rec::Line {
                    id,
                    line: LineState::Undone,
                    reason: "Put back.".into(),
                    undone_at: Some(self.now()),
                    retained: None,
                })
            } else {
                None
            };
            let rec = rec.unwrap_or(Rec::Line {
                id,
                line: e.line,
                reason: e.reason.clone(),
                undone_at: None,
                retained: None,
            });
            let _ = self.append_line(&self.run_path(run), &rec);
            if let Some(r) = guard.runs.get_mut(&run) {
                r.apply(rec);
            }
        }
    }

    /// Looks at the disk and decides how a half-done entry ended.
    fn reconcile(&self, e: &Entry, kind: RunKind) -> (EntryState, Option<Fingerprint>, u64) {
        match &e.op {
            Op::Created { path, is_dir, tmp } => {
                if let Some(t) = tmp {
                    // The final name is linked in only after the data is safe.
                    if exists(path) && exists(t) {
                        let _ = fs::remove_file(t);
                    } else if exists(t) {
                        let _ = fs::remove_file(t);
                        return (EntryState::RolledBack, None, 0);
                    }
                }
                if exists(path) {
                    (EntryState::Done, fingerprint(path, !*is_dir).ok(), 0)
                } else {
                    (EntryState::RolledBack, None, 0)
                }
            }
            Op::Moved { from, to } => {
                if exists(to) && !exists(from) {
                    (EntryState::Done, moved_print(to, kind).ok(), 0)
                } else {
                    // Linked in, and the old name not yet removed.
                    if same_file(from, to) {
                        let _ = fs::remove_file(to);
                    }
                    (EntryState::RolledBack, None, 0)
                }
            }
            Op::Trashed { path, trash } => {
                if exists(trash) && !exists(path) {
                    (EntryState::Done, None, tree_size(trash))
                } else {
                    // A copy that was not followed by the removal: drop the copy.
                    if exists(trash) && exists(path) {
                        let _ = fs::remove_dir_all(trash).or_else(|_| fs::remove_file(trash));
                    }
                    (EntryState::RolledBack, None, 0)
                }
            }
            Op::Edited { path, tmp, before } => {
                let _ = fs::remove_file(tmp);
                let current = hash_file(path).ok();
                if current.as_deref() == Some(before.as_str()) {
                    (EntryState::RolledBack, None, 0)
                } else if self.blob_path(before).exists() {
                    (
                        EntryState::Done,
                        fingerprint(path, true).ok(),
                        fs::metadata(self.blob_path(before))
                            .map(|m| m.len())
                            .unwrap_or(0),
                    )
                } else {
                    // Changed, and no copy to go back to: say so rather than guess.
                    (EntryState::Failed, None, 0)
                }
            }
        }
    }

    // ------------------------------------------------------------ writing

    fn append(&self, inner: &mut Inner, run: Uuid, rec: Rec) -> Result<(), JournalError> {
        self.append_line(&self.run_path(run), &rec)?;
        if let Some(r) = inner.runs.get_mut(&run) {
            r.apply(rec);
        }
        Ok(())
    }

    /// Starts a run's record (or finds it). A run the person already
    /// answered cannot be added to.
    fn ensure_run(&self, inner: &mut Inner, ctx: &RunCtx) -> Result<(), JournalError> {
        if inner.runs.contains_key(&ctx.run) {
            return Ok(());
        }
        self.start_run(inner, ctx, RunKind::Agent)
    }

    fn start_run(
        &self,
        inner: &mut Inner,
        ctx: &RunCtx,
        kind: RunKind,
    ) -> Result<(), JournalError> {
        let meta = RunMeta {
            run: ctx.run,
            kind,
            job: ctx.job,
            label: ctx.label.clone(),
            started: self.now(),
            ended: None,
            review: ReviewStatus::Open,
            accepted_at: None,
            nudged: false,
            damaged: false,
        };
        private_dir(&self.trash_dir(ctx.run)).ok();
        let rec = Rec::Run { meta: meta.clone() };
        self.append_line(&self.run_path(ctx.run), &rec)?;
        inner.runs.insert(ctx.run, Run::new(meta));
        Ok(())
    }

    /// Starts a run for something the person asked for in the Mac app. Its
    /// changes are made with the returned context, like an agent run's.
    pub fn begin_app_run(&self, label: &str) -> Result<RunCtx, JournalError> {
        let ctx = RunCtx {
            run: Uuid::new_v4(),
            job: None,
            label: label.to_string(),
        };
        {
            let mut g = self.lock();
            self.start_run(&mut g, &ctx, RunKind::App)?;
        }
        self.write_index();
        Ok(ctx)
    }

    /// Bytes held by one entry (a blob once per hash, a trashed file, a file
    /// an undo moved aside).
    fn held(e: &Entry) -> u64 {
        match e.line {
            LineState::Undone => {
                if e.retained.is_some() {
                    tree_size_opt(&e.retained)
                } else {
                    0
                }
            }
            _ if e.state == EntryState::Done => e.size,
            _ => 0,
        }
    }

    fn run_bytes(r: &Run) -> u64 {
        r.entries.iter().map(Self::held).sum()
    }

    fn total_bytes(inner: &Inner) -> u64 {
        inner.runs.values().map(Self::run_bytes).sum()
    }

    /// Room for `need` more bytes in this run and in the journal.
    fn room(&self, inner: &Inner, run: Uuid, need: u64) -> Result<(), JournalError> {
        let used_run = inner.runs.get(&run).map(Self::run_bytes).unwrap_or(0);
        if used_run + need > self.limits.per_run {
            return Err(JournalError::Full);
        }
        let mut cap = self.limits.total;
        if self.limits.free_tenth
            && let Some(free) = free_bytes(&self.dir)
        {
            cap = cap.min((free + Self::total_bytes(inner)) / 10);
        }
        if Self::total_bytes(inner) + need > cap {
            return Err(JournalError::Full);
        }
        Ok(())
    }

    /// Whether the run may make one more change of this kind. Changes other
    /// than new folders count towards `per_run_entries`, trashing also
    /// towards `per_run_trashed`. New folders: in an app run up to
    /// `per_run_folders`; in an agent run they share one count with the
    /// changes, up to `per_run_entries + per_run_folders`.
    fn check_count(&self, inner: &Inner, run: Uuid, kind: Counted) -> Result<(), JournalError> {
        let Some(r) = inner.runs.get(&run) else {
            return Ok(());
        };
        let folders = r
            .entries
            .iter()
            .filter(|e| matches!(e.op, Op::Created { is_dir: true, .. }))
            .count();
        let others = r.entries.len() - folders;
        if r.meta.kind == RunKind::App {
            // The Mac app: up to 300 changes, and 32 new folders besides.
            if kind == Counted::Folder && folders >= self.limits.per_run_folders {
                return Err(JournalError::TooManyFolders);
            }
        } else if r.entries.len() >= self.limits.per_run_entries + self.limits.per_run_folders {
            // Agent runs: folders share the count with the changes, as
            // before, and 300 changes still fit beside some folders.
            return Err(JournalError::TooMany);
        }
        if kind != Counted::Folder && others >= self.limits.per_run_entries {
            return Err(JournalError::TooMany);
        }
        let trashed = r
            .entries
            .iter()
            .filter(|e| matches!(e.op, Op::Trashed { .. }))
            .count();
        if kind == Counted::Trash && trashed >= self.limits.per_run_trashed {
            return Err(JournalError::TooMany);
        }
        Ok(())
    }

    fn plan_entry(
        &self,
        inner: &mut Inner,
        ctx: &RunCtx,
        op: Op,
        label: &str,
    ) -> Result<Uuid, JournalError> {
        let seq = inner
            .runs
            .get(&ctx.run)
            .map(|r| r.entries.len() as u32)
            .unwrap_or(0);
        let id = Uuid::new_v4();
        let entry = Entry {
            id,
            seq,
            at: self.now(),
            op,
            label: label.to_string(),
            app: "Files".into(),
            state: EntryState::Planned,
            line: LineState::Kept,
            reason: String::new(),
            after: None,
            size: 0,
            undone_at: None,
            retained: None,
        };
        self.append(inner, ctx.run, Rec::Entry { entry })?;
        Ok(id)
    }

    fn finish_entry(
        &self,
        inner: &mut Inner,
        run: Uuid,
        id: Uuid,
        state: EntryState,
        after: Option<Fingerprint>,
        size: u64,
    ) -> Result<(), JournalError> {
        self.append(
            inner,
            run,
            Rec::State {
                id,
                state,
                after,
                size,
            },
        )
    }

    fn guard_path(&self, p: &Path) -> Result<(), JournalError> {
        let plain = p.is_absolute()
            && !p
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir));
        if !plain {
            return Err(JournalError::Refused(
                "I won't touch a path that looks unsafe.".into(),
            ));
        }
        if p.starts_with(&self.dir) {
            return Err(JournalError::Refused(
                "That is where I keep your originals, so I won't touch it.".into(),
            ));
        }
        Ok(())
    }

    /// Makes a new file or folder `name` in `folder`. It never overwrites: a
    /// taken name gets a number.
    pub fn create(
        &self,
        ctx: &RunCtx,
        folder: &Path,
        name: &str,
        content: Content<'_>,
    ) -> Result<Made, JournalError> {
        self.guard_path(folder)?;
        let made = {
            let mut g = self.lock();
            self.ensure_run(&mut g, ctx)?;
            let is_dir = matches!(content, Content::Folder);
            let counted = if is_dir {
                Counted::Folder
            } else {
                Counted::Change
            };
            self.check_count(&g, ctx.run, counted)?;
            if !fs::symlink_metadata(folder)?.is_dir() {
                return Err(JournalError::Refused("That folder isn't there.".into()));
            }
            let path = unique_in(folder, name);
            let tmp =
                (!is_dir).then(|| folder.join(format!(".pikko-{}.tmp", Uuid::new_v4().simple())));
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let id = self.plan_entry(
                &mut g,
                ctx,
                Op::Created {
                    path: path.clone(),
                    is_dir,
                    tmp: tmp.clone(),
                },
                &label,
            )?;
            let result = (|| -> Result<Fingerprint, JournalError> {
                self.fp("after_plan")?;
                match (&content, &tmp) {
                    (Content::Folder, _) => fs::create_dir(&path)?,
                    (Content::Text(bytes), Some(t)) => {
                        let mut f = fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(t)?;
                        f.write_all(bytes)?;
                        f.sync_all()?;
                    }
                    (Content::CopyOf(src), Some(t)) => {
                        let meta = fs::symlink_metadata(src)?;
                        if !meta.is_file() {
                            return Err(JournalError::Refused(
                                "I can only copy a plain file.".into(),
                            ));
                        }
                        if meta.len() > self.limits.per_file {
                            return Err(JournalError::TooBig);
                        }
                        fs::copy(src, t)?;
                        fs::File::open(t)?.sync_all()?;
                    }
                    _ => {}
                }
                self.fp("before_link")?;
                if let Some(t) = &tmp {
                    // A hard link never replaces what is there.
                    match fs::hard_link(t, &path) {
                        Ok(()) => {
                            fs::remove_file(t)?;
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                            let _ = fs::remove_file(t);
                            return Err(JournalError::Refused("That name was just taken.".into()));
                        }
                        Err(_) => {
                            if exists(&path) {
                                let _ = fs::remove_file(t);
                                return Err(JournalError::Refused(
                                    "That name was just taken.".into(),
                                ));
                            }
                            fs::rename(t, &path)?;
                        }
                    }
                }
                self.fp("after_apply")?;
                Ok(fingerprint(&path, !is_dir)?)
            })();
            match result {
                Ok(fp) => {
                    self.finish_entry(&mut g, ctx.run, id, EntryState::Done, Some(fp), 0)?;
                    Made {
                        entry: id,
                        run: ctx.run,
                        path,
                    }
                }
                Err(JournalError::Injected(s)) => return Err(JournalError::Injected(s)),
                Err(e) => {
                    if let Some(t) = &tmp {
                        let _ = fs::remove_file(t);
                    }
                    self.finish_entry(&mut g, ctx.run, id, EntryState::Failed, None, 0)?;
                    return Err(e);
                }
            }
        };
        self.fire(ctx.run);
        Ok(made)
    }

    /// Moves `from` into `to_folder`, or, with `new_name`, renames it there.
    pub fn relocate(
        &self,
        ctx: &RunCtx,
        from: &Path,
        to_folder: &Path,
        new_name: Option<&str>,
    ) -> Result<Made, JournalError> {
        self.guard_path(from)?;
        self.guard_path(to_folder)?;
        let made = {
            let mut g = self.lock();
            self.ensure_run(&mut g, ctx)?;
            self.check_count(&g, ctx.run, Counted::Change)?;
            let meta = fs::symlink_metadata(from)
                .map_err(|_| JournalError::Refused("I couldn't find that file.".into()))?;
            if meta.file_type().is_symlink() {
                return Err(JournalError::Refused("I won't move a link.".into()));
            }
            if !fs::symlink_metadata(to_folder)?.is_dir() {
                return Err(JournalError::Refused("That folder isn't there.".into()));
            }
            let name = match new_name {
                Some(n) => n.to_string(),
                None => from
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            };
            if from.parent() == Some(to_folder)
                && from.file_name().map(|n| n.to_string_lossy()) == Some(name.as_str().into())
            {
                return Err(JournalError::Refused("It's already there.".into()));
            }
            if meta.is_dir() && to_folder.starts_with(from) {
                return Err(JournalError::Refused(
                    "A folder can't go inside itself.".into(),
                ));
            }
            // A name taken between the choice and the move is never
            // replaced: that try is rolled back and the next number tried.
            let kind = g
                .runs
                .get(&ctx.run)
                .map(|r| r.meta.kind)
                .unwrap_or_default();
            let mut tries = 0;
            loop {
                let to = unique_in(to_folder, &name);
                let label = to
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let id = self.plan_entry(
                    &mut g,
                    ctx,
                    Op::Moved {
                        from: from.to_path_buf(),
                        to: to.clone(),
                    },
                    &label,
                )?;
                let result = (|| -> Result<Option<Fingerprint>, JournalError> {
                    self.fp("after_plan")?;
                    match self.rename_no_replace(from, &to) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
                        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                            return Err(JournalError::Refused(
                                "I can only move things within one disk for now.".into(),
                            ));
                        }
                        Err(e) => return Err(e.into()),
                    }
                    self.fp("after_apply")?;
                    Ok(Some(moved_print(&to, kind)?))
                })();
                match result {
                    Ok(Some(fp)) => {
                        self.finish_entry(&mut g, ctx.run, id, EntryState::Done, Some(fp), 0)?;
                        break Made {
                            entry: id,
                            run: ctx.run,
                            path: to,
                        };
                    }
                    Ok(None) if tries < MOVE_TRIES => {
                        self.finish_entry(&mut g, ctx.run, id, EntryState::RolledBack, None, 0)?;
                        tries += 1;
                    }
                    Ok(None) => {
                        self.finish_entry(&mut g, ctx.run, id, EntryState::RolledBack, None, 0)?;
                        return Err(JournalError::Refused("That name was just taken.".into()));
                    }
                    Err(JournalError::Injected(s)) => return Err(JournalError::Injected(s)),
                    Err(e) => {
                        self.finish_entry(&mut g, ctx.run, id, EntryState::Failed, None, 0)?;
                        return Err(e);
                    }
                }
            }
        };
        self.fire(ctx.run);
        Ok(made)
    }

    /// Moves `path` into this run's trash. Never deletes.
    pub fn trash(&self, ctx: &RunCtx, path: &Path) -> Result<Made, JournalError> {
        self.guard_path(path)?;
        let made = {
            let mut g = self.lock();
            self.ensure_run(&mut g, ctx)?;
            self.check_count(&g, ctx.run, Counted::Trash)?;
            let meta = fs::symlink_metadata(path)
                .map_err(|_| JournalError::Refused("I couldn't find that file.".into()))?;
            if meta.file_type().is_symlink() {
                return Err(JournalError::Refused("I won't move a link.".into()));
            }
            let size = tree_size(path);
            self.room(&g, ctx.run, size)?;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let seq = g.runs.get(&ctx.run).map(|r| r.entries.len()).unwrap_or(0);
            let trash = self.trash_dir(ctx.run).join(seq.to_string()).join(&name);
            let id = self.plan_entry(
                &mut g,
                ctx,
                Op::Trashed {
                    path: path.to_path_buf(),
                    trash: trash.clone(),
                },
                &name,
            )?;
            let result = (|| -> Result<(), JournalError> {
                self.fp("after_plan")?;
                if let Some(p) = trash.parent() {
                    private_dir(p)?;
                }
                crate::undo::move_path(path, &trash)
                    .map_err(|e| JournalError::Io(e.to_string()))?;
                self.fp("after_apply")?;
                Ok(())
            })();
            match result {
                Ok(()) => {
                    self.finish_entry(&mut g, ctx.run, id, EntryState::Done, None, size)?;
                    Made {
                        entry: id,
                        run: ctx.run,
                        path: path.to_path_buf(),
                    }
                }
                Err(JournalError::Injected(s)) => return Err(JournalError::Injected(s)),
                Err(e) => {
                    self.finish_entry(&mut g, ctx.run, id, EntryState::Failed, None, 0)?;
                    return Err(e);
                }
            }
        };
        self.fire(ctx.run);
        Ok(made)
    }

    /// Replaces the contents of a file, keeping the old bytes as a blob.
    /// (Used by the Office tools in a later step; here for the journal's own
    /// tests and so the kind is complete.)
    pub fn edit(&self, ctx: &RunCtx, path: &Path, new_bytes: &[u8]) -> Result<Made, JournalError> {
        self.guard_path(path)?;
        let made = {
            let mut g = self.lock();
            self.ensure_run(&mut g, ctx)?;
            self.check_count(&g, ctx.run, Counted::Change)?;
            let meta = fs::symlink_metadata(path)
                .map_err(|_| JournalError::Refused("I couldn't find that file.".into()))?;
            if !meta.is_file() {
                return Err(JournalError::Refused(
                    "I can only change a plain file.".into(),
                ));
            }
            if meta.len() > self.limits.per_file {
                return Err(JournalError::TooBig);
            }
            let before = hash_file(path)?;
            // The same bytes are stored once, however many runs change them.
            let blob = self.blob_path(&before);
            let new_blob = !blob.exists();
            if new_blob {
                self.room(&g, ctx.run, meta.len())?;
            }
            let tmp = path.with_file_name(format!(".pikko-{}.tmp", Uuid::new_v4().simple()));
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let id = self.plan_entry(
                &mut g,
                ctx,
                Op::Edited {
                    path: path.to_path_buf(),
                    tmp: tmp.clone(),
                    before: before.clone(),
                },
                &label,
            )?;
            let result = (|| -> Result<Fingerprint, JournalError> {
                self.fp("after_plan")?;
                if new_blob {
                    let part = blob.with_extension("part");
                    fs::copy(path, &part)?;
                    private_file(&part);
                    fs::File::open(&part)?.sync_all()?;
                    fs::rename(&part, &blob)?;
                }
                self.fp("after_blob")?;
                {
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&tmp)?;
                    f.write_all(new_bytes)?;
                    f.sync_all()?;
                }
                let _ = fs::set_permissions(&tmp, meta.permissions());
                self.fp("before_rename")?;
                fs::rename(&tmp, path)?;
                self.fp("after_apply")?;
                Ok(fingerprint(path, true)?)
            })();
            match result {
                Ok(fp) => {
                    self.finish_entry(&mut g, ctx.run, id, EntryState::Done, Some(fp), meta.len())?;
                    Made {
                        entry: id,
                        run: ctx.run,
                        path: path.to_path_buf(),
                    }
                }
                Err(JournalError::Injected(s)) => return Err(JournalError::Injected(s)),
                Err(e) => {
                    let _ = fs::remove_file(&tmp);
                    self.finish_entry(&mut g, ctx.run, id, EntryState::Failed, None, 0)?;
                    return Err(e);
                }
            }
        };
        self.fire(ctx.run);
        Ok(made)
    }

    // -------------------------------------------------------------- undo

    /// The later, still-kept changes that touch what this one left, newest
    /// first. Putting this one back first would break them.
    fn dependents(r: &Run, idx: usize) -> Vec<usize> {
        let place = r.entries[idx].op.place().to_path_buf();
        let mut out = Vec::new();
        let mut places = vec![place];
        for (i, e) in r.entries.iter().enumerate().skip(idx + 1) {
            if e.state != EntryState::Done || e.line != LineState::Kept {
                continue;
            }
            let touches =
                e.op.touched()
                    .iter()
                    .any(|p| places.iter().any(|q| p.starts_with(q)));
            if touches {
                places.push(e.op.place().to_path_buf());
                if let Op::Moved { from, .. } = &e.op {
                    places.push(from.clone());
                }
                out.push(i);
            }
        }
        out.reverse();
        out
    }

    fn undo_dir(&self, run: Uuid, seq: u32, tag: &str) -> PathBuf {
        self.trash_dir(run).join(format!("{seq}-{tag}"))
    }

    /// Puts one entry back. `choice` settles a conflict.
    fn undo_entry(
        &self,
        inner: &mut Inner,
        run: Uuid,
        idx: usize,
        choice: Option<ConflictChoice>,
    ) -> Result<UndoResult, JournalError> {
        let e = inner
            .runs
            .get(&run)
            .and_then(|r| r.entries.get(idx))
            .cloned()
            .ok_or(JournalError::Unknown)?;
        if e.line == LineState::Undone {
            return Err(JournalError::AlreadyUndone);
        }
        if e.state != EntryState::Done {
            return Ok(UndoResult {
                line: LineState::FailedToUndo,
                reason: "That change never finished, so there is nothing to put back.".into(),
            });
        }
        let kind = inner
            .runs
            .get(&run)
            .map(|r| r.meta.kind)
            .unwrap_or_default();
        let outcome = self.undo_op(inner, &e, run, kind, choice);
        let (line, reason, retained) = match outcome {
            Ok((line, reason, retained)) => (line, reason, retained),
            Err(JournalError::Injected(s)) => return Err(JournalError::Injected(s)),
            Err(err) => (LineState::FailedToUndo, err.to_string(), None),
        };
        let undone_at = (line == LineState::Undone).then(|| self.now());
        self.append(
            inner,
            run,
            Rec::Line {
                id: e.id,
                line,
                reason: reason.clone(),
                undone_at,
                retained,
            },
        )?;
        Ok(UndoResult { line, reason })
    }

    #[allow(clippy::type_complexity)]
    fn undo_op(
        &self,
        inner: &mut Inner,
        e: &Entry,
        run: Uuid,
        kind: RunKind,
        choice: Option<ConflictChoice>,
    ) -> Result<(LineState, String, Option<PathBuf>), JournalError> {
        let gone = || {
            Ok((
                LineState::FailedToUndo,
                "It's not there any more.".to_string(),
                None,
            ))
        };
        let conflict = || {
            Ok((
                LineState::Conflict,
                "You changed this after I did.".to_string(),
                None,
            ))
        };
        let kept = || Ok((LineState::Kept, "You kept your version.".to_string(), None));
        let changed = |p: &Path, is_dir: bool| -> bool {
            if is_dir {
                return !dir_is_empty(p);
            }
            match (&e.after, fingerprint(p, true)) {
                (Some(a), Ok(now)) => a.hash != now.hash || a.size != now.size,
                _ => true,
            }
        };
        match &e.op {
            Op::Created { path, is_dir, .. } => {
                if !exists(path) {
                    return gone();
                }
                if changed(path, *is_dir) {
                    match choice {
                        None => return conflict(),
                        Some(ConflictChoice::KeepMine) => return kept(),
                        Some(ConflictChoice::PutOriginalBack) => {}
                    }
                }
                let name = path.file_name().unwrap_or_default();
                let dest = self.undo_dir(run, e.seq, "undo").join(name);
                crate::undo::move_path(path, &dest).map_err(|e| JournalError::Io(e.to_string()))?;
                Ok((LineState::Undone, "Put back.".into(), Some(dest)))
            }
            Op::Moved { from, to } => {
                if !exists(to) {
                    return gone();
                }
                // The Mac app leaves a file the person saved since (or one
                // still being saved). Agent runs keep their review's rule.
                if kind == RunKind::App {
                    let same = match (&e.after, fs::symlink_metadata(to)) {
                        // A folder: what is inside, not its own time.
                        (Some(a), Ok(m)) if m.is_dir() => {
                            a.hash.is_some() && folder_digest(to).ok() == a.hash
                        }
                        (Some(a), Ok(m)) => a.size == m.len() && a.mtime_ns == mtime_ns(&m),
                        _ => false,
                    };
                    if !same {
                        match choice {
                            None => return conflict(),
                            Some(ConflictChoice::KeepMine) => return kept(),
                            Some(ConflictChoice::PutOriginalBack) => {}
                        }
                    }
                }
                let name = from
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let dir = from.parent().unwrap_or(Path::new("/"));
                fs::create_dir_all(dir)?;
                let dest = self.put_back(inner, run, e.id, to, dir, &name, false)?;
                let note = if dest == *from {
                    "Put back.".to_string()
                } else {
                    "Something is already at the old place, so I put it beside that.".to_string()
                };
                Ok((LineState::Undone, note, None))
            }
            Op::Trashed { path, trash } => {
                if !exists(trash) {
                    return gone();
                }
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let dir = path.parent().unwrap_or(Path::new("/"));
                fs::create_dir_all(dir)?;
                let dest = self.put_back(inner, run, e.id, trash, dir, &name, true)?;
                let note = if dest == *path {
                    "Put back.".to_string()
                } else {
                    "Something is already at the old place, so I put it beside that.".to_string()
                };
                Ok((LineState::Undone, note, None))
            }
            Op::Edited { path, before, .. } => {
                let blob = self.blob_path(before);
                if !blob.exists() {
                    return Ok((
                        LineState::FailedToUndo,
                        "The original isn't kept any more.".into(),
                        None,
                    ));
                }
                let mut retained = None;
                if exists(path) {
                    if changed(path, false) {
                        match choice {
                            None => return conflict(),
                            Some(ConflictChoice::KeepMine) => return kept(),
                            Some(ConflictChoice::PutOriginalBack) => {
                                let name = path.file_name().unwrap_or_default();
                                let mine = self.undo_dir(run, e.seq, "mine").join(name);
                                if let Some(p) = mine.parent() {
                                    private_dir(p)?;
                                }
                                fs::copy(path, &mine)?;
                                retained = Some(mine);
                            }
                        }
                    }
                } else {
                    // Gone: the original returns beside where it was.
                }
                let tmp = path.with_file_name(format!(".pikko-{}.tmp", Uuid::new_v4().simple()));
                fs::copy(&blob, &tmp)?;
                fs::File::open(&tmp)?.sync_all()?;
                fs::rename(&tmp, path)?;
                Ok((LineState::Undone, "Put back.".into(), retained))
            }
        }
    }

    /// Moves `what` back into `dir` as `name`, or `name (2)`... when that is
    /// taken, never replacing a file that appears at the last moment.
    /// `may_copy`: what the journal kept may be on another disk, and is then
    /// copied as before.
    /// Without a one-step rename the put-back is written down first, so a
    /// crash between its link and unlink is settled at the next open.
    #[allow(clippy::too_many_arguments)]
    fn put_back(
        &self,
        inner: &mut Inner,
        run: Uuid,
        id: Uuid,
        what: &Path,
        dir: &Path,
        name: &str,
        may_copy: bool,
    ) -> Result<PathBuf, JournalError> {
        let mut tries = 0;
        loop {
            let dest = unique_in(dir, name);
            self.hook("before_put_back");
            let moved = match self.try_rename_excl(what, &dest) {
                Some(r) => r,
                None => {
                    let rec = Rec::PutBack {
                        id,
                        from: what.to_path_buf(),
                        to: dest.clone(),
                    };
                    self.append(inner, run, rec)?;
                    self.rename_fallback(what, &dest)
                }
            };
            match moved {
                Ok(()) => return Ok(dest),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < MOVE_TRIES => {
                    tries += 1;
                }
                Err(e) if may_copy && e.kind() == io::ErrorKind::CrossesDevices => {
                    crate::undo::move_path(what, &dest)
                        .map_err(|e| JournalError::Io(e.to_string()))?;
                    return Ok(dest);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn entry_index(inner: &Inner, run: Uuid, line: Uuid) -> Result<usize, JournalError> {
        inner
            .runs
            .get(&run)
            .and_then(|r| r.entries.iter().position(|e| e.id == line))
            .ok_or(JournalError::Unknown)
    }

    /// How many later changes putting this line back would also put back.
    pub fn undo_also(&self, run: Uuid, line: Uuid) -> Result<u32, JournalError> {
        let g = self.lock();
        let idx = Self::entry_index(&g, run, line)?;
        let r = g.runs.get(&run).ok_or(JournalError::Unknown)?;
        Ok(Self::dependents(r, idx).len() as u32)
    }

    /// Puts one line back. Later changes to the same place are put back first
    /// (newest first) when `with_dependents` is true; otherwise a line that
    /// has some is refused so the caller can ask.
    pub fn undo_line(
        &self,
        run: Uuid,
        line: Uuid,
        with_dependents: bool,
        choice: Option<ConflictChoice>,
    ) -> Result<UndoResult, JournalError> {
        let result = {
            let mut g = self.lock();
            let idx = Self::entry_index(&g, run, line)?;
            let deps = Self::dependents(g.runs.get(&run).ok_or(JournalError::Unknown)?, idx);
            if !deps.is_empty() && !with_dependents {
                return Err(JournalError::Refused(format!(
                    "This also puts back {} later change{} to the same place.",
                    deps.len(),
                    if deps.len() == 1 { "" } else { "s" }
                )));
            }
            for d in deps {
                let r = self.undo_entry(&mut g, run, d, None)?;
                if r.line != LineState::Undone {
                    return Ok(UndoResult {
                        line: LineState::FailedToUndo,
                        reason: "A later change to the same place couldn't be put back first."
                            .into(),
                    });
                }
            }
            let r = self.undo_entry(&mut g, run, idx, choice);
            self.fp("after_undo")?;
            r?
        };
        self.fire(run);
        Ok(result)
    }

    /// Puts back every line that can be, newest first, then closes the card
    /// as all or partly undone (it stays open when nothing could be put back).
    pub fn undo_all(&self, run: Uuid) -> Result<Vec<(Uuid, UndoResult)>, JournalError> {
        let out = {
            let mut g = self.lock();
            let n = g.runs.get(&run).ok_or(JournalError::Unknown)?.entries.len();
            let mut out = Vec::new();
            for idx in (0..n).rev() {
                let (id, eligible) = {
                    let e = &g.runs[&run].entries[idx];
                    (
                        e.id,
                        e.state == EntryState::Done
                            && matches!(
                                e.line,
                                LineState::Kept | LineState::Conflict | LineState::FailedToUndo
                            ),
                    )
                };
                if !eligible {
                    continue;
                }
                let r = self.undo_entry(&mut g, run, idx, None)?;
                self.fp("after_undo")?;
                out.push((id, r));
            }
            let r = &g.runs[&run];
            let done: Vec<&Entry> = r
                .entries
                .iter()
                .filter(|e| e.state == EntryState::Done)
                .collect();
            let undone = done.iter().filter(|e| e.line == LineState::Undone).count();
            // A card the person already answered keeps how they answered it.
            if undone > 0 && r.meta.review == ReviewStatus::Open {
                let status = if undone == done.len() {
                    ReviewStatus::AllUndone
                } else {
                    ReviewStatus::PartlyUndone
                };
                let at = self.now();
                self.append(
                    &mut g,
                    run,
                    Rec::Review {
                        status,
                        accepted_at: Some(at),
                    },
                )?;
            }
            out
        };
        self.fire(run);
        Ok(out)
    }

    /// Accepts the run: the card closes and the 30-day clock starts.
    pub fn accept(&self, run: Uuid) -> Result<(), JournalError> {
        {
            let mut g = self.lock();
            let r = g.runs.get(&run).ok_or(JournalError::Unknown)?;
            if r.meta.review != ReviewStatus::Open {
                return Ok(());
            }
            let at = self.now();
            self.append(
                &mut g,
                run,
                Rec::Review {
                    status: ReviewStatus::Accepted,
                    accepted_at: Some(at),
                },
            )?;
        }
        self.fire(run);
        Ok(())
    }

    /// Marks the run as finished (its card is complete).
    pub fn end_run(&self, run: Uuid) {
        {
            let mut g = self.lock();
            if g.runs.get(&run).is_none_or(|r| r.meta.ended.is_some()) {
                return;
            }
            let at = self.now();
            let _ = self.append(&mut g, run, Rec::Ended { at });
        }
        self.fire(run);
    }

    // ------------------------------------------------------------- sweep

    /// The daily sweep: lets go of originals 30 days after accept (or after a
    /// line was put back), closes reviews unanswered for 60 days as kept, and
    /// lists the ones due their one nudge at 14 days. Never touches a blob an
    /// open review needs. For the Mac app's runs it only lets go of what an
    /// undo set aside, 30 days after.
    pub fn sweep(&self) -> SweepReport {
        let now = self.now();
        let mut report = SweepReport::default();
        let mut changed_runs: Vec<Uuid> = Vec::new();
        {
            let mut g = self.lock();
            let ids: Vec<Uuid> = g.runs.keys().copied().collect();
            for run in ids {
                let (kind, review, accepted_at, started, nudged, job, n) = {
                    let r = &g.runs[&run];
                    (
                        r.meta.kind,
                        r.meta.review,
                        r.meta.accepted_at,
                        r.meta.started,
                        r.meta.nudged,
                        r.meta.job,
                        r.entries.len(),
                    )
                };
                // The Mac app's runs have no review, and hold no copies, so
                // only what an undo set aside is let go.
                let agent = kind == RunKind::Agent;
                if agent && review == ReviewStatus::Open {
                    let age = now - started;
                    if age >= UNREVIEWED_DAYS * DAY {
                        let _ = self.append(
                            &mut g,
                            run,
                            Rec::Review {
                                status: ReviewStatus::ClosedKept,
                                accepted_at: Some(now),
                            },
                        );
                        report.closed_kept.push(run);
                        changed_runs.push(run);
                    } else if age >= NUDGE_DAYS * DAY && !nudged && n > 0 {
                        let _ = self.append(&mut g, run, Rec::Nudged);
                        report.nudges.push((run, job, n));
                    }
                    continue;
                }
                if agent
                    && let Some(at) = accepted_at
                    && now - at >= KEEP_DAYS * DAY
                {
                    report.freed_bytes += self.purge_run(&mut g, run);
                    report.purged.push(run);
                    continue;
                }
                // A line put back 30 days ago no longer needs what the undo set aside.
                let mut releases: Vec<(Uuid, PathBuf)> = Vec::new();
                for e in &g.runs[&run].entries {
                    if e.line == LineState::Undone
                        && let (Some(at), Some(p)) = (e.undone_at, &e.retained)
                        && now - at >= KEEP_DAYS * DAY
                    {
                        releases.push((e.id, p.clone()));
                    }
                }
                for (id, p) in releases {
                    report.freed_bytes += tree_size(&p);
                    let _ = fs::remove_dir_all(&p).or_else(|_| fs::remove_file(&p));
                    let rec = Rec::Line {
                        id,
                        line: LineState::Undone,
                        reason: "Put back.".into(),
                        undone_at: None,
                        retained: None,
                    };
                    // Forget the path so it is not released twice.
                    if let Some(r) = g.runs.get_mut(&run)
                        && let Some(e) = r.entries.iter_mut().find(|e| e.id == id)
                    {
                        e.retained = None;
                    }
                    let _ = self.append_line(&self.run_path(run), &rec);
                }
            }
            // Blobs no run needs any more.
            let needed: HashSet<String> = g
                .runs
                .values()
                .flat_map(|r| {
                    r.entries.iter().filter_map(|e| match &e.op {
                        Op::Edited { before, .. } => Some(before.clone()),
                        _ => None,
                    })
                })
                .collect();
            if let Ok(rd) = fs::read_dir(self.dir.join("blobs")) {
                for b in rd.flatten() {
                    let name = b.file_name().to_string_lossy().into_owned();
                    if !needed.contains(&name) {
                        report.freed_bytes += b.metadata().map(|m| m.len()).unwrap_or(0);
                        let _ = fs::remove_file(b.path());
                    }
                }
            }
        }
        self.write_index();
        for run in changed_runs {
            self.fire(run);
        }
        report
    }

    fn purge_run(&self, inner: &mut Inner, run: Uuid) -> u64 {
        let mut freed = tree_size(&self.trash_dir(run));
        let _ = fs::remove_dir_all(self.trash_dir(run));
        let _ = fs::remove_file(self.run_path(run));
        if let Some(r) = inner.runs.remove(&run) {
            freed += r
                .entries
                .iter()
                .filter(|e| matches!(e.op, Op::Edited { .. }))
                .map(|e| e.size)
                .sum::<u64>();
        }
        freed
    }

    /// Everything the person can clear: removes every answered run's originals
    /// now (Settings, "Clear undo history"). Open reviews are kept, and so are
    /// the Mac app's runs, which hold no originals.
    pub fn clear_answered(&self) -> u64 {
        let mut freed = 0;
        let mut g = self.lock();
        let ids: Vec<Uuid> = g
            .runs
            .values()
            .filter(|r| r.meta.kind == RunKind::Agent && r.meta.review != ReviewStatus::Open)
            .map(|r| r.meta.run)
            .collect();
        for run in ids {
            freed += self.purge_run(&mut g, run);
        }
        drop(g);
        self.write_index();
        freed
    }

    /// Bytes the journal holds now.
    pub fn used_bytes(&self) -> u64 {
        Self::total_bytes(&self.lock())
    }

    // -------------------------------------------------------------- views

    pub fn run_ids(&self) -> Vec<Uuid> {
        self.lock().runs.keys().copied().collect()
    }

    /// The Mac app's runs, newest first.
    pub fn app_runs(&self) -> Vec<RunMeta> {
        let mut out: Vec<RunMeta> = self
            .lock()
            .runs
            .values()
            .filter(|r| r.meta.kind == RunKind::App)
            .map(|r| r.meta.clone())
            .collect();
        out.sort_by(|a, b| b.started.cmp(&a.started).then(b.run.cmp(&a.run)));
        out
    }

    pub fn meta(&self, run: Uuid) -> Option<RunMeta> {
        self.lock().runs.get(&run).map(|r| r.meta.clone())
    }

    pub fn entries(&self, run: Uuid) -> Vec<Entry> {
        self.lock()
            .runs
            .get(&run)
            .map(|r| r.entries.clone())
            .unwrap_or_default()
    }

    /// How many finished changes a run has.
    pub fn change_count(&self, run: Uuid) -> usize {
        self.lock()
            .runs
            .get(&run)
            .map(|r| {
                r.entries
                    .iter()
                    .filter(|e| e.state == EntryState::Done)
                    .count()
            })
            .unwrap_or(0)
    }

    fn rel_dir(&self, p: &Path) -> String {
        let dir = p.parent().unwrap_or(p);
        match self.home.as_ref().and_then(|h| dir.strip_prefix(h).ok()) {
            Some(rel) if rel.as_os_str().is_empty() => "Home".into(),
            Some(rel) => rel.to_string_lossy().into_owned(),
            None => dir.to_string_lossy().into_owned(),
        }
    }

    /// The review of a run, for the card and the diff panels.
    pub fn review(&self, run: Uuid) -> Option<ReviewView> {
        let g = self.lock();
        let r = g.runs.get(&run)?;
        let lines = r
            .entries
            .iter()
            .filter(|e| e.state == EntryState::Done)
            .map(|e| self.line_of(e))
            .collect();
        Some(ReviewView {
            run,
            job: r.meta.job,
            label: r.meta.label.clone(),
            state: r.meta.review,
            lines,
            damaged: r.meta.damaged,
            keep_until_unix: r
                .meta
                .accepted_at
                .map(|a| (a + KEEP_DAYS * DAY).max(0) as u64),
            ask: None,
            notice: String::new(),
        })
    }

    fn line_of(&self, e: &Entry) -> ReviewLine {
        let (from_dir, to_dir, preview_src) = match &e.op {
            Op::Created { path, .. } => (None, Some(self.rel_dir(path)), Some(path.clone())),
            Op::Moved { from, to } => (
                Some(self.rel_dir(from)),
                Some(self.rel_dir(to)),
                Some(to.clone()),
            ),
            Op::Trashed { path, trash } => (Some(self.rel_dir(path)), None, Some(trash.clone())),
            Op::Edited { path, .. } => (None, Some(self.rel_dir(path)), Some(path.clone())),
        };
        let size = preview_src
            .as_ref()
            .and_then(|p| fs::symlink_metadata(p).ok())
            .filter(|m| m.is_file())
            .map(|m| m.len());
        let summary = match e.line {
            LineState::Kept if !e.reason.is_empty() => e.reason.clone(),
            LineState::Kept => match &e.op {
                Op::Created { is_dir: true, .. } => "New folder".to_string(),
                Op::Created { .. } => "New file".to_string(),
                Op::Moved { from, to } if from.parent() == to.parent() => {
                    format!(
                        "Renamed from {}",
                        from.file_name().unwrap_or_default().to_string_lossy()
                    )
                }
                Op::Moved { .. } => "Moved".to_string(),
                Op::Trashed { .. } => "Moved to the undo area".to_string(),
                Op::Edited { .. } => "Changed".to_string(),
            },
            LineState::Undone => "Put back".to_string(),
            LineState::Conflict | LineState::FailedToUndo => e.reason.clone(),
        };
        ReviewLine {
            id: e.id,
            what: e.op.what(),
            label: e.label.clone(),
            app: e.app.clone(),
            via: Via::Direct,
            state: e.line,
            summary_line: summary,
            from_dir,
            to_dir,
            size,
            preview: preview_src.and_then(|p| text_preview(&p)),
            change_id: None,
        }
    }

    /// `ask` for a line that has later changes depending on it.
    pub fn review_with_ask(&self, run: Uuid, line: Uuid, also: u32) -> Option<ReviewView> {
        let mut v = self.review(run)?;
        v.ask = Some(UndoAsk { line, also });
        Some(v)
    }
}

fn tree_size_opt(p: &Option<PathBuf>) -> u64 {
    p.as_deref().map(tree_size).unwrap_or(0)
}

/// The first lines of a small text file, or nothing.
fn text_preview(p: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(p).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 256 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; 600];
    let n = fs::File::open(p).ok()?.read(&mut buf).ok()?;
    buf.truncate(n);
    if buf.contains(&0) {
        return None;
    }
    // A cut in the middle of a character is fine; cut back to a whole one.
    let text = match String::from_utf8(buf.clone()) {
        Ok(t) => t,
        Err(e) => {
            let valid = e.utf8_error().valid_up_to();
            if valid + 4 < buf.len() {
                return None;
            }
            String::from_utf8(buf[..valid].to_vec()).ok()?
        }
    };
    let text: String = text.lines().take(8).collect::<Vec<_>>().join("\n");
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_sandbox_refusing_the_one_step_rename_uses_the_fallback() {
        // Older seccomp profiles answer renameat2 with EPERM.
        for code in [libc::EPERM, libc::EINVAL, libc::ENOSYS, libc::ENOTSUP] {
            assert!(unsupported(&io::Error::from_raw_os_error(code)), "{code}");
        }
        assert!(!unsupported(&io::Error::from_raw_os_error(libc::EEXIST)));
        assert!(!unsupported(&io::Error::from_raw_os_error(libc::EXDEV)));
    }
}
