//! Finding files by name in the folders the person allowed: what is found,
//! what is never looked at, and that names stay with the app that asked.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use pikko_agent::app::{AppPart, Found, NameIndex};
use pikko_agent::ipc::{AppReply, AppRequest, Folder, Request, Response};
use pikko_agent::lock::LockWatch;
use pikko_agent::model::{ChatClient, ModelChooser, ModelError, Msg, Reply, SpendTracker};
use pikko_agent::secrets::MemoryStore;
use pikko_agent::service::Service;
use pikko_agent::undo::FallbackUndo;
use pikko_agent::{Executor, Policy, Registry};
use serde_json::Value;

struct NoModel;

#[async_trait]
impl ChatClient for NoModel {
    async fn chat(&self, _: &[Msg], _: &[Value]) -> Result<Reply, ModelError> {
        Err(ModelError::Unreachable)
    }
}

struct Unlocked;

impl LockWatch for Unlocked {
    fn locked(&self) -> bool {
        false
    }
}

/// agentd with the app part, on `dir/home` and `dir/config`.
fn with_app(dir: &Path) -> Service {
    let chooser = ModelChooser::new(
        Arc::new(NoModel),
        "http://127.0.0.1:1/v1".into(),
        "m".into(),
        Arc::new(MemoryStore::default()),
        Arc::new(SpendTracker::new(5.0)),
    );
    let undo = FallbackUndo::new(dir.join("staging"));
    Service::new(
        Executor::new(Policy::defaults(), Registry::default(), Box::new(undo)),
        chooser,
        Arc::new(Unlocked),
    )
    .with_app(AppPart::new(dir.join("home"), dir.join("config")))
}

async fn app(svc: &Service, op: AppRequest) -> AppReply {
    match svc.handle(Request::App(op)).await {
        Response::App(reply) => reply,
        other => panic!("not an app reply: {other:?}"),
    }
}

async fn set_folders(svc: &Service, folders: &[Folder]) {
    let folders = folders.to_vec();
    assert_eq!(
        app(svc, AppRequest::SetFolders { folders }).await,
        AppReply::Ok
    );
}

/// `Search` as the app sends it: the files and the folders refused.
async fn search(svc: &Service, seq: u64, query: &str) -> (Vec<String>, bool, Vec<Folder>) {
    let query = query.into();
    match app(svc, AppRequest::Search { seq, query }).await {
        AppReply::Found {
            seq: back,
            files,
            ready,
            refused,
            ask,
        } => {
            assert_eq!(back, seq);
            assert_eq!(ask, None, "no job is recognised yet");
            (names(&files), ready, refused)
        }
        other => panic!("not found: {other:?}"),
    }
}

/// Opens the bar (`State`), then searches until the names have been read.
async fn search_when_ready(svc: &Service, query: &str) -> (Vec<String>, Vec<Folder>) {
    app(svc, AppRequest::State).await;
    let started = Instant::now();
    for seq in 1.. {
        let (files, ready, refused) = search(svc, seq, query).await;
        if ready {
            return (files, refused);
        }
        assert!(started.elapsed() < Duration::from_secs(10), "never ready");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    unreachable!()
}

fn names(files: &[pikko_agent::ipc::FileHit]) -> Vec<String> {
    files
        .iter()
        .map(|f| {
            let name = Path::new(&f.path).file_name().unwrap();
            name.to_string_lossy().into_owned()
        })
        .collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// A file changed `age` seconds ago, with its folders.
fn file(path: &Path, age: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let f = std::fs::File::create(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(age))
        .unwrap();
}

fn home(dir: &Path) -> PathBuf {
    dir.join("home")
}

/// An index of these folders of `dir/home`, read once.
fn index(dir: &Path, folders: &[Folder]) -> NameIndex {
    let index = NameIndex::default();
    let home = home(dir);
    index.refresh(folders.iter().map(|f| (*f, home.join(f.name()))).collect());
    index
}

fn find(index: &NameIndex, query: &str) -> Vec<String> {
    let found = index.find(query, 8);
    assert!(found.ready);
    names(&found.files)
}

#[test]
fn two_words_match_across_dashes() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Downloads");
    file(&d.join("Rental contract 2026.docx"), 10);
    file(&d.join("rental-contract-signed.pdf"), 20);
    file(&d.join("rentals.txt"), 5);
    file(&d.join("contract.pdf"), 5);
    file(&d.join("holiday photos.zip"), 5);
    let index = index(dir.path(), &[Folder::Downloads]);
    assert_eq!(
        find(&index, "rental contract"),
        ["Rental contract 2026.docx", "rental-contract-signed.pdf"]
    );
    assert_eq!(
        find(&index, "RENTAL-Contract"),
        ["Rental contract 2026.docx", "rental-contract-signed.pdf"],
        "the words are read the same way in the question"
    );
    let hit = &index.find("signed", 8).files[0];
    assert_eq!(Path::new(&hit.path), d.join("rental-contract-signed.pdf"));
    assert_eq!(hit.size, Some(0));
    assert!(hit.modified.is_some());
}

#[test]
fn words_that_start_come_first_then_the_newest() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Documents");
    file(&d.join("subcontract.pdf"), 1);
    // The last byte of "ą" isn't a space, though read alone it would be one.
    file(&d.join("zącontract.pdf"), 2);
    file(&d.join("contract old.pdf"), 300);
    file(&d.join("contract new.pdf"), 30);
    file(&d.join("street party.docx"), 1);
    let index = index(dir.path(), &[Folder::Documents]);
    assert_eq!(
        find(&index, "contract"),
        [
            "contract new.pdf",
            "contract old.pdf",
            "subcontract.pdf",
            "zącontract.pdf"
        ]
    );
    for nothing in ["", "   ", " - . "] {
        assert_eq!(find(&index, nothing), Vec::<String>::new(), "{nothing:?}");
    }
    assert_eq!(find(&index, "contract garden"), Vec::<String>::new());
}

#[test]
fn eight_results_at_most() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Desktop");
    for i in 0..12 {
        file(&d.join(format!("holiday {i}.jpg")), 100 + i);
    }
    let index = index(dir.path(), &[Folder::Desktop]);
    let found = find(&index, "holiday");
    assert_eq!(found.len(), 8);
    assert_eq!(found[0], "holiday 0.jpg", "the newest first");
    assert_eq!(index.find("holiday", 3).files.len(), 3);
}

#[tokio::test]
async fn only_allowed_folders() {
    let dir = tempfile::tempdir().unwrap();
    let h = home(dir.path());
    file(&h.join("Pictures/rental flat.jpg"), 1);
    file(&h.join("Documents/rental contract.pdf"), 1);
    file(&h.join("Downloads/rental contract signed.pdf"), 1);
    file(&h.join("rental notes.txt"), 1);
    let svc = with_app(dir.path());
    set_folders(&svc, &[Folder::Downloads]).await;
    let (files, refused) = search_when_ready(&svc, "rental").await;
    assert_eq!(files, ["rental contract signed.pdf"]);
    assert_eq!(refused, vec![]);
}

#[tokio::test]
async fn a_folder_taken_away_is_not_searched() {
    let dir = tempfile::tempdir().unwrap();
    let h = home(dir.path());
    file(&h.join("Documents/rental contract.pdf"), 1);
    file(&h.join("Downloads/rental contract signed.pdf"), 1);
    let svc = with_app(dir.path());
    set_folders(&svc, &[Folder::Downloads, Folder::Documents]).await;
    let (files, _) = search_when_ready(&svc, "rental").await;
    assert_eq!(
        sorted(files),
        ["rental contract signed.pdf", "rental contract.pdf"]
    );
    // Not even the names read before it was taken away.
    set_folders(&svc, &[Folder::Downloads]).await;
    let (files, _, _) = search(&svc, 99, "rental").await;
    assert_eq!(files, ["rental contract signed.pdf"]);
    let (files, _) = search_when_ready(&svc, "rental").await;
    assert_eq!(files, ["rental contract signed.pdf"]);
    set_folders(&svc, &[]).await;
    let (files, _, _) = search(&svc, 100, "rental").await;
    assert_eq!(files, Vec::<String>::new());
}

#[test]
fn hidden_files_and_package_insides_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Downloads");
    file(&d.join(".rental.pdf"), 1);
    file(&d.join(".old/rental contract.pdf"), 1);
    file(&d.join("Trip.app/Contents/rental.txt"), 1);
    file(&d.join("Rome.photoslibrary/rental.jpg"), 1);
    file(&d.join("trips/2026/rental car.pdf"), 1);
    let index = index(dir.path(), &[Folder::Downloads]);
    assert_eq!(find(&index, "rental"), ["rental car.pdf"]);
    assert_eq!(sorted(find(&index, "trip")), ["Trip.app", "trips"]);
    assert_eq!(find(&index, "contents"), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn links_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Downloads");
    file(&d.join("rental contract.pdf"), 1);
    std::os::unix::fs::symlink("/", d.join("everything")).unwrap();
    std::os::unix::fs::symlink(&d, d.join("again")).unwrap();
    std::os::unix::fs::symlink(d.join("rental contract.pdf"), d.join("rental link.pdf")).unwrap();
    let started = Instant::now();
    let index = index(dir.path(), &[Folder::Downloads]);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(find(&index, "rental"), ["rental contract.pdf"]);
    for elsewhere in ["everything", "again", "usr", "etc", "bin", "tmp"] {
        assert_eq!(find(&index, elsewhere), Vec::<String>::new(), "{elsewhere}");
    }
}

#[test]
fn accents_tamil_and_emoji_match() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Documents");
    // "résumé" with split accents, as older Mac disks keep it.
    file(&d.join("re\u{301}sume\u{301}.pdf"), 1);
    file(&d.join("வாடகை ஒப்பந்தம்.pdf"), 1);
    file(&d.join("🎉 street party.docx"), 1);
    let index = index(dir.path(), &[Folder::Documents]);
    assert_eq!(
        find(&index, "r\u{e9}sum\u{e9}"),
        ["re\u{301}sume\u{301}.pdf"]
    );
    assert_eq!(
        find(&index, "R\u{c9}SUM\u{c9}"),
        ["re\u{301}sume\u{301}.pdf"]
    );
    assert_eq!(find(&index, "ஒப்பந்தம்"), ["வாடகை ஒப்பந்தம்.pdf"]);
    assert_eq!(find(&index, "🎉"), ["🎉 street party.docx"]);
}

/// "வாடகை" and "ஒப்பந்தம்" are one word each: no new word starts after the
/// vowel sign of "வா" or the pulli of "ஒப்". So "டகை" and "பந்தம்" are
/// inside them, and a name where they start a word comes first even though
/// it is older.
#[test]
fn tamil_words_are_not_split_at_vowel_signs() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Documents");
    file(&d.join("வாடகை ஒப்பந்தம்.pdf"), 1);
    file(&d.join("டகை குறிப்பு.pdf"), 600);
    file(&d.join("பந்தம் குறிப்பு.pdf"), 600);
    let index = index(dir.path(), &[Folder::Documents]);
    assert_eq!(find(&index, "டகை"), ["டகை குறிப்பு.pdf", "வாடகை ஒப்பந்தம்.pdf"]);
    assert_eq!(
        find(&index, "பந்தம்"),
        ["பந்தம் குறிப்பு.pdf", "வாடகை ஒப்பந்தம்.pdf"]
    );
}

#[cfg(unix)]
#[test]
fn a_refused_folder_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let h = home(dir.path());
    file(&h.join("Downloads/rental contract.pdf"), 1);
    file(&h.join("Documents/rental flat.pdf"), 1);
    file(&h.join("Desktop/shut/rental car.pdf"), 1);
    let shut = [h.join("Documents"), h.join("Desktop/shut")];
    for d in &shut {
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    struct Reopen<'a>(&'a [PathBuf]);
    impl Drop for Reopen<'_> {
        fn drop(&mut self) {
            for d in self.0 {
                let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755));
            }
        }
    }
    let _reopen = Reopen(&shut);
    if std::fs::read_dir(&shut[0]).is_ok() {
        eprintln!("skipped: this user can open any folder");
        return;
    }
    let index = index(dir.path(), &Folder::ALL);
    let found = index.find("rental", 8);
    assert_eq!(names(&found.files), ["rental contract.pdf"]);
    // Only an allowed folder itself is named; a folder inside one is passed.
    assert_eq!(found.refused, vec![Folder::Documents]);
    assert_eq!(index.find("shut", 8).refused, vec![Folder::Documents]);
}

#[test]
fn a_folder_that_is_not_there_is_not_refused() {
    let dir = tempfile::tempdir().unwrap();
    file(&home(dir.path()).join("Desktop/street party.docx"), 1);
    let index = index(dir.path(), &Folder::ALL);
    let found = index.find("party", 8);
    assert_eq!(names(&found.files), ["street party.docx"]);
    assert_eq!(found.refused, vec![]);
}

#[test]
fn a_file_gone_since_the_index_is_not_shown() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Downloads");
    for i in 0..10 {
        file(&d.join(format!("holiday {i}.jpg")), 10 + i);
    }
    let index = index(dir.path(), &[Folder::Downloads]);
    std::fs::remove_file(d.join("holiday 0.jpg")).unwrap();
    std::fs::remove_file(d.join("holiday 4.jpg")).unwrap();
    let found = find(&index, "holiday");
    assert_eq!(
        found,
        (1..10)
            .filter(|i| *i != 4)
            .map(|i| format!("holiday {i}.jpg"))
            .collect::<Vec<_>>()
    );
}

/// A big folder emptied since the names were read must not mean a look at
/// every name: at most four per file shown, and then fewer are shown.
#[test]
fn gone_files_are_looked_for_at_most_four_times_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let d = home(dir.path()).join("Downloads");
    for i in 0..40 {
        file(&d.join(format!("holiday {i}.jpg")), 10 + i);
    }
    let index = index(dir.path(), &[Folder::Downloads]);
    for i in 0..32 {
        std::fs::remove_file(d.join(format!("holiday {i}.jpg"))).unwrap();
    }
    assert_eq!(find(&index, "holiday"), Vec::<String>::new());
    // One more allowed look reaches the first file still there.
    std::fs::remove_file(d.join("holiday 39.jpg")).unwrap();
    assert_eq!(index.find("holiday", 9).files.len(), 4);
}

#[test]
fn nothing_is_ready_before_the_names_are_read() {
    let index = NameIndex::default();
    assert_eq!(
        index.find("rental", 8),
        Found {
            files: vec![],
            ready: false,
            refused: vec![],
        }
    );
    index.refresh(vec![]);
    assert!(index.find("rental", 8).ready);
}

#[test]
fn deep_folders_stop_at_twelve() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = home(dir.path()).join("Documents");
    for level in 1..=13 {
        file(&d.join(format!("level {level}.txt")), 1);
        d = d.join(format!("in {level}"));
    }
    let index = index(dir.path(), &[Folder::Documents]);
    assert_eq!(find(&index, "level 12"), ["level 12.txt"]);
    assert_eq!(find(&index, "level 13"), Vec::<String>::new());
}

/// Release build only: `cargo test --release ... -- --include-ignored`.
/// Timed as the app asks: `Search` through agentd, on a runtime with one
/// thread as agentd's, with all three folders allowed.
#[tokio::test]
#[ignore]
async fn a_big_folder_answers_fast() {
    let dir = tempfile::tempdir().unwrap();
    let h = home(dir.path());
    let d = h.join("Downloads");
    let words = ["holiday", "rental", "street", "party", "photo", "contract"];
    for group in 0..100 {
        let folder = d.join(format!("{} {group}", words[group % words.len()]));
        std::fs::create_dir_all(&folder).unwrap();
        for i in 0..1_000 {
            let a = words[i % words.len()];
            let b = words[(i / words.len() + group) % words.len()];
            std::fs::File::create(folder.join(format!("{a} {b} {group}-{i}.pdf"))).unwrap();
        }
    }
    file(&h.join("Documents/rental contract.pdf"), 1);
    file(&h.join("Desktop/street party.docx"), 1);
    let svc = with_app(dir.path());
    set_folders(&svc, &Folder::ALL).await;
    search_when_ready(&svc, "rental").await;
    let queries = [
        "rental contract",
        "p",
        "par",
        "ty",
        "street 42-17",
        "nowhere",
    ];
    let mut seq = 1_000;
    for query in queries {
        seq += 1;
        search(&svc, seq, query).await;
        let started = Instant::now();
        let (files, ready, _) = search(&svc, seq, query).await;
        let took = started.elapsed();
        assert!(took < Duration::from_millis(30), "{query:?} took {took:?}");
        assert!(ready);
        if query != "nowhere" {
            assert!(!files.is_empty(), "{query:?}");
        }
    }
    // Every name was read: one from the last folder is found by its own words.
    let last = format!(
        "{} {} 99-999.pdf",
        words[999 % 6],
        words[(999 / 6 + 99) % 6]
    );
    let (files, _, _) = search(&svc, 1, &last).await;
    assert!(files.contains(&last), "{last}");

    // Emptied since the names were read: still quick, and nothing gone shown.
    std::fs::remove_dir_all(&d).unwrap();
    for query in queries {
        seq += 1;
        let started = Instant::now();
        let (files, _, _) = search(&svc, seq, query).await;
        let took = started.elapsed();
        assert!(
            took < Duration::from_millis(30),
            "emptied: {query:?} took {took:?}"
        );
        assert!(
            files
                .iter()
                .all(|f| !f.ends_with(".pdf") || f == "rental contract.pdf")
        );
    }
}

#[tokio::test]
async fn file_names_never_reach_subscribers() {
    let dir = tempfile::tempdir().unwrap();
    file(&home(dir.path()).join("Downloads/rental contract.pdf"), 1);
    let svc = with_app(dir.path());
    let mut rx = svc.events.subscribe();
    set_folders(&svc, &[Folder::Downloads]).await;
    let (files, _) = search_when_ready(&svc, "rental").await;
    assert_eq!(files, ["rental contract.pdf"]);
    tokio::time::sleep(Duration::from_millis(200)).await;
    match rx.try_recv() {
        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {}
        other => panic!("a subscriber heard {other:?}"),
    }
}
