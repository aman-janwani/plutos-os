//! First-boot import from a migration bundle, run as the new user.
//!
//! Safety rules, all enforced here:
//! - nothing is overwritten or deleted: a clash becomes `name (from Windows).ext`;
//! - files that hold saved passwords are skipped and reported, never copied;
//! - the copy keeps no lock on the home folder, and is resumable from a journal;
//! - a Wi-Fi password is used only if the bundle holds one, and is never logged;
//! - nothing leaves the device.

pub mod copy;
pub mod drives;
pub mod programs;
pub mod wifi;

use pikko_migrate::{Browser, Checksums, FolderKind, Item, Manifest, Sum, is_forbidden};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use copy::{Placed, copy_no_clobber, safe_rel, sum_of, walk_files};

/// The folder names the Windows assistant gives a bundle: today's, then the
/// name used before the rename to Plutos.
pub const BUNDLE_NAMES: &[&str] = &["PlutosBundle", "PikkoBundle"];

pub struct Dirs {
    pub home: PathBuf,
    pub state: PathBuf,
}

impl Dirs {
    pub fn from_env() -> Result<Dirs, String> {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
        let state = match std::env::var_os("XDG_STATE_HOME") {
            Some(s) if !s.is_empty() => PathBuf::from(s),
            _ => home.join(".local/state"),
        }
        .join("pikko-import");
        Ok(Dirs { home, state })
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

/// Held for as long as an import runs; stops two runs at once. It is on a file in
/// our own state folder, never on anything in the home folder.
pub struct RunLock(#[allow(dead_code)] File);

pub fn try_lock(state: &Path) -> io::Result<Option<RunLock>> {
    fs::create_dir_all(state)?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("lock"))?;
    // SAFETY: plain flock on a descriptor we own.
    let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if r == 0 {
        Ok(Some(RunLock(f)))
    } else {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(e)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Skipped {
    pub what: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Status {
    /// idle | running | done | failed | interrupted
    pub state: String,
    pub total_files: u64,
    pub done_files: u64,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub renamed: u64,
    pub wifi_added: u64,
    pub skipped: Vec<Skipped>,
    pub cards: Vec<Card>,
    pub message: String,
}

struct Job {
    src: PathBuf,
    dest: PathBuf,
    key: String,
    bytes: u64,
    chromium_bookmarks: bool,
    /// The file's SHA-256 from the bundle's checksum list, when it has one.
    sum: Option<Sum>,
}

const DAMAGED: &str =
    "was damaged on the way, so it was left out (the original is still on Windows)";

fn folder_dir(k: FolderKind) -> &'static str {
    match k {
        FolderKind::Documents => "Documents",
        FolderKind::Desktop => "Desktop",
        FolderKind::Pictures => "Pictures",
        FolderKind::Music => "Music",
        FolderKind::Videos => "Videos",
        FolderKind::Downloads => "Downloads",
    }
}

fn real_dir(p: &Path) -> bool {
    p.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false)
}

fn real_file(p: &Path) -> bool {
    p.symlink_metadata().map(|m| m.is_file()).unwrap_or(false)
}

fn bundle_id(m: &Manifest) -> String {
    format!("{}-{}", m.created_unix, m.windows_user)
}

/// Keys of what was finished, kept in an append-only file. A different bundle
/// starts a new journal.
struct Journal {
    done: HashSet<String>,
    file: File,
}

impl Journal {
    fn open(state: &Path, id: &str) -> io::Result<Journal> {
        let path = state.join("journal.jsonl");
        let mut done = HashSet::new();
        let mut same = false;
        if let Ok(text) = fs::read_to_string(&path) {
            let mut lines = text.lines();
            if let Some(Ok(h)) = lines.next().map(serde_json::from_str::<Value>) {
                same = h.get("bundle").and_then(Value::as_str) == Some(id);
            }
            if same {
                for l in lines {
                    // A torn last line from a crash simply does not parse and is redone.
                    if let Ok(v) = serde_json::from_str::<Value>(l)
                        && let Some(k) = v.get("key").and_then(Value::as_str)
                    {
                        done.insert(k.to_string());
                    }
                }
            }
        }
        let mut file = if same {
            OpenOptions::new().append(true).open(&path)?
        } else {
            let mut f = File::create(&path)?;
            writeln!(f, "{}", json!({ "bundle": id }))?;
            f
        };
        file.flush()?;
        Ok(Journal { done, file })
    }

    fn record(&mut self, key: &str) -> io::Result<()> {
        writeln!(self.file, "{}", json!({ "key": key }))?;
        self.file.flush()?;
        self.done.insert(key.to_string());
        Ok(())
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn chromium_node(v: &Value, out: &mut String, depth: usize) {
    let pad = "    ".repeat(depth);
    let name = v.get("name").and_then(Value::as_str).unwrap_or("");
    match v.get("type").and_then(Value::as_str) {
        Some("url") => {
            let url = v.get("url").and_then(Value::as_str).unwrap_or("");
            // Links only: no script or local-file bookmarklets.
            if ["http://", "https://", "ftp://"]
                .iter()
                .any(|p| url.to_lowercase().starts_with(p))
            {
                out.push_str(&format!(
                    "{pad}<DT><A HREF=\"{}\">{}</A>\n",
                    esc(url),
                    esc(name)
                ));
            }
        }
        Some("folder") => {
            out.push_str(&format!("{pad}<DT><H3>{}</H3>\n{pad}<DL><p>\n", esc(name)));
            for c in v
                .get("children")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                chromium_node(c, out, depth + 1);
            }
            out.push_str(&format!("{pad}</DL><p>\n"));
        }
        _ => {}
    }
}

/// Edge and Chrome keep bookmarks as JSON; Firefox imports the standard HTML.
pub fn chromium_to_html(json_text: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(json_text).map_err(|e| e.to_string())?;
    let roots = v.get("roots").ok_or("no bookmarks in that file")?;
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    for key in ["bookmark_bar", "other", "synced"] {
        if let Some(r) = roots.get(key) {
            chromium_node(r, &mut out, 1);
        }
    }
    out.push_str("</DL><p>\n");
    Ok(out)
}

struct Plan {
    jobs: Vec<Job>,
    skipped: Vec<Skipped>,
    printers: Vec<String>,
}

fn plan(bundle: &Path, m: &Manifest, home: &Path, sums: Option<&Checksums>) -> Plan {
    let mut p = Plan {
        jobs: vec![],
        skipped: vec![],
        printers: vec![],
    };
    // With a checksum list, only listed files are brought, each with its sum.
    // `Err` means the file is not listed.
    let sum_for = |rel: &str| -> Result<Option<Sum>, ()> {
        match sums {
            None => Ok(None),
            Some(c) => c.get(rel).copied().map(Some).ok_or(()),
        }
    };
    let unlisted = |what: String| Skipped {
        what,
        reason: "was not in the bundle when it was made, so it was left out".into(),
    };
    let from_windows = |sub: &str| home.join(sub).join("From Windows");
    let mut chromium_seen = 0;
    let add_dir = |p: &mut Plan, rel: &str, base: PathBuf, tag: &str| {
        let dir = bundle.join(rel);
        if !safe_rel(rel) || !real_dir(&dir) {
            p.skipped.push(Skipped {
                what: rel.into(),
                reason: "this part of the bundle is missing or not safe to read".into(),
            });
            return;
        }
        let (files, odd) = walk_files(&dir);
        if odd > 0 {
            p.skipped.push(Skipped {
                what: rel.into(),
                reason: format!("{odd} link(s) or unreadable item(s) were left out"),
            });
        }
        for (src, sub) in files {
            let whole = format!("{rel}/{sub}");
            if is_forbidden(&whole) {
                p.skipped.push(Skipped {
                    what: whole,
                    reason: "saved passwords are never copied".into(),
                });
                continue;
            }
            let Ok(sum) = sum_for(&whole) else {
                p.skipped.push(unlisted(whole));
                continue;
            };
            let bytes = src.metadata().map(|m| m.len()).unwrap_or(0);
            p.jobs.push(Job {
                dest: base.join(&sub),
                src,
                key: format!("{tag}:{whole}"),
                bytes,
                chromium_bookmarks: false,
                sum,
            });
        }
    };
    for item in &m.items {
        match item {
            Item::Folder { kind, rel, .. } => {
                add_dir(&mut p, rel, home.join(folder_dir(*kind)), "f")
            }
            Item::Fonts { rel } => add_dir(
                &mut p,
                rel,
                home.join(".local/share/fonts/From Windows"),
                "fonts",
            ),
            Item::Wallpaper { rel } => {
                let src = bundle.join(rel);
                if safe_rel(rel) && real_file(&src) && !is_forbidden(rel) {
                    let Ok(sum) = sum_for(rel) else {
                        p.skipped.push(unlisted("wallpaper".into()));
                        continue;
                    };
                    let name = src
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let bytes = src.metadata().map(|m| m.len()).unwrap_or(0);
                    p.jobs.push(Job {
                        dest: from_windows("Pictures").join(name),
                        src,
                        key: format!("wp:{rel}"),
                        bytes,
                        chromium_bookmarks: false,
                        sum,
                    });
                } else {
                    p.skipped.push(Skipped {
                        what: "wallpaper".into(),
                        reason: "missing from the bundle".into(),
                    });
                }
            }
            Item::Bookmarks { browser, rel } => {
                let src = bundle.join(rel);
                if !(safe_rel(rel) && real_file(&src)) || is_forbidden(rel) {
                    p.skipped.push(Skipped {
                        what: "bookmarks".into(),
                        reason: "missing from the bundle".into(),
                    });
                    continue;
                }
                let Ok(sum) = sum_for(rel) else {
                    p.skipped.push(unlisted("bookmarks".into()));
                    continue;
                };
                let bytes = src.metadata().map(|m| m.len()).unwrap_or(0);
                let dir = from_windows("Documents");
                let (dest, chromium) = match browser {
                    Browser::Edge | Browser::Chrome => {
                        chromium_seen += 1;
                        let n = if chromium_seen == 1 {
                            "bookmarks.html".to_string()
                        } else {
                            format!(
                                "bookmarks ({}).html",
                                if *browser == Browser::Edge {
                                    "Edge"
                                } else {
                                    "Chrome"
                                }
                            )
                        };
                        (dir.join(n), true)
                    }
                    Browser::Firefox => {
                        let n = src
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        (dir.join(format!("Firefox {n}")), false)
                    }
                };
                p.jobs.push(Job {
                    src,
                    dest,
                    key: format!("bm:{rel}"),
                    bytes,
                    chromium_bookmarks: chromium,
                    sum,
                });
            }
            Item::Printer { name } => p.printers.push(name.clone()),
            Item::WifiProfile { .. } => {}
        }
    }
    p
}

pub type WifiAdd<'a> = &'a mut dyn FnMut(&wifi::Settings) -> Result<(), String>;

struct Run<'a> {
    st: Status,
    state_dir: &'a Path,
    emit: &'a mut dyn FnMut(Value),
    last_write: Instant,
}

impl Run<'_> {
    fn flush(&mut self, force: bool) {
        if force || self.last_write.elapsed() > Duration::from_millis(300) {
            if let Ok(t) = serde_json::to_vec_pretty(&self.st) {
                let _ = write_atomic(&self.state_dir.join("status.json"), &t);
            }
            self.last_write = Instant::now();
        }
    }

    fn skip(&mut self, what: &str, reason: &str) {
        (self.emit)(json!({ "event": "skipped", "what": what, "reason": reason }));
        self.st.skipped.push(Skipped {
            what: what.into(),
            reason: reason.into(),
        });
    }
}

pub fn read_status(state: &Path) -> Status {
    let mut st: Status = fs::read(state.join("status.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Status {
            state: "idle".into(),
            ..Default::default()
        });
    // "running" with nobody holding the lock means the run was cut short.
    if st.state == "running" && matches!(try_lock(state), Ok(Some(_))) {
        st.state = "interrupted".into();
    }
    st
}

/// Runs (or resumes) the import of one bundle. Per-file failures are reported
/// and skipped; the returned error is only for a bundle that cannot be used at all.
pub fn run_import(
    bundle: &Path,
    dirs: &Dirs,
    user: &str,
    wifi_add: WifiAdd<'_>,
    emit: &mut dyn FnMut(Value),
) -> Result<Status, String> {
    fs::create_dir_all(&dirs.state)
        .map_err(|e| format!("could not make the import notes folder: {e}"))?;
    let _lock = match try_lock(&dirs.state).map_err(|e| e.to_string())? {
        Some(l) => l,
        None => return Err("an import is already running".into()),
    };
    let manifest = Manifest::load(&bundle.join("manifest.json")).map_err(|e| e.to_string())?;
    let sums = match &manifest.checksums {
        None => None,
        Some(name) => Some(Checksums::load(&bundle.join(name)).map_err(|e| {
            format!("the bundle's checksum list could not be read, so nothing was copied ({e})")
        })?),
    };
    let mut journal =
        Journal::open(&dirs.state, &bundle_id(&manifest)).map_err(|e| e.to_string())?;
    let plan = plan(bundle, &manifest, &dirs.home, sums.as_ref());

    let mut run = Run {
        st: Status {
            state: "running".into(),
            ..Default::default()
        },
        state_dir: &dirs.state,
        emit,
        last_write: Instant::now() - Duration::from_secs(1),
    };
    for s in &plan.skipped {
        run.skip(&s.what, &s.reason);
    }
    run.st.total_files = plan.jobs.len() as u64;
    run.st.total_bytes = plan.jobs.iter().map(|j| j.bytes).sum();
    (run.emit)(
        json!({ "event": "start", "files": run.st.total_files, "bytes": run.st.total_bytes }),
    );
    run.flush(true);

    let tmp_dir = dirs.state.join("tmp");
    let mut bookmarks_placed = false;
    for job in &plan.jobs {
        if journal.done.contains(&job.key) {
            run.st.done_files += 1;
            run.st.done_bytes += job.bytes;
            if job.key.starts_with("bm:") {
                bookmarks_placed = true;
            }
            continue;
        }
        // Chromium bookmarks are converted into a private file first, then copied like any other.
        let mut src = job.src.clone();
        let mut converted = None;
        let mut expected = job.sum;
        if job.chromium_bookmarks {
            // Checked as it is in the bundle, then converted into a new file.
            if let Some(want) = expected.take()
                && sum_of(&job.src).ok() != Some(want)
            {
                run.skip("bookmarks", DAMAGED);
                continue;
            }
            let html = fs::read_to_string(&job.src)
                .map_err(|e| e.to_string())
                .and_then(|t| chromium_to_html(&t));
            match html {
                Ok(h) => {
                    let _ = fs::create_dir_all(&tmp_dir);
                    let p = tmp_dir.join(format!("{}.html", hex8(&job.key)));
                    if write_atomic(&p, h.as_bytes()).is_err() {
                        run.skip("bookmarks", "could not be prepared");
                        continue;
                    }
                    src = p.clone();
                    converted = Some(p);
                }
                Err(_) => {
                    run.skip("bookmarks", "the bookmarks file could not be read");
                    continue;
                }
            }
        }
        let name = job
            .dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match copy_no_clobber(&src, &job.dest, expected.as_ref()) {
            Ok(placed) => {
                if matches!(placed, Placed::Renamed(_)) {
                    run.st.renamed += 1;
                }
                journal
                    .record(&job.key)
                    .map_err(|e| format!("could not save progress: {e}"))?;
                run.st.done_files += 1;
                run.st.done_bytes += job.bytes;
                if job.key.starts_with("bm:") {
                    bookmarks_placed = true;
                }
                (run.emit)(json!({
                    "event": "file", "name": name, "renamed": matches!(placed, Placed::Renamed(_)),
                    "done_files": run.st.done_files, "total_files": run.st.total_files,
                    "done_bytes": run.st.done_bytes, "total_bytes": run.st.total_bytes
                }));
            }
            Err(e) => {
                run.st.total_files = run.st.total_files.saturating_sub(1);
                run.st.total_bytes = run.st.total_bytes.saturating_sub(job.bytes);
                if e.kind() == io::ErrorKind::InvalidData {
                    run.skip(&name, DAMAGED);
                } else {
                    run.skip(&name, &format!("could not be copied ({})", e.kind()));
                }
            }
        }
        if let Some(p) = converted {
            let _ = fs::remove_file(p);
        }
        run.flush(false);
    }

    // Wi-Fi: each profile once, for this user only.
    for item in &manifest.items {
        let Item::WifiProfile {
            name,
            has_password,
            rel,
        } = item
        else {
            continue;
        };
        let key = format!("wifi:{rel}");
        if journal.done.contains(&key) {
            run.st.wifi_added += 1;
            continue;
        }
        let xml = if safe_rel(rel) && !is_forbidden(rel) && real_file(&bundle.join(rel)) {
            fs::read_to_string(bundle.join(rel)).ok()
        } else {
            None
        };
        let Some(xml) = xml else {
            run.skip(&format!("Wi-Fi {name}"), "could not be read");
            continue;
        };
        let settings = wifi::new_uuid()
            .map_err(|_| wifi::Skip::Damaged)
            .and_then(|u| wifi::to_settings(&xml, *has_password, user, &u));
        match settings {
            Err(s) => run.skip(&format!("Wi-Fi {name}"), &s.plain()),
            Ok(s) => match wifi_add(&s) {
                Ok(()) => {
                    let _ = journal.record(&key);
                    run.st.wifi_added += 1;
                    (run.emit)(json!({ "event": "wifi", "name": name }));
                }
                Err(_) => run.skip(&format!("Wi-Fi {name}"), "could not be added"),
            },
        }
    }

    // Programs: written down, never installed.
    if !manifest.programs.is_empty() {
        let _ = programs::write(&dirs.state, &manifest.programs, false);
    }

    // Cards for what cannot be done automatically.
    if bookmarks_placed {
        run.st.cards.push(Card {
            id: "bookmarks".into(),
            title: "Bring your bookmarks into Firefox".into(),
            body: "Your bookmarks are in Documents > From Windows. In Firefox choose Bookmarks > Manage bookmarks > Import and Backup, or Firefox › Bookmarks › Import, and pick the file.".into(),
        });
    }
    if !plan.printers.is_empty() {
        run.st.cards.push(Card {
            id: "printers".into(),
            title: "Your printers".into(),
            body: format!("Windows used these printers: {}. Add them in Settings > Printers; no printer software is copied.", plan.printers.join(", ")),
        });
    }
    run.st.state = "done".into();
    run.st.message = "Your files are here.".into();
    (run.emit)(
        json!({ "event": "done", "copied": run.st.done_files, "renamed": run.st.renamed, "skipped": run.st.skipped.len(), "wifi": run.st.wifi_added }),
    );
    run.flush(true);
    let _ = fs::remove_dir(&tmp_dir);
    Ok(run.st)
}

fn hex8(s: &str) -> String {
    Sha256::digest(s.as_bytes())[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---- the backend call for the first-run page ----

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ImportCall {
    /// Opens USB drives (read-only, never asking for a password) and looks.
    Find,
    /// The same, but a drive inside the computer may ask for the password
    /// (the system's own prompt). Only on the person's press.
    FindAsking,
    Run {
        token: String,
    },
    Status,
}

#[derive(Debug, Serialize)]
pub enum ImportReply {
    Found {
        bundles: Vec<Found>,
        /// Drives that need a password before anyone can look on them.
        locked: u32,
    },
    Started,
    Busy,
    NotFound,
    Status(Status),
    Failed {
        message: String,
    },
}

#[derive(Debug, Serialize)]
pub struct Found {
    pub token: String,
    pub windows_user: String,
    pub created_unix: u64,
    pub label: String,
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\134", "\\")
}

fn mount_points(mounts: &str) -> Vec<PathBuf> {
    mounts
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|m| PathBuf::from(unescape_mount(m)))
        .filter(|p| {
            ["/media", "/run/media", "/mnt"]
                .iter()
                .any(|r| p.starts_with(r))
        })
        .collect()
}

/// Bundles on drives that are already mounted: a bundle folder (`BUNDLE_NAMES`)
/// at the top of a drive, and under `Users/*` on a mounted Windows partition.
/// Nothing is mounted here.
pub fn find_bundles(mounts: &str) -> Vec<(PathBuf, Manifest)> {
    find_bundles_at(&mount_points(mounts))
}

/// The same search, on mount points already picked out.
pub fn find_bundles_at(points: &[PathBuf]) -> Vec<(PathBuf, Manifest)> {
    let mut out = Vec::new();
    let mut try_dir = |d: PathBuf| {
        if real_dir(&d)
            && let Ok(m) = Manifest::load(&d.join("manifest.json"))
        {
            out.push((d, m));
        }
    };
    for mp in points {
        for name in BUNDLE_NAMES {
            try_dir(mp.join(name));
            if let Ok(users) = fs::read_dir(mp.join("Users")) {
                for u in users.flatten() {
                    let up = u.path();
                    try_dir(up.join(name));
                    for sub in ["Desktop", "Documents", "Downloads"] {
                        try_dir(up.join(sub).join(name));
                    }
                }
            }
        }
    }
    out
}

pub fn token_for(path: &Path) -> String {
    hex8(&path.to_string_lossy())
}

/// The machine side of a call: what is mounted now, and opening drives.
pub trait Machine {
    /// `/proc/self/mounts` as it is now.
    fn mounts(&self) -> String;
    fn open_drives(&self, ask: bool) -> drives::Opened;
}

/// The real machine.
pub struct System;

impl Machine for System {
    fn mounts(&self) -> String {
        fs::read_to_string("/proc/self/mounts").unwrap_or_default()
    }
    fn open_drives(&self, ask: bool) -> drives::Opened {
        drives::open_drives(ask)
    }
}

pub fn handle_call(
    call: ImportCall,
    dirs: &Dirs,
    machine: &dyn Machine,
    exe: &Path,
) -> ImportReply {
    match call {
        ImportCall::Status => ImportReply::Status(read_status(&dirs.state)),
        ImportCall::Find | ImportCall::FindAsking => {
            let opened = machine.open_drives(matches!(call, ImportCall::FindAsking));
            let mounts = machine.mounts();
            found(&mounts, opened.locked)
        }
        ImportCall::Run { token } => {
            let mounts = machine.mounts();
            let Some((path, _)) = find_bundles(&mounts)
                .into_iter()
                .find(|(p, _)| token_for(p) == token)
            else {
                return ImportReply::NotFound;
            };
            if read_status(&dirs.state).state == "running" {
                return ImportReply::Busy;
            }
            // A fixed argument list, started in the background; progress comes back through Status.
            let child = std::process::Command::new(exe)
                .arg("run")
                .arg("--bundle")
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            match child {
                Ok(_) => ImportReply::Started,
                Err(e) => ImportReply::Failed {
                    message: format!("could not start the import: {e}"),
                },
            }
        }
    }
}

fn found(mounts: &str, locked: u32) -> ImportReply {
    ImportReply::Found {
        locked,
        bundles: find_bundles(mounts)
            .into_iter()
            .map(|(p, m)| Found {
                token: token_for(&p),
                windows_user: m.windows_user,
                created_unix: m.created_unix,
                label: p
                    .ancestors()
                    .find(|a| mount_points(mounts).iter().any(|m| m == a))
                    .and_then(|a| a.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            })
            .collect(),
    }
}
