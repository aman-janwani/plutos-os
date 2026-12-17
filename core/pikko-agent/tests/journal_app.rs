//! The change journal made ready for the Mac app's everyday changes: runs of
//! kind `App`, folders counted on their own, moves that never replace a file,
//! an undo that leaves a file the person changed, Finder's `.DS_Store`, a run
//! file cut short by a crash or a full disk, and no reviews for app runs.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering::SeqCst};

use pikko_agent::ipc::{ConflictChoice, LineState, Request, Response, ReviewStatus};
use pikko_agent::journal::{
    Content, EntryState, Failpoint, Journal, JournalError, Limits, RunCtx, RunKind,
};
use uuid::Uuid;

const DAY: i64 = 86_400;
const T0: i64 = 1_800_000_000;
const NAMES: [&str; 3] = ["a.pdf", "b.pdf", "c.pdf"];

struct Env {
    dir: tempfile::TempDir,
    clock: Arc<AtomicI64>,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("home/Downloads")).unwrap();
        fs::create_dir_all(dir.path().join("home/Documents")).unwrap();
        Env {
            dir,
            clock: Arc::new(AtomicI64::new(T0)),
        }
    }
    fn home(&self) -> PathBuf {
        self.dir.path().join("home").canonicalize().unwrap()
    }
    fn downloads(&self) -> PathBuf {
        self.home().join("Downloads")
    }
    fn documents(&self) -> PathBuf {
        self.home().join("Documents")
    }
    fn jdir(&self) -> PathBuf {
        self.dir.path().join("journal")
    }
    fn open(&self) -> Journal {
        let c = self.clock.clone();
        Journal::open(self.jdir())
            .unwrap()
            .with_home(self.home())
            .with_limits(Limits {
                free_tenth: false,
                ..Limits::default()
            })
            .with_clock(Arc::new(move || c.load(SeqCst)))
    }
    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.home().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }
    fn advance(&self, days: i64) {
        self.clock.fetch_add(days * DAY, SeqCst);
    }
    fn run_file(&self, run: Uuid) -> PathBuf {
        self.jdir().join("runs").join(format!("{run}.jsonl"))
    }
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

fn agent_ctx() -> RunCtx {
    RunCtx {
        run: Uuid::new_v4(),
        job: Some(Uuid::new_v4()),
        label: "Tidy my Downloads".into(),
    }
}

/// The same run, as a later process would name it.
fn ctx_of(j: &Journal, run: Uuid) -> RunCtx {
    let m = j.meta(run).unwrap();
    RunCtx {
        run,
        job: m.job,
        label: m.label,
    }
}

// --------------------------------------------------------------- the kinds

#[test]
fn an_app_run_is_its_own_kind_and_stays_so_after_a_restart() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    assert_eq!(c.job, None);
    let f = e.file("Downloads/a.pdf", b"A");
    j.relocate(&c, &f, &e.documents(), None).unwrap();
    // An agent run beside it is not listed.
    let a = agent_ctx();
    let g = e.file("Downloads/b.pdf", b"B");
    j.relocate(&a, &g, &e.documents(), None).unwrap();
    assert_eq!(j.meta(a.run).unwrap().kind, RunKind::Agent);
    drop(j);
    let j = e.open();
    let runs = j.app_runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].run, c.run);
    assert_eq!(runs[0].kind, RunKind::App);
    assert_eq!(runs[0].label, "Tidy Downloads");
    // An agent run's file reads as it always did: no kind written.
    assert!(!read(&e.run_file(a.run)).contains("\"agent\""));
}

#[test]
fn old_run_files_still_open() {
    let e = Env::new();
    // A run file as agentd 0.4.0 wrote it: a folder made, two files moved,
    // one of them put back, the card partly undone.
    let run: Uuid = "6f1c2a4e-8d3b-4c5e-9a7f-1b2c3d4e5f60".parse().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/journal-0.4.0-run.jsonl");
    let bytes = fs::read(&fixture).unwrap();
    fs::create_dir_all(e.jdir().join("runs")).unwrap();
    fs::write(e.run_file(run), &bytes).unwrap();
    let j = e.open();
    let m = j.meta(run).unwrap();
    assert_eq!(m.kind, RunKind::Agent);
    assert_eq!(m.label, "Tidy my Downloads");
    assert_eq!(m.review, ReviewStatus::PartlyUndone);
    assert!(!m.damaged);
    let en = j.entries(run);
    assert_eq!(en.len(), 3);
    assert!(en.iter().all(|x| x.state == EntryState::Done));
    assert_eq!(en[2].line, LineState::Undone);
    assert!(j.app_runs().is_empty());
    assert!(j.review(run).is_some());
    // Opening it changed nothing in it.
    assert_eq!(fs::read(e.run_file(run)).unwrap(), bytes);
}

#[tokio::test]
async fn agent_mode_off_has_no_agent_tools_though_the_journal_is_open() {
    use pikko_agent::model::{ChatClient, ModelChooser, ModelError, Msg, Reply, SpendTracker};
    struct Down;
    #[async_trait::async_trait]
    impl ChatClient for Down {
        async fn chat(&self, _: &[Msg], _: &[serde_json::Value]) -> Result<Reply, ModelError> {
            Err(ModelError::Unreachable)
        }
    }
    let e = Env::new();
    let j = Arc::new(e.open());
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let svc = pikko_agent::service::Service::new(
        pikko_agent::Executor::new(
            pikko_agent::Policy::defaults(),
            pikko_agent::Registry::new(),
            Box::new(pikko_agent::undo::FallbackUndo::new(
                e.dir.path().join("staging"),
            )),
        ),
        ModelChooser::new(
            Arc::new(Down),
            "http://127.0.0.1:1/v1".into(),
            "m".into(),
            Arc::new(pikko_agent::secrets::MemoryStore::default()),
            Arc::new(SpendTracker::new(0.0)),
        ),
        Arc::new(pikko_agent::lock::NeverLocked),
    )
    .with_change_journal(j.clone())
    .with_app(pikko_agent::app::AppPart::new(
        e.home(),
        e.dir.path().join("config"),
    ));
    assert!(svc.change_journal.is_some());
    assert!(svc.journal.is_none());
    let features = svc.status().await.features;
    assert!(features.iter().any(|f| f == "app"));
    assert!(!features.iter().any(|f| f == "agent_mode"));
    for req in [
        Request::ReviewOpen { run: c.run },
        Request::ReviewAccept { run: c.run },
        Request::StopAll,
    ] {
        assert!(
            matches!(svc.handle(req).await, Response::Error { .. }),
            "agent mode's requests stay off"
        );
    }
    // The sweep tends the journal all the same.
    svc.sweep_journal();
}

// ------------------------------------------------------------------ limits

/// An app run with ten folders and 300 files moved into them.
fn ten_folders_and_300_files(e: &Env, j: &Journal) -> RunCtx {
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    fill(e, j, &c, 10, 300);
    c
}

/// Makes `folders` folders in Documents and moves `files` files into them.
fn fill(e: &Env, j: &Journal, c: &RunCtx, folders: usize, files: usize) {
    let made: Vec<PathBuf> = (0..folders)
        .map(|i| {
            j.create(c, &e.documents(), &format!("Kind {i}"), Content::Folder)
                .unwrap_or_else(|err| panic!("folder {i}: {err}"))
                .path
        })
        .collect();
    for i in 0..files {
        let f = e.file(&format!("Downloads/f{i}.txt"), b"x");
        j.relocate(c, &f, &made[i % folders], None)
            .unwrap_or_else(|err| panic!("file {i}: {err}"));
    }
}

#[test]
fn three_hundred_files_and_ten_folders_fit() {
    let e = Env::new();
    let j = e.open();
    let c = ten_folders_and_300_files(&e, &j);
    assert_eq!(j.change_count(c.run), 310);
}

#[test]
fn the_301st_file_is_refused() {
    let e = Env::new();
    let j = e.open();
    let c = ten_folders_and_300_files(&e, &j);
    let f = e.file("Downloads/one-more.txt", b"x");
    assert_eq!(
        j.relocate(&c, &f, &e.documents(), None),
        Err(JournalError::TooMany)
    );
    assert!(f.exists());
    // A folder still fits: folders have their own limit.
    j.create(&c, &e.documents(), "Kind 10", Content::Folder)
        .unwrap();
}

#[test]
fn the_33rd_folder_is_refused() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    for i in 0..32 {
        j.create(&c, &e.documents(), &format!("K{i}"), Content::Folder)
            .unwrap();
    }
    let r = j.create(&c, &e.documents(), "K32", Content::Folder);
    assert_eq!(r, Err(JournalError::TooManyFolders));
    assert!(r.unwrap_err().to_string().contains("folders"));
    // Files still fit.
    let f = e.file("Downloads/a.pdf", b"A");
    j.relocate(&c, &f, &e.documents(), None).unwrap();
}

#[test]
fn an_agent_run_may_make_36_folders_and_fill_them() {
    // A job that sorts photos into month folders works as it did.
    let e = Env::new();
    let j = e.open();
    let c = agent_ctx();
    fill(&e, &j, &c, 36, 72);
    assert_eq!(j.change_count(c.run), 108);
}

#[test]
fn an_agent_run_fits_300_files_and_10_folders() {
    let e = Env::new();
    let j = e.open();
    let c = agent_ctx();
    fill(&e, &j, &c, 10, 300);
    let f = e.file("Downloads/one-more.txt", b"x");
    assert_eq!(
        j.relocate(&c, &f, &e.documents(), None),
        Err(JournalError::TooMany)
    );
}

// ---------------------------------------------------- never replace a file

#[test]
fn a_file_that_appears_at_the_last_moment_is_not_replaced() {
    let e = Env::new();
    let j = e.open();
    let f = e.file("Downloads/a.pdf", b"mine");
    let theirs = e.documents().join("a.pdf");
    let t = theirs.clone();
    j.set_hook(Some(Arc::new(move |step: &str| {
        if step == "after_plan" && !t.exists() {
            fs::write(&t, b"theirs").unwrap();
        }
    })));
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let made = j.relocate(&c, &f, &e.documents(), None).unwrap();
    j.set_hook(None);
    assert_eq!(read(&theirs), "theirs");
    assert_eq!(made.path, e.documents().join("a (2).pdf"));
    assert_eq!(read(&made.path), "mine");
    assert!(!f.exists());
    assert_eq!(j.change_count(c.run), 1);
    // And it goes back.
    j.undo_all(c.run).unwrap();
    assert_eq!(read(&f), "mine");
    assert_eq!(read(&theirs), "theirs");
}

#[test]
fn an_undo_does_not_replace_a_file_that_appears_at_the_last_moment() {
    let e = Env::new();
    let j = e.open();
    let f = e.file("Downloads/a.pdf", b"mine");
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let made = j.relocate(&c, &f, &e.documents(), None).unwrap();
    let t = f.clone();
    j.set_hook(Some(Arc::new(move |step: &str| {
        if step == "before_put_back" && !t.exists() {
            fs::write(&t, b"theirs").unwrap();
        }
    })));
    let r = j.undo_all(c.run).unwrap();
    j.set_hook(None);
    assert_eq!(r[0].1.line, LineState::Undone);
    assert_eq!(read(&f), "theirs");
    assert_eq!(read(&e.downloads().join("a (2).pdf")), "mine");
    assert!(!made.path.exists());
}

#[test]
fn without_one_step_renames_nothing_is_replaced_either() {
    // A disk that can't rename without replacing (exFAT, some shares).
    let e = Env::new();
    let j = e.open();
    j.set_failpoint(Some(Failpoint {
        name: "no_rename_excl".into(),
        nth: 1,
    }));
    let f = e.file("Downloads/a.pdf", b"mine");
    let (theirs, back) = (e.documents().join("a.pdf"), f.clone());
    let (t, b) = (theirs.clone(), back.clone());
    j.set_hook(Some(Arc::new(move |step: &str| {
        if step == "after_plan" && !t.exists() {
            fs::write(&t, b"theirs").unwrap();
        }
        if step == "before_put_back" && !b.exists() {
            fs::write(&b, b"other").unwrap();
        }
    })));
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let made = j.relocate(&c, &f, &e.documents(), None).unwrap();
    assert_eq!(read(&theirs), "theirs");
    assert_eq!(read(&made.path), "mine");
    j.undo_all(c.run).unwrap();
    assert_eq!(read(&back), "other");
    assert_eq!(read(&e.downloads().join("a (2).pdf")), "mine");
}

// ------------------------------------------ an undo leaves a changed file

#[test]
fn undoing_a_move_leaves_a_file_changed_since_in_an_app_run() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let a = e.file("Downloads/a.pdf", b"AAAA");
    let b = e.file("Downloads/b.pdf", b"BBBB");
    let k = e.file("Downloads/c.pdf", b"CCCC");
    let ma = j.relocate(&c, &a, &e.documents(), None).unwrap();
    let mb = j.relocate(&c, &b, &e.documents(), None).unwrap();
    j.relocate(&c, &k, &e.documents(), None).unwrap();
    // a.pdf grows; b.pdf keeps its size but is saved again later.
    fs::write(&ma.path, b"AAAA and more").unwrap();
    fs::write(&mb.path, b"bbbb").unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(100);
    fs::File::options()
        .write(true)
        .open(&mb.path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let r = j.undo_all(c.run).unwrap();
    let lines: Vec<LineState> = r.iter().map(|(_, x)| x.line).collect();
    assert_eq!(
        lines,
        [LineState::Undone, LineState::Conflict, LineState::Conflict]
    );
    assert_eq!(read(&k), "CCCC");
    assert!(ma.path.exists() && !a.exists(), "a.pdf stays where it is");
    assert!(mb.path.exists() && !b.exists(), "b.pdf stays where it is");
    // The person can still ask for it back.
    let id = j.entries(c.run)[0].id;
    let back = j
        .undo_line(c.run, id, true, Some(ConflictChoice::PutOriginalBack))
        .unwrap();
    assert_eq!(back.line, LineState::Undone);
    assert_eq!(read(&a), "AAAA and more");
}

#[test]
fn an_agent_run_keeps_todays_rule_for_moves() {
    let e = Env::new();
    let j = e.open();
    let c = agent_ctx();
    let a = e.file("Downloads/a.pdf", b"AAAA");
    let ma = j.relocate(&c, &a, &e.documents(), None).unwrap();
    fs::write(&ma.path, b"AAAA and more").unwrap();
    let r = j.undo_all(c.run).unwrap();
    assert_eq!(r[0].1.line, LineState::Undone);
    assert_eq!(read(&a), "AAAA and more");
}

/// A folder with a photo in it and one in a folder inside.
fn trip_folder(e: &Env, name: &str) -> PathBuf {
    e.file(&format!("Downloads/{name}/a.jpg"), b"AAAA");
    e.file(&format!("Downloads/{name}/sub/b.jpg"), b"BBBB");
    e.downloads().join(name)
}

fn later(p: &Path) {
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(100);
    fs::File::open(p).unwrap().set_modified(t).unwrap();
}

#[test]
fn undoing_a_folder_move_ignores_finders_ds_store() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let trip = trip_folder(&e, "Trip");
    let moved = j.relocate(&c, &trip, &e.documents(), None).unwrap().path;
    // Finder showed the folder and the one inside it.
    fs::write(moved.join(".DS_Store"), b"\0\0\0\x01Bud1").unwrap();
    fs::write(moved.join("sub/.DS_Store"), b"\0\0\0\x01Bud1").unwrap();
    later(&moved);
    later(&moved.join("sub"));
    let r = j.undo_all(c.run).unwrap();
    assert_eq!(r[0].1.line, LineState::Undone, "{r:?}");
    assert_eq!(read(&trip.join("sub/b.jpg")), "BBBB");
    assert!(!moved.exists());
}

#[test]
fn undoing_a_folder_move_leaves_a_folder_with_a_new_or_changed_file() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let (one, two, three) = (
        trip_folder(&e, "One"),
        trip_folder(&e, "Two"),
        trip_folder(&e, "Three"),
    );
    let m1 = j.relocate(&c, &one, &e.documents(), None).unwrap().path;
    let m2 = j.relocate(&c, &two, &e.documents(), None).unwrap().path;
    let m3 = j.relocate(&c, &three, &e.documents(), None).unwrap().path;
    // A new photo; a photo edited (bigger); a photo saved again, same size.
    fs::write(m1.join("sub/c.jpg"), b"C").unwrap();
    fs::write(m2.join("a.jpg"), b"AAAA, cropped").unwrap();
    fs::write(m3.join("sub/b.jpg"), b"bbbb").unwrap();
    later(&m3.join("sub/b.jpg"));
    let r = j.undo_all(c.run).unwrap();
    assert!(
        r.iter().all(|(_, x)| x.line == LineState::Conflict),
        "{r:?}"
    );
    for m in [&m1, &m2, &m3] {
        assert!(m.exists(), "{m:?} stays where it is");
    }
    assert!(!one.exists() && !two.exists() && !three.exists());
}

// ---------------------------------------------------------------- .DS_Store

#[test]
fn a_made_folder_holding_only_ds_store_counts_as_empty() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let a = e.file("Downloads/a.pdf", b"A");
    let folder = j
        .create(&c, &e.downloads(), "PDFs", Content::Folder)
        .unwrap()
        .path;
    j.relocate(&c, &a, &folder, None).unwrap();
    // Finder looked at the folder.
    fs::write(folder.join(".DS_Store"), b"\0\0\0\x01Bud1").unwrap();
    let r = j.undo_all(c.run).unwrap();
    assert!(r.iter().all(|(_, x)| x.line == LineState::Undone), "{r:?}");
    assert!(!folder.exists());
    assert_eq!(read(&a), "A");
    // A folder with anything else in it still stays.
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let folder = j
        .create(&c, &e.downloads(), "Photos", Content::Folder)
        .unwrap()
        .path;
    fs::write(folder.join(".DS_Store"), b"x").unwrap();
    fs::write(folder.join("trip.jpg"), b"x").unwrap();
    let r = j.undo_all(c.run).unwrap();
    assert_eq!(r[0].1.line, LineState::Conflict);
    assert!(folder.join("trip.jpg").exists());
}

// -------------------------------------------- a line cut short, a full disk

#[test]
fn a_half_written_last_line_is_cut_on_open() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let a = e.file("Downloads/a.pdf", b"A");
    j.relocate(&c, &a, &e.documents(), None).unwrap();
    drop(j);
    // A crash in the middle of a line.
    let p = e.run_file(c.run);
    let mut text = read(&p);
    text.push_str("{\"e\":\"entry\",\"entry\":{\"id\":\"3b2");
    fs::write(&p, text).unwrap();
    // The next agentd adds to the same run.
    let j = e.open();
    let b = e.file("Downloads/b.pdf", b"B");
    j.relocate(&ctx_of(&j, c.run), &b, &e.documents(), None)
        .unwrap();
    drop(j);
    let j = e.open();
    assert!(!j.meta(c.run).unwrap().damaged);
    assert_eq!(j.change_count(c.run), 2);
    assert!(j.open_notes.lock().unwrap().is_empty());
    j.undo_all(c.run).unwrap();
    assert_eq!(read(&a), "A");
    assert_eq!(read(&b), "B");
}

#[test]
fn a_full_disk_stops_cleanly() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap(); // line 1
    let a = e.file("Downloads/a.pdf", b"A");
    let b = e.file("Downloads/b.pdf", b"B");
    let k = e.file("Downloads/c.pdf", b"C");
    j.relocate(&c, &a, &e.documents(), None).unwrap(); // lines 2 and 3
    // b.pdf is moved, then the disk is full when that is written down.
    j.set_failpoint(Some(Failpoint {
        name: "append_half".into(),
        nth: 5,
    }));
    let r = j.relocate(&c, &b, &e.documents(), None);
    assert!(matches!(r, Err(JournalError::Io(_))), "{r:?}");
    j.set_failpoint(None);
    // Room again: the next change is written down whole.
    j.relocate(&c, &k, &e.documents(), None).unwrap();
    drop(j);
    let j = e.open();
    assert!(!j.meta(c.run).unwrap().damaged);
    assert!(j.open_notes.lock().unwrap().is_empty());
    let en = j.entries(c.run);
    assert_eq!(en.len(), 3, "no earlier record is lost");
    assert!(en.iter().all(|x| x.state == EntryState::Done), "{en:?}");
    let r = j.undo_all(c.run).unwrap();
    assert!(r.iter().all(|(_, x)| x.line == LineState::Undone), "{r:?}");
    for (p, s) in [(&a, "A"), (&b, "B"), (&k, "C")] {
        assert_eq!(read(p), s);
    }
}

/// The same on a real full disk: a 5 MB disk image (Macs in CI only).
#[cfg(target_os = "macos")]
#[test]
fn a_full_disk_stops_cleanly_on_a_small_disk_image() {
    use std::io::Write;
    if std::env::var_os("CI").is_none() {
        eprintln!("skipped: this one runs on Macs in CI");
        return;
    }
    struct Detach(PathBuf);
    impl Drop for Detach {
        fn drop(&mut self) {
            let _ = Command::new("hdiutil")
                .args(["detach", "-force"])
                .arg(&self.0)
                .status();
        }
    }
    let t = tempfile::tempdir().unwrap();
    let img = t.path().join("small.dmg");
    let mnt = t.path().join("mnt");
    fs::create_dir(&mnt).unwrap();
    let ok = |c: &mut Command| assert!(c.status().unwrap().success(), "{c:?}");
    ok(Command::new("hdiutil")
        .args([
            "create",
            "-quiet",
            "-size",
            "5m",
            "-fs",
            "HFS+",
            "-volname",
            "JournalTest",
        ])
        .arg(&img));
    ok(Command::new("hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-mountpoint"])
        .arg(&mnt)
        .arg(&img));
    let _detach = Detach(mnt.clone());
    let root = mnt.canonicalize().unwrap();
    let home = root.join("home");
    let (down, docs) = (home.join("Downloads"), home.join("Documents"));
    fs::create_dir_all(&down).unwrap();
    fs::create_dir_all(&docs).unwrap();
    for n in NAMES {
        fs::write(down.join(n), n).unwrap();
    }
    let open = || {
        Journal::open(root.join("journal"))
            .unwrap()
            .with_home(home.clone())
            .with_limits(Limits {
                free_tenth: false,
                ..Limits::default()
            })
    };
    let j = open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    j.relocate(&c, &down.join("a.pdf"), &docs, None).unwrap();
    // Fill the disk.
    let filler = root.join("filler");
    {
        let mut f = fs::File::create(&filler).unwrap();
        let chunk = vec![0u8; 4096];
        while f.write_all(&chunk).is_ok() {}
        let _ = f.sync_all();
    }
    // Each move now either works or stops; neither may hurt the record.
    for n in ["b.pdf", "c.pdf"] {
        let _ = j.relocate(&c, &down.join(n), &docs, None);
    }
    drop(j);
    fs::remove_file(&filler).unwrap();
    let j = open();
    assert!(!j.meta(c.run).unwrap().damaged);
    assert!(j.open_notes.lock().unwrap().is_empty());
    assert_eq!(j.entries(c.run)[0].state, EntryState::Done);
    for n in NAMES {
        let places = [down.join(n), docs.join(n)];
        assert_eq!(places.iter().filter(|p| p.exists()).count(), 1, "{n}");
    }
    j.undo_all(c.run).unwrap();
    for n in NAMES {
        assert_eq!(read(&down.join(n)), n);
    }
}

// ------------------------------------------------------------ crash safety

/// Run in a child process by
/// `a_crash_between_link_and_unlink_while_putting_back_leaves_one_name`:
/// moves a file and puts it back on a disk without one-step renames.
#[test]
fn putback_child() {
    let Some(root) = std::env::var_os("JOURNAL_APP_PUTBACK_CHILD") else {
        return;
    };
    let root = PathBuf::from(root);
    let home = root.join("home").canonicalize().unwrap();
    let j = Journal::open(root.join("journal"))
        .unwrap()
        .with_home(home.clone())
        .with_limits(Limits {
            free_tenth: false,
            ..Limits::default()
        });
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    j.relocate(
        &c,
        &home.join("Downloads/a.pdf"),
        &home.join("Documents"),
        None,
    )
    .unwrap();
    j.undo_all(c.run).unwrap();
    fs::write(root.join("finished"), b"").unwrap();
}

#[test]
fn a_crash_between_link_and_unlink_while_putting_back_leaves_one_name() {
    let e = Env::new();
    let a = e.file("Downloads/a.pdf", b"A");
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "putback_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("JOURNAL_APP_PUTBACK_CHILD", e.dir.path())
        // The second link is the put-back's.
        .env("PIKKO_JOURNAL_FAILPOINT", "no_rename_excl,after_link:2")
        .output()
        .unwrap();
    assert!(!out.status.success(), "the child was stopped");
    assert!(!e.dir.path().join("finished").exists());
    let names = |e: &Env| -> Vec<PathBuf> {
        [
            a.clone(),
            e.documents().join("a.pdf"),
            e.downloads().join("a (2).pdf"),
        ]
        .into_iter()
        .filter(|p| p.exists())
        .collect()
    };
    let j = e.open();
    assert_eq!(names(&e).len(), 1, "one name: {:?}", names(&e));
    let run = j.app_runs()[0].run;
    j.undo_all(run).unwrap();
    assert_eq!(names(&e), std::slice::from_ref(&a));
    assert_eq!(read(&a), "A");
}

/// Run in a child process by `a_crash_after_each_step_recovers`: tidies
/// three files into a new folder, then undoes it all. A failpoint from the
/// environment kills it on the way.
#[test]
fn crash_child() {
    let Some(root) = std::env::var_os("JOURNAL_APP_CHILD") else {
        return;
    };
    let root = PathBuf::from(root);
    let home = root.join("home").canonicalize().unwrap();
    let j = Journal::open(root.join("journal"))
        .unwrap()
        .with_home(home.clone())
        .with_limits(Limits {
            free_tenth: false,
            ..Limits::default()
        });
    let down = home.join("Downloads");
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let pdfs = j.create(&c, &down, "PDFs", Content::Folder).unwrap().path;
    for n in NAMES {
        j.relocate(&c, &down.join(n), &pdfs, None).unwrap();
    }
    j.undo_all(c.run).unwrap();
    fs::write(root.join("finished"), b"").unwrap();
}

#[test]
fn a_crash_after_each_step_recovers() {
    let steps = [
        "after_plan:1",
        "after_plan:3",
        "after_apply:1",
        "after_apply:4",
        "after_undo:1",
        "after_undo:3",
        "append_half:2",
        "append_half:4",
        "append_half:9",
    ];
    for step in steps {
        let e = Env::new();
        for n in NAMES {
            e.file(&format!("Downloads/{n}"), n.as_bytes());
        }
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_child", "--nocapture", "--test-threads=1"])
            .env("JOURNAL_APP_CHILD", e.dir.path())
            .env("PIKKO_JOURNAL_FAILPOINT", step)
            .output()
            .unwrap();
        assert!(!out.status.success(), "the child was stopped at {step}");
        assert!(!e.dir.path().join("finished").exists(), "at {step}");
        let pdfs = e.downloads().join("PDFs");
        let j = e.open();
        assert!(j.open_notes.lock().unwrap().is_empty(), "at {step}");
        for n in NAMES {
            let places = [e.downloads().join(n), pdfs.join(n)];
            let here: Vec<&PathBuf> = places.iter().filter(|p| p.exists()).collect();
            assert_eq!(here.len(), 1, "{n} at {step}");
            assert_eq!(read(here[0]), n, "{n} at {step}");
        }
        // The run goes on after the restart, and undo puts everything back.
        let runs = j.app_runs();
        assert!(runs.len() <= 1, "at {step}");
        if let Some(m) = runs.first() {
            assert!(!m.damaged, "at {step}");
            let more = e.file("Downloads/later.txt", b"L");
            j.relocate(&ctx_of(&j, m.run), &more, &e.documents(), None)
                .unwrap();
            drop(j);
            let j = e.open();
            assert!(!j.meta(m.run).unwrap().damaged, "at {step}");
            let r = j.undo_all(m.run).unwrap();
            assert!(
                r.iter().all(|(_, x)| x.line == LineState::Undone),
                "at {step}: {r:?}"
            );
        }
        for n in NAMES {
            assert_eq!(read(&e.downloads().join(n)), n, "{n} at {step}");
        }
        assert!(!pdfs.exists(), "at {step}");
    }
}

// ---------------------------------------------- no reviews for app runs

#[test]
fn app_runs_have_no_review_nudge_or_30_day_drop() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let a = e.file("Downloads/a.pdf", b"A");
    j.relocate(&c, &a, &e.documents(), None).unwrap();
    let note = j
        .create(&c, &e.downloads(), "note.txt", Content::Text(b"hi"))
        .unwrap();
    e.advance(15);
    let s = j.sweep();
    assert!(s.nudges.is_empty(), "no nudge");
    e.advance(46);
    let s = j.sweep();
    assert!(s.closed_kept.is_empty(), "no review to close");
    assert_eq!(j.meta(c.run).unwrap().review, ReviewStatus::Open);
    // The note is put back: it is set aside, and let go 30 days later.
    let r = j.undo_line(c.run, note.entry, false, None).unwrap();
    assert_eq!(r.line, LineState::Undone);
    let aside = j
        .entries(c.run)
        .iter()
        .find(|x| x.id == note.entry)
        .and_then(|x| x.retained.clone())
        .unwrap();
    assert!(aside.exists());
    e.advance(31);
    let s = j.sweep();
    assert!(s.purged.is_empty());
    assert!(!aside.exists(), "what the undo set aside is let go");
    // The move holds no copy, so it can still be put back.
    assert!(j.meta(c.run).is_some());
    let r = j.undo_all(c.run).unwrap();
    assert_eq!(r[0].1.line, LineState::Undone);
    assert_eq!(read(&a), "A");
}

#[test]
fn clearing_the_undo_history_keeps_app_runs() {
    let e = Env::new();
    let j = e.open();
    let c = j.begin_app_run("Tidy Downloads").unwrap();
    let a = e.file("Downloads/a.pdf", b"A");
    let b = e.file("Downloads/b.pdf", b"B");
    let ma = j.relocate(&c, &a, &e.documents(), None).unwrap();
    j.relocate(&c, &b, &e.documents(), None).unwrap();
    fs::write(&ma.path, b"A, changed").unwrap();
    j.undo_all(c.run).unwrap();
    // An answered agent run beside it is cleared as before.
    let g = agent_ctx();
    let k = e.file("Downloads/c.pdf", b"C");
    j.relocate(&g, &k, &e.documents(), None).unwrap();
    j.accept(g.run).unwrap();
    j.clear_answered();
    assert!(j.meta(g.run).is_none());
    assert!(j.meta(c.run).is_some());
    let r = j
        .undo_line(c.run, ma.entry, true, Some(ConflictChoice::PutOriginalBack))
        .unwrap();
    assert_eq!(r.line, LineState::Undone);
    assert_eq!(read(&a), "A, changed");
}
