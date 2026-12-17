//! The Mac app's part of agentd: the folders it may use, what `State` says,
//! and what it answers for the jobs that aren't built yet.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

use async_trait::async_trait;
use pikko_agent::app::{AppPart, Practice};
use pikko_agent::ipc::{
    AppJob, AppProblem, AppReply, AppRequest, AppState, Folder, Request, Response, Where,
};
use pikko_agent::lock::LockWatch;
use pikko_agent::model::{ChatClient, ModelChooser, ModelError, Msg, Reply, SpendTracker};
use pikko_agent::secrets::{MemoryStore, SecretError, SecretStore};
use pikko_agent::service::Service;
use pikko_agent::undo::FallbackUndo;
use pikko_agent::{Executor, Policy, Registry};
use serde_json::Value;
use uuid::Uuid;

struct NoModel;

#[async_trait]
impl ChatClient for NoModel {
    async fn chat(&self, _: &[Msg], _: &[Value]) -> Result<Reply, ModelError> {
        Err(ModelError::Unreachable)
    }
}

#[derive(Default)]
struct Switch(AtomicBool);

impl LockWatch for Switch {
    fn locked(&self) -> bool {
        self.0.load(SeqCst)
    }
}

/// Has a key, and counts how often somebody reads it.
#[derive(Default)]
struct CountingStore {
    reads: AtomicUsize,
}

impl SecretStore for CountingStore {
    fn get(&self, _: &str) -> Option<String> {
        self.reads.fetch_add(1, SeqCst);
        Some("practice-key".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Ok(())
    }
    fn has(&self, _: &str) -> bool {
        true
    }
}

/// A store that takes far too long to say whether it has the key.
struct StuckStore;

impl SecretStore for StuckStore {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Ok(())
    }
    fn has(&self, _: &str) -> bool {
        std::thread::sleep(std::time::Duration::from_secs(2));
        true
    }
}

fn plain(dir: &Path, secrets: Arc<dyn SecretStore>, cap: f64, lock: Arc<Switch>) -> Service {
    let chooser = ModelChooser::new(
        Arc::new(NoModel),
        "http://127.0.0.1:1/v1".into(),
        "m".into(),
        secrets,
        Arc::new(SpendTracker::new(cap)),
    );
    let undo = FallbackUndo::new(dir.join("staging"));
    Service::new(
        Executor::new(Policy::defaults(), Registry::default(), Box::new(undo)),
        chooser,
        lock,
    )
}

/// agentd with the app part, on `dir/home` and `dir/config`.
fn with_app(dir: &Path, secrets: Arc<dyn SecretStore>) -> Service {
    plain(dir, secrets, 5.0, Arc::default()).with_app(app_part(dir))
}

fn app_part(dir: &Path) -> AppPart {
    AppPart::new(dir.join("home"), dir.join("config"))
}

async fn app(svc: &Service, op: AppRequest) -> AppReply {
    match svc.handle(Request::App(op)).await {
        Response::App(reply) => reply,
        other => panic!("not an app reply: {other:?}"),
    }
}

async fn state(svc: &Service) -> AppState {
    match app(svc, AppRequest::State).await {
        AppReply::State(s) => s,
        other => panic!("not a state: {other:?}"),
    }
}

async fn set_folders(svc: &Service, folders: &[Folder]) -> AppReply {
    let folders = folders.to_vec();
    app(svc, AppRequest::SetFolders { folders }).await
}

#[tokio::test]
async fn folders_start_unchosen_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_app(dir.path(), Arc::new(MemoryStore::default()));
    assert_eq!(state(&svc).await.folders, None, "never chosen");
    assert_eq!(set_folders(&svc, &[Folder::Downloads]).await, AppReply::Ok);
    assert_eq!(state(&svc).await.folders, Some(vec![Folder::Downloads]));
    assert!(dir.path().join("config/app.json").is_file());

    let again = with_app(dir.path(), Arc::new(MemoryStore::default()));
    assert_eq!(state(&again).await.folders, Some(vec![Folder::Downloads]));
    // Choosing none is a choice too, and it is kept as one.
    assert_eq!(set_folders(&again, &[]).await, AppReply::Ok);
    let third = with_app(dir.path(), Arc::new(MemoryStore::default()));
    assert_eq!(state(&third).await.folders, Some(vec![]));
}

#[tokio::test]
async fn a_damaged_folder_file_means_no_folders() {
    let damaged: [&[u8]; 6] = [
        b"{\"folders\":[\"downl",
        b"",
        b"{}",
        b"{\"folders\":null}",
        b"{\"folders\":[\"downloads\",\"everything\"]}",
        b"\xff\xfe",
    ];
    for bytes in damaged {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/app.json"), bytes).unwrap();
        let part = app_part(dir.path());
        assert_eq!(part.allowed(), vec![], "{bytes:?}");
        let svc = plain(
            dir.path(),
            Arc::new(MemoryStore::default()),
            5.0,
            Arc::default(),
        )
        .with_app(part);
        assert_eq!(state(&svc).await.folders, Some(vec![]), "{bytes:?}");
        // Choosing again puts it right.
        assert_eq!(set_folders(&svc, &[Folder::Desktop]).await, AppReply::Ok);
        let again = with_app(dir.path(), Arc::new(MemoryStore::default()));
        assert_eq!(state(&again).await.folders, Some(vec![Folder::Desktop]));
    }
}

#[tokio::test]
async fn folders_that_could_not_be_saved_stay_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the settings folder should be: nothing can be saved in it.
    std::fs::write(dir.path().join("config"), b"").unwrap();
    let svc = with_app(dir.path(), Arc::new(MemoryStore::default()));
    let before = state(&svc).await.folders;
    match set_folders(&svc, &[Folder::Downloads]).await {
        AppReply::Problem {
            problem, message, ..
        } => {
            assert_eq!(problem, AppProblem::SaveFailed);
            assert_eq!(
                message,
                "I couldn't save which folders I may use, so nothing has changed."
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(state(&svc).await.folders, before);
}

#[tokio::test]
async fn allowed_folders_are_the_chosen_ones_and_where_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let part = app_part(dir.path());
    assert_eq!(part.allowed(), vec![], "nothing before a choice");
    let svc = plain(
        dir.path(),
        Arc::new(MemoryStore::default()),
        5.0,
        Arc::default(),
    )
    .with_app(part);
    // Named twice and in another order: one of each, in the usual order.
    set_folders(&svc, &[Folder::Desktop, Folder::Downloads, Folder::Desktop]).await;
    let home = dir.path().join("home");
    assert_eq!(
        svc.app.as_ref().unwrap().allowed(),
        vec![
            (Folder::Downloads, home.join("Downloads")),
            (Folder::Desktop, home.join("Desktop")),
        ]
    );
    assert_eq!(Folder::Documents.name(), "Documents");
}

#[tokio::test]
async fn state_never_reads_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(CountingStore::default());
    let svc = with_app(dir.path(), store.clone());
    let s = state(&svc).await;
    assert!(s.cloud_key);
    assert_eq!(store.reads.load(SeqCst), 0, "the key was read");
}

#[tokio::test]
async fn state_does_not_wait_for_a_stuck_key_store() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_app(dir.path(), Arc::new(StuckStore));
    let started = std::time::Instant::now();
    let s = state(&svc).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert!(!s.cloud_key);
}

#[tokio::test]
async fn state_says_what_is_set_and_leaves_the_rest_open() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_app(dir.path(), Arc::new(MemoryStore::default()));
    svc.chooser.set_device_only(true);
    svc.chooser.set_spend_cap(12.0);
    assert_eq!(
        state(&svc).await,
        AppState {
            folders: None,
            question: None,
            write: None,
            write_problem: None,
            device_only: true,
            cloud_key: false,
            cap_usd_per_month: 12.0,
            running: None,
        }
    );
}

/// JSON has no infinity: it would arrive as `null`, which the app can't read.
#[tokio::test]
async fn a_limit_without_end_can_still_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let svc = plain(
        dir.path(),
        Arc::new(MemoryStore::default()),
        f64::INFINITY,
        Arc::default(),
    )
    .with_app(app_part(dir.path()));
    let sent = svc.handle(Request::App(AppRequest::State)).await;
    let line = serde_json::to_string(&sent).unwrap();
    assert_eq!(serde_json::from_str::<Response>(&line).unwrap(), sent);
}

#[tokio::test]
async fn app_is_listed_in_features_only_when_on() {
    let dir = tempfile::tempdir().unwrap();
    let without = plain(
        dir.path(),
        Arc::new(MemoryStore::default()),
        5.0,
        Arc::default(),
    );
    let listed = |features: Vec<String>| features.iter().any(|f| f == "app");
    assert!(!listed(without.status().await.features));
    let with = with_app(dir.path(), Arc::new(MemoryStore::default()));
    let features = with.status().await.features;
    assert!(listed(features.clone()));
    // Those come with the jobs themselves.
    for later in ["app_tidy", "app_write", "app_question"] {
        assert!(!features.iter().any(|f| f == later), "{later}");
    }
}

#[tokio::test]
async fn the_app_part_stays_shut_while_locked() {
    let dir = tempfile::tempdir().unwrap();
    let lock = Arc::new(Switch::default());
    let svc = plain(
        dir.path(),
        Arc::new(MemoryStore::default()),
        5.0,
        lock.clone(),
    )
    .with_app(app_part(dir.path()));
    lock.0.store(true, SeqCst);
    for op in [
        AppRequest::State,
        AppRequest::SetFolders {
            folders: vec![Folder::Documents],
        },
    ] {
        match svc.handle(Request::App(op)).await {
            Response::Refused { message, .. } => {
                assert_eq!(message, "I can do that after you unlock.");
            }
            other => panic!("{other:?}"),
        }
    }
    lock.0.store(false, SeqCst);
    assert_eq!(state(&svc).await.folders, None, "nothing was chosen");
}

/// No panic and no pretend success: each says what is true today.
#[tokio::test]
async fn what_is_not_built_yet_is_a_problem_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_app(dir.path(), Arc::new(MemoryStore::default()));
    let (id, approval) = (Uuid::new_v4(), Uuid::new_v4());
    let place = Where::Cloud;
    let text = String::from("hello");
    let ask = |job| AppRequest::Ask { id, job };
    let cases = [
        (
            AppRequest::Search {
                seq: 1,
                query: "report".into(),
            },
            None,
            AppProblem::Other,
        ),
        (
            ask(AppJob::Tidy {
                folder: Folder::Downloads,
            }),
            Some(id),
            AppProblem::Other,
        ),
        (
            ask(AppJob::Write {
                text: text.clone(),
                place,
            }),
            Some(id),
            AppProblem::Other,
        ),
        (
            ask(AppJob::Question { text, place }),
            Some(id),
            AppProblem::Other,
        ),
        (
            AppRequest::Approve { id, approval },
            Some(id),
            AppProblem::ListExpired,
        ),
        (AppRequest::List { approval }, None, AppProblem::ListExpired),
        (AppRequest::Cancel { id }, Some(id), AppProblem::NotHere),
        (AppRequest::RemoveData, None, AppProblem::Other),
    ];
    for (op, run, why) in cases {
        let words = format!("{op:?}");
        match app(&svc, op).await {
            AppReply::Problem {
                id,
                problem,
                message,
                folder,
            } => {
                assert_eq!((id, problem, folder), (run, why, None), "{words}");
                assert!(message.ends_with('.'), "{words}: {message}");
            }
            other => panic!("{words}: {other:?}"),
        }
    }
}

#[test]
fn practice_variables_are_read_in_debug_builds() {
    let env = |name: &str| match name {
        "PIKKO_FILES_HOME" => Some("/practice".into()),
        "PIKKO_KEYCHAIN_SERVICE" => Some("pikko-dev".into()),
        _ => None,
    };
    let p = Practice::read(true, &env);
    assert_eq!(p.files_home.as_deref(), Some(Path::new("/practice")));
    assert_eq!(p.keychain_service.as_deref(), Some("pikko-dev"));
    // An empty one counts as not set.
    assert_eq!(
        Practice::read(true, &|_| Some("".into())),
        Practice::default()
    );
}

/// `has` on items of a practice service this test makes and removes. Nothing
/// here may show a dialog, so macOS is told not to for the whole test: were
/// `has` to need permission it would say false.
#[cfg(target_os = "macos")]
#[test]
fn the_keychain_says_whether_it_has_a_key_without_asking() {
    use pikko_agent::secrets::KeychainService;
    use security_framework::os::macos::keychain::SecKeychain;

    let _quiet = SecKeychain::disable_user_interaction().unwrap();
    let service = format!("pikko-test-{}", Uuid::new_v4());
    struct Cleanup<'a>(&'a KeychainService);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            self.0.delete("mine");
        }
    }
    let store = KeychainService::new(&service);
    let _cleanup = Cleanup(&store);
    assert!(!store.has("mine"));
    store.set("mine", "practice").unwrap();
    assert!(store.has("mine"));
    assert!(!store.has("other"), "another account");
    let elsewhere = KeychainService::new(format!("{service}-2"));
    assert!(!elsewhere.has("mine"), "another service");
    store.delete("mine");
    assert!(!store.has("mine"));
}
