//! Undo for named actions (Task 17a): every change gets a change id, an
//! app's undo token goes back as `<namespace>.undo`, one file copy per task
//! is the fallback, and the history says what the app calls the change.
//!
//! A test shows the session a tree (as the text loop does) and scripts the
//! model; the session keeps its changes in a real executor with a staging
//! undo store in a temporary folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use pap_schema::pb::ParamKind;
use pap_tree::{Action, Mirror, Node, ParamSpec, RectI, Risk, Role, States, UndoKind};
use pikko_agent::computer::consent::ScreenAccess;
use pikko_agent::computer::pap::undo::{AppUndo, ScreenToken};
use pikko_agent::computer::pap::{CHANGED, PapInvokeOutcome, PapScope};
use pikko_agent::computer::rules::{CANT_UNDO, LIMITED_UNDO, judge_pap};
use pikko_agent::computer::service::{ComputerService, HelperFactory, VisionSource};
use pikko_agent::computer::*;
use pikko_agent::ipc::{ChangeWhat, Response};
use pikko_agent::lock::LockWatch;
use pikko_agent::model::{VisionRoute, VisionSetupError};
use pikko_agent::undo::{
    AppUndoSlot, FallbackUndo, RoutedUndo, Snapshot, SnapshotKind, UndoError, UndoStore,
};
use pikko_agent::{ExecError, Executor, Policy, Registry};
use serde_json::{Value, json};
use tempfile::TempDir;

const VERB: &str = "computer__app__verb";
const ACT: &str = "computer__node__act";
const SHEETS: &str = "org.pikkoos.Sheets";
const FILES: &str = "org.pikkoos.Files";
const NOTES: &str = "org.pikkoos.Notes";
/// The tree's seq: what the helper is told the model saw.
const SEQ: u64 = 42;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<RectI> {
    Some(RectI { x, y, w, h })
}

fn file_param(name: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        kind: ParamKind::FileToken as i32,
        choices: vec![],
    }
}

fn text_param(name: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        kind: ParamKind::String as i32,
        choices: vec![],
    }
}

fn number_param(name: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        kind: ParamKind::Number as i32,
        choices: vec![],
    }
}

fn verb(
    index: u32,
    id: &str,
    label: &str,
    risk: Risk,
    undo: UndoKind,
    params: Vec<ParamSpec>,
) -> Action {
    Action {
        index,
        id: id.into(),
        label: label.into(),
        params,
        risk,
        undo,
        shortcut: None,
    }
}

/// The desktop (1) with three windows:
/// - 2, Sheets: `sheet.insert_row` (change, app undo), `sheet.undo`,
///   `sheet.export_pdf` (change, files undo), and 7 "Apply", a plain button;
/// - 3, Files: `files.rename` (change, files), `files.open` (change, no
///   undo), `files.move_to_bin` (delete, files), all taking a file token;
/// - 4, Notes: `notes.new` (change, app), `notes.undo`, and `notes.share`
///   ("Send to class": change and app undo by the app, send by Plutos).
fn tree() -> Mirror {
    let window = |id, app: &str, name: &str, x, actions: Vec<u32>, children: Vec<u64>| Node {
        key: Some(format!("window.{app}")),
        name: name.into(),
        bounds: rect(x, 0, 400, 400),
        states: States::ENABLED,
        actions,
        children,
        ..Node::new(id, Role::Window)
    };
    let nodes = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![2, 3, 4],
            bounds: rect(0, 0, 1440, 900),
            ..Node::new(1, Role::Desktop)
        },
        window(2, SHEETS, "Marks.xlsx", 0, vec![100, 101, 102], vec![7, 8]),
        window(3, FILES, "Search", 400, vec![110, 111, 112], vec![]),
        window(4, NOTES, "Notes", 800, vec![120, 121, 122], vec![]),
        Node {
            key: Some("apply".into()),
            name: "Apply".into(),
            states: States::ENABLED,
            bounds: rect(10, 10, 100, 40),
            actions: vec![1],
            ..Node::new(7, Role::Button)
        },
        Node {
            name: "Save".into(),
            states: States::ENABLED,
            bounds: rect(120, 10, 100, 40),
            actions: vec![1],
            ..Node::new(8, Role::Button)
        },
    ];
    let mut m = Mirror::from_tree(SEQ, 1, nodes, Some(7));
    m.set_actions(vec![
        verb(
            100,
            "sheet.insert_row",
            "Insert row",
            Risk::Change,
            UndoKind::App,
            vec![number_param("above")],
        ),
        verb(
            101,
            "sheet.undo",
            "Undo",
            Risk::Change,
            UndoKind::None,
            vec![text_param("token")],
        ),
        verb(
            102,
            "sheet.export_pdf",
            "Export PDF",
            Risk::Change,
            UndoKind::Files,
            vec![],
        ),
        verb(
            110,
            "files.rename",
            "Rename",
            Risk::Change,
            UndoKind::Files,
            vec![file_param("file"), text_param("name")],
        ),
        verb(
            111,
            "files.open",
            "Open",
            Risk::Change,
            UndoKind::None,
            vec![file_param("file")],
        ),
        verb(
            112,
            "files.move_to_bin",
            "Move to the Bin",
            Risk::Delete,
            UndoKind::Files,
            vec![file_param("file")],
        ),
        verb(
            120,
            "notes.new",
            "New note",
            Risk::Change,
            UndoKind::App,
            vec![],
        ),
        verb(
            121,
            "notes.undo",
            "Undo in Notes",
            Risk::Change,
            UndoKind::None,
            vec![text_param("token")],
        ),
        // The app calls it a change it can undo; its words say send.
        verb(
            122,
            "notes.share",
            "Send to class",
            Risk::Change,
            UndoKind::App,
            vec![],
        ),
    ]);
    m
}

/// One call to the app's undo: app, namespace, window key, token.
type UndoCall = (String, String, String, Vec<u8>);

/// The app's own undo, as a test sees it: each call, and its answer.
#[derive(Default)]
struct FakeAppUndo {
    calls: Mutex<Vec<UndoCall>>,
    fail: Mutex<Option<UndoError>>,
}

#[async_trait]
impl AppUndo for FakeAppUndo {
    async fn undo(&self, to: &ScreenToken) -> Result<(), UndoError> {
        self.calls.lock().unwrap().push((
            to.app.clone(),
            to.namespace.clone(),
            to.window_key.clone(),
            to.token.clone(),
        ));
        match &*self.fail.lock().unwrap() {
            Some(UndoError::Failed(w)) => Err(UndoError::Failed(w.clone())),
            Some(UndoError::NotNow(w)) => Err(UndoError::NotNow(w.clone())),
            Some(e) => Err(UndoError::Unavailable(e.to_string())),
            None => Ok(()),
        }
    }
}

struct Rig {
    helper: Arc<FakeHelper>,
    model: Arc<FakeVisionModel>,
    deps: SessionDeps,
    exec: Executor,
    slot: Arc<AppUndoSlot>,
    app: Arc<FakeAppUndo>,
    home: PathBuf,
    staging: PathBuf,
    _dir: TempDir,
}

impl Rig {
    fn file(&self, rel: &str, body: &str) -> String {
        let p = self.home.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    }
    fn read(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.home.join(rel)).ok()
    }
    fn screen_history(&self) -> Vec<pikko_agent::HistoryEntry> {
        self.exec
            .history()
            .into_iter()
            .filter(|h| h.what == Some(ChangeWhat::Screen))
            .collect()
    }
    /// The folders the staging area holds (task copies, one each).
    fn task_dirs(&self) -> usize {
        fs::read_dir(&self.staging).map_or(0, |rd| rd.flatten().count())
    }
}

fn rig_with(caps: Option<(u64, usize)>) -> Rig {
    rig_full(caps, None)
}

/// The executor's clock, for a test that moves time on.
type Clock = Arc<dyn Fn() -> std::time::Instant + Send + Sync>;

fn rig_full(caps: Option<(u64, usize)>, clock: Option<Clock>) -> Rig {
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    let staging = dir.path().join("staging");
    fs::create_dir_all(&home).unwrap();
    // The path as the helper names it: no link on the way (macOS's /var).
    let home = home.canonicalize().unwrap();
    let mut store = FallbackUndo::new(staging.clone());
    if let Some((b, e)) = caps {
        store = store.with_task_caps(b, e);
    }
    let slot = Arc::new(AppUndoSlot::default());
    let undo = RoutedUndo::staging(Box::new(store)).with_app_undo(slot.clone());
    let mut exec = Executor::new(Policy::defaults(), Registry::new(), Box::new(undo));
    if let Some(c) = clock {
        exec = exec.with_clock(c);
    }
    let app = Arc::new(FakeAppUndo::default());
    let as_dyn: Arc<dyn AppUndo> = app.clone();
    slot.set(&as_dyn);
    let helper = Arc::new(FakeHelper::new());
    helper.set_screens(vec![Rect {
        x: 0.0,
        y: 0.0,
        width: 1440.0,
        height: 900.0,
    }]);
    helper.push_step(
        vec![],
        Capture {
            png: png(),
            origin: Point { x: 0.0, y: 0.0 },
            scale: 1.0,
        },
    );
    let model = Arc::new(FakeVisionModel::new());
    let mut deps = SessionDeps::new(helper.clone(), model.clone());
    deps.clock = Arc::new(FakeClock::new());
    deps.changes = exec.screen_changes();
    Rig {
        helper,
        model,
        deps,
        exec,
        slot,
        app,
        home,
        staging,
        _dir: dir,
    }
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(200, 150, |x, y| {
        image::Rgba([(x * 7 % 251) as u8, (y * 13 % 241) as u8, 77, 255])
    });
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn rig() -> Rig {
    rig_with(None)
}

fn session() -> Session {
    let mut s = Session::new("Tidy my marks");
    let SessionState::WaitingApproval { id, .. } = s.state().clone() else {
        panic!("a new session waits for a yes");
    };
    s.approve(id);
    s.show_tree(tree());
    s
}

async fn step(r: &Rig, s: &mut Session, tool: &str, args: Value) -> SessionState {
    r.model.push(tool, args);
    let st = s.step(&r.deps).await;
    // The text loop shows the next tree before each step; the same one here.
    s.show_tree(tree());
    st
}

fn app_verb(window: &str, verb: &str, params: Value) -> Value {
    json!({ "window": window, "verb": verb, "params": params })
}

fn done(token: Option<&[u8]>) -> Result<PapInvokeOutcome, HelperError> {
    Ok(PapInvokeOutcome::Done {
        result_seq: 0,
        undo_token: token.map(<[u8]>::to_vec),
    })
}

/// Says yes to the question the session is waiting on, then runs the step
/// that does it.
async fn say_yes(r: &Rig, s: &mut Session) -> SessionState {
    let SessionState::WaitingApproval { id, .. } = s.state().clone() else {
        panic!("not waiting: {:?}", s.state());
    };
    s.approve(id);
    let st = s.step(&r.deps).await;
    s.show_tree(tree());
    st
}

#[tokio::test]
async fn each_change_step_gets_a_change_id() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    // A plain press is read: no change id, no history.
    step(&r, &mut s, ACT, json!({"node": "#7", "action": "press"})).await;
    r.helper.push_invoke(done(Some(b"sheet-2")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 5})),
    )
    .await;

    let inv = r.helper.invokes();
    assert_eq!(inv.len(), 3);
    let hist = r.screen_history();
    assert_eq!(hist.len(), 2, "two changes, the press isn't one");
    // The history's change id is the one the invoke carried.
    assert_eq!(hist[0].change_id, inv[0].change_id);
    assert_eq!(hist[1].change_id, inv[2].change_id);
    assert_ne!(hist[0].change_id, hist[1].change_id);
    assert!(hist.iter().all(|h| h.undo_id() == Some(h.change_id)));
    assert!(!hist.iter().any(|h| h.change_id == inv[1].change_id));
}

#[tokio::test]
async fn one_file_snapshot_per_task_not_per_step() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    // The app saved its change; the next step must not copy it again.
    r.file("Marks.xlsx", "v2");
    r.helper.push_invoke(done(Some(b"sheet-2")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 4})),
    )
    .await;
    r.helper.push_invoke(done(None));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;

    let hist = r.screen_history();
    assert_eq!(hist.len(), 3);
    let copy_of = |h: &pikko_agent::HistoryEntry| {
        h.fallback
            .as_ref()
            .or(h.snapshot.as_ref())
            .filter(|s| matches!(s.kind, SnapshotKind::TaskFiles { .. }))
            .map(|s| s.id.clone())
            .expect("each step puts back from the task copy")
    };
    let ids: Vec<String> = hist.iter().map(copy_of).collect();
    assert!(ids.iter().all(|i| *i == ids[0]), "{ids:?}");
    assert_eq!(r.task_dirs(), 1, "one copy for the task");
    // The copy is from before the first step.
    let Some(SnapshotKind::TaskFiles { items, .. }) = hist[2].snapshot.as_ref().map(|s| &s.kind)
    else {
        panic!("the export puts back from the task copy");
    };
    let copy = items[0].copy.as_ref().unwrap();
    assert_eq!(fs::read_to_string(copy).unwrap(), "v1");
}

#[tokio::test]
async fn later_step_files_join_the_task_snapshot() {
    let r = rig();
    let a = r.file("Physics/A.txt", "alpha");
    let b = r.file("Chemistry/B.txt", "beta");
    // A search view: the window has nothing open; the tokens name the files.
    r.helper.set_file_token("tokA", &a);
    r.helper.set_file_token("tokB", &b);
    let mut s = session();
    let (from, to) = (a.clone(), r.home.join("Physics/A2.txt"));
    r.helper
        .push_invoke_doing(done(None), move || fs::rename(from, to).unwrap());
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb(
            "#3",
            "files.rename",
            json!({"file": "tokA", "name": "A2.txt"}),
        ),
    )
    .await;
    assert_eq!(st, SessionState::Running, "covered: no question");
    // Step 2 changes nothing.
    step(&r, &mut s, ACT, json!({"node": "#7", "action": "press"})).await;
    // Step 3: delete always asks first.
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb("#3", "files.move_to_bin", json!({"file": "tokB"})),
    )
    .await;
    assert!(matches!(st, SessionState::WaitingApproval { .. }), "{st:?}");
    let gone = b.clone();
    r.helper
        .push_invoke_doing(done(None), move || fs::remove_file(gone).unwrap());
    say_yes(&r, &mut s).await;

    let asked: Vec<Vec<String>> = r
        .helper
        .files_asked()
        .iter()
        .map(|q| q.tokens.clone())
        .collect();
    assert!(asked.contains(&vec!["tokA".to_string()]) && asked.contains(&vec!["tokB".to_string()]));
    let hist = r.screen_history();
    assert_eq!(hist.len(), 2);
    let (s1, s3) = (
        hist[0].snapshot.clone().unwrap(),
        hist[1].snapshot.clone().unwrap(),
    );
    assert_eq!(s1.id, s3.id, "one copy, one id");
    let SnapshotKind::TaskFiles { items, .. } = &s3.kind else {
        panic!("a task copy");
    };
    let held: Vec<&Path> = items.iter().map(|i| i.path.as_path()).collect();
    assert!(
        held.contains(&Path::new(&a)) && held.contains(&Path::new(&b)),
        "{held:?}"
    );
    // Undo of step 3 puts back both files as they were before the task.
    let said = r.exec.undo_change(hist[1].change_id).await.unwrap();
    assert!(said.starts_with("Put back: Move to the Bin"), "{said}");
    assert_eq!(r.read("Physics/A.txt").as_deref(), Some("alpha"));
    assert_eq!(r.read("Chemistry/B.txt").as_deref(), Some("beta"));
    assert!(
        r.read("Physics/A2.txt").is_none(),
        "the new name went to the safe folder"
    );
    // Both steps were put back by that one copy.
    assert!(r.exec.history_with_state().iter().all(|(_, can)| !can));
    assert!(matches!(
        r.exec.undo_change(hist[0].change_id).await,
        Err(ExecError::AlreadyUndone)
    ));
}

#[tokio::test]
async fn undo_sends_app_token_back() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-abc-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    r.file("Marks.xlsx", "v2");
    let id = r.screen_history()[0].change_id;
    let said = r.exec.undo_change(id).await.unwrap();
    assert_eq!(said, "Put back: Insert row in Marks.xlsx");
    assert_eq!(
        *r.app.calls.lock().unwrap(),
        vec![(
            SHEETS.to_string(),
            "sheet".to_string(),
            format!("window.{SHEETS}"),
            b"sheet-abc-1".to_vec()
        )]
    );
    // The app took it back: the file copy was left alone.
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v2"));
    assert!(matches!(
        r.exec.undo_change(id).await,
        Err(ExecError::AlreadyUndone)
    ));
}

struct On;
impl ScreenAccess for On {
    fn allowed(&self) -> bool {
        true
    }
    fn set(&self, _on: bool) -> std::io::Result<()> {
        Ok(())
    }
}
struct Unlocked;
impl LockWatch for Unlocked {
    fn locked(&self) -> bool {
        false
    }
}
struct NoVision;
#[async_trait]
impl VisionSource for NoVision {
    fn device_only(&self) -> bool {
        false
    }
    async fn cloud_route(&self) -> Result<VisionRoute, VisionSetupError> {
        Err(VisionSetupError("none".into()))
    }
}
struct Same(Arc<FakeHelper>);
impl HelperFactory for Same {
    fn start(&self) -> Result<Arc<dyn InputHelper>, String> {
        Ok(self.0.clone())
    }
}

fn frames(m: &Mirror) -> Vec<Vec<u8>> {
    let mut strings = pap_schema::StringTable::default();
    let parts = m.to_snapshot(&mut strings);
    pap_schema::encode_parts(m.seq(), &parts)
}

#[tokio::test]
async fn notes_undo_invokes_notes_undo() {
    let r = rig();
    // The real thing: the computer service, with the session's helper.
    let svc = ComputerService::new(
        Arc::new(On),
        Arc::new(Unlocked),
        r.exec.events(),
        Arc::new(NoVision),
        Arc::new(Same(r.helper.clone())),
        Arc::new(FakeClock::new()),
        Duration::from_secs(30),
    );
    let as_dyn: Arc<dyn AppUndo> = svc.clone();
    r.slot.set(&as_dyn);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"notes-k3x-1")));
    step(&r, &mut s, VERB, app_verb("#4", "notes.new", json!({}))).await;
    let hist = r.screen_history();
    assert_eq!(hist[0].summary, "New note");
    // Undo reads the Notes window and asks it, by name, with the token.
    r.helper.push_pap(frames(&tree()));
    r.helper.push_invoke(done(None));
    let said = r.exec.undo_change(hist[0].change_id).await.unwrap();
    assert_eq!(said, "Put back: New note");
    let read = r.helper.pap_reads().last().cloned().unwrap();
    assert_eq!(read.scope, PapScope::App(NOTES.into()));
    let inv = r.helper.invokes();
    let undo = inv.last().unwrap();
    assert_eq!(undo.action, "notes.undo");
    assert_eq!(undo.node, Some(4));
    assert_eq!(undo.params, json!({"token": "notes-k3x-1"}));
    assert_eq!(undo.pap_seq, SEQ);
    assert_eq!(undo.risk, Risk::Change);
}

/// An app undo refused "not now" (a screen session is running) puts back
/// nothing else: the task's file copy is never used in its place, and the
/// change can be undone later.
#[tokio::test]
async fn app_undo_not_now_never_falls_back_to_the_task_copy() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    fs::write(r.home.join("Marks.xlsx"), "v2").unwrap();
    *r.app.fail.lock().unwrap() = Some(UndoError::NotNow("busy".into()));
    let hist = r.screen_history();
    let err = r.exec.undo_change(hist[0].change_id).await.unwrap_err();
    assert!(
        matches!(&err, ExecError::UndoFailed(w) if w == "busy"),
        "{err:?}"
    );
    assert_eq!(
        r.read("Marks.xlsx").as_deref(),
        Some("v2"),
        "nothing put back"
    );
    // Later, with the session over, it goes.
    *r.app.fail.lock().unwrap() = None;
    let said = r.exec.undo_change(hist[0].change_id).await.unwrap();
    assert!(said.starts_with("Put back:"), "{said}");
    assert_eq!(r.app.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn failed_token_restores_task_snapshot() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    // The app saves as it does step 2.
    let saved = r.home.join("Marks.xlsx");
    r.helper.push_invoke_doing(done(Some(b"sheet-2")), move || {
        fs::write(saved, "v3").unwrap()
    });
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 4})),
    )
    .await;
    *r.app.fail.lock().unwrap() = Some(UndoError::Failed(
        "The app couldn't take it back: it was closed.".into(),
    ));
    let hist = r.screen_history();
    let said = r.exec.undo_change(hist[1].change_id).await.unwrap();
    assert!(
        said.starts_with("Put back: Insert row in Marks.xlsx."),
        "{said}"
    );
    assert!(said.contains("before the task began"), "{said}");
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v1"));
    // What it replaced is kept in the safe folder, not deleted.
    let kept = walk(&r.staging)
        .into_iter()
        .any(|p| fs::read_to_string(&p).ok().as_deref() == Some("v3"));
    assert!(kept, "the replaced version is in the safe folder");
    // The first step's files were put back with the task: it says so.
    let err = r.exec.undo_change(hist[0].change_id).await.unwrap_err();
    assert!(matches!(err, ExecError::AlreadyUndone), "{err}");
    assert_eq!(
        r.app.calls.lock().unwrap().len(),
        1,
        "only step 2's token was tried"
    );
}

#[tokio::test]
async fn undo_failure_never_claims_success() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    // The app can't, and the copy is gone from the safe folder.
    *r.app.fail.lock().unwrap() = Some(UndoError::Failed("The app couldn't take it back.".into()));
    fs::remove_dir_all(&r.staging).unwrap();
    let id = r.screen_history()[0].change_id;
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(words.contains("The app couldn't take it back"), "{words}");
    assert!(
        words.contains("I also couldn't put the files back"),
        "{words}"
    );
    assert!(!words.contains("Put back"), "{words}");
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v1"));
    // Still listed as one that can be tried again.
    assert!(
        r.exec
            .history_with_state()
            .iter()
            .any(|(h, can)| h.change_id == id && *can)
    );
}

#[tokio::test]
async fn undo_none_raises_tier_to_asks_first() {
    let r = rig();
    let f = r.file("Essay.odt", "text");
    r.helper.set_file_token("tokE", &f);
    let mut s = session();
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb("#3", "files.open", json!({"file": "tokE"})),
    )
    .await;
    let SessionState::WaitingApproval { preview, .. } = st else {
        panic!("a change with no undo asks first: {st:?}");
    };
    assert!(preview.ends_with(CANT_UNDO), "{preview}");
    assert!(r.helper.invokes().is_empty(), "nothing before the yes");
    // The rule itself, outside a session.
    let action =
        parse_action(VERB, &app_verb("#3", "files.open", json!({"file": "tokE"}))).unwrap();
    let m = tree();
    let refs = pap_tree::Refs::new(&m);
    assert!(matches!(
        judge_pap(&action, &m, &refs, &NeverShow::default()),
        Verdict::AskFirst { .. }
    ));
    // `notes.new` (change, app undo) just happens.
    let action = parse_action(VERB, &app_verb("#4", "notes.new", json!({}))).unwrap();
    assert_eq!(
        judge_pap(&action, &m, &refs, &NeverShow::default()),
        Verdict::Allow
    );
}

#[tokio::test]
async fn plain_press_without_descriptor_is_not_raised() {
    let r = rig();
    let mut s = session();
    for node in ["#7", "#8"] {
        let st = step(&r, &mut s, ACT, json!({"node": node, "action": "press"})).await;
        assert_eq!(
            st,
            SessionState::Running,
            "no question for a plain press on {node}"
        );
    }
    assert_eq!(r.helper.invokes().len(), 2);
    assert!(
        r.screen_history().is_empty(),
        "a plain press is read, not a change"
    );
}

#[tokio::test]
async fn history_uses_app_label() {
    let r = rig();
    let marks = r.file("Physics/Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks]);
    let mut events = r.exec.events().subscribe();
    let mut s = session();
    r.helper.push_invoke(done(Some(b"sheet-1")));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    let hist = r.screen_history();
    assert_eq!(hist[0].summary, "Insert row in Marks.xlsx");
    assert_eq!(hist[0].what, Some(ChangeWhat::Screen));
    let Some(SnapshotKind::AppToken {
        label, namespace, ..
    }) = hist[0].snapshot.as_ref().map(|s| &s.kind)
    else {
        panic!("the app's token is the undo");
    };
    assert_eq!(
        (label.as_str(), namespace.as_str()),
        ("Insert row in Marks.xlsx", "sheet")
    );
    // Events never name the file.
    let mut changed = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let Response::Changed { summary, .. } = e {
            changed.push(summary);
        }
    }
    assert_eq!(changed, vec!["Insert row".to_string()]);
}

// ---- the carries from earlier reviews ----------------------------------------------------------

#[tokio::test]
async fn export_pdf_made_or_written_over_is_put_back() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "sheet");
    r.file("Marks.pdf", "old pdf");
    r.file("Marksheet.txt", "not named after it");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    // The export writes a new PDF beside it, and (another exporter) over the old one.
    let home = r.home.clone();
    r.helper.push_invoke_doing(done(None), move || {
        fs::write(home.join("Marks (2).pdf"), "new pdf").unwrap();
        fs::write(home.join("Marks.pdf"), "overwritten").unwrap();
    });
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    assert_eq!(st, SessionState::Running);
    let id = r.screen_history()[0].change_id;
    let said = r.exec.undo_change(id).await.unwrap();
    // It says the whole task is put back, and for how long the safe folder keeps things.
    assert!(said.contains("before the task began"), "{said}");
    assert!(said.contains("safe folder for 7 days"), "{said}");
    assert_eq!(r.read("Marks.pdf").as_deref(), Some("old pdf"));
    assert!(
        r.read("Marks (2).pdf").is_none(),
        "the made PDF went to the safe folder"
    );
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("sheet"));
    assert_eq!(
        r.read("Marksheet.txt").as_deref(),
        Some("not named after it")
    );
}

#[tokio::test]
async fn whole_folder_over_the_cap_asks_and_says_undo_is_limited() {
    // A 1 kB cap stands for the real one.
    let r = rig_with(Some((1024, 1000)));
    r.file("Home/big.bin", &"x".repeat(4096));
    let tok = r.file("Home/notes.txt", "n");
    let folder = r.home.join("Home").to_string_lossy().into_owned();
    // The Files window shows the folder: its document.
    r.helper.set_documents(3, vec![folder]);
    r.helper.set_file_token("tokN", &tok);
    let mut s = session();
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb(
            "#3",
            "files.rename",
            json!({"file": "tokN", "name": "n2.txt"}),
        ),
    )
    .await;
    let SessionState::WaitingApproval { preview, .. } = st else {
        panic!("over the cap: asks first, never silently: {st:?}");
    };
    assert!(preview.contains(LIMITED_UNDO), "{preview}");
    assert!(preview.contains("too big"), "{preview}");
    assert!(r.helper.invokes().is_empty());
    // A yes still does it.
    say_yes(&r, &mut s).await;
    assert_eq!(r.helper.invokes().len(), 1);
}

#[tokio::test]
async fn files_rename_in_a_folder_view_is_put_back() {
    let r = rig();
    let a = r.file("Physics/A.txt", "alpha");
    let folder = r.home.join("Physics").to_string_lossy().into_owned();
    r.helper.set_documents(3, vec![folder]);
    r.helper.set_file_token("tokA", &a);
    let mut s = session();
    let (from, to) = (a.clone(), r.home.join("Physics/A2.txt"));
    r.helper
        .push_invoke_doing(done(None), move || fs::rename(from, to).unwrap());
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb(
            "#3",
            "files.rename",
            json!({"file": "tokA", "name": "A2.txt"}),
        ),
    )
    .await;
    assert_eq!(st, SessionState::Running);
    let hist = r.screen_history();
    assert_eq!(hist[0].summary, "Rename in Physics");
    r.exec.undo_change(hist[0].change_id).await.unwrap();
    assert_eq!(r.read("Physics/A.txt").as_deref(), Some("alpha"));
    assert!(r.read("Physics/A2.txt").is_none());
}

#[tokio::test]
async fn a_file_token_nobody_can_name_asks_first() {
    let r = rig();
    let mut s = session();
    // The helper can't say which file `tokX` is.
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb(
            "#3",
            "files.rename",
            json!({"file": "tokX", "name": "B.txt"}),
        ),
    )
    .await;
    let SessionState::WaitingApproval { preview, .. } = st else {
        panic!("an unknown file: asks first: {st:?}");
    };
    assert!(preview.contains(LIMITED_UNDO), "{preview}");
}

fn walk(p: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![p.to_path_buf()];
    while let Some(q) = todo.pop() {
        match fs::read_dir(&q) {
            Ok(rd) => todo.extend(rd.flatten().map(|e| e.path())),
            Err(_) => out.push(q),
        }
    }
    out
}

// ---- fix round 1: never claims what it didn't restore -----------------------------------------

/// What `history_with_state` says about the change `id`: listed, and undoable.
fn undoable(r: &Rig, id: uuid::Uuid) -> bool {
    r.exec
        .history_with_state()
        .iter()
        .any(|(h, can)| h.change_id == id && *can)
}

#[tokio::test]
async fn a_helper_naming_no_files_never_claims_put_back() {
    // The Mac helper: it can't name a window's files (empty answers here).
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    let mut s = session();
    // The app's token is the only undo: no copy is its fallback.
    let saved = marks.clone();
    r.helper.push_invoke_doing(done(Some(b"sheet-1")), move || {
        fs::write(saved, "v2").unwrap()
    });
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    assert_eq!(
        st,
        SessionState::Running,
        "the token is its undo: no question"
    );
    let hist = r.screen_history();
    assert!(hist[0].fallback.is_none(), "no copy without its files");
    assert!(undoable(&r, hist[0].change_id));
    *r.app.fail.lock().unwrap() = Some(UndoError::Failed("The app couldn't take it back.".into()));
    let words = r
        .exec
        .undo_change(hist[0].change_id)
        .await
        .unwrap_err()
        .to_string();
    assert!(words.contains("The app couldn't take it back"), "{words}");
    assert!(!words.contains("Put back"), "{words}");
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v2"));
    // Done with no token and no files: listed, but never offered as undoable.
    r.helper.push_invoke(done(None));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 4})),
    )
    .await;
    let last = r.screen_history().last().unwrap().clone();
    assert!(last.snapshot.is_none() && last.fallback.is_none());
    assert!(!undoable(&r, last.change_id));
    assert!(r.exec.undo_change(last.change_id).await.is_err());
    // A files-undo step without its files: a yes first, saying undo is limited.
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    let SessionState::WaitingApproval { preview, .. } = st else {
        panic!("no files, no copy: asks first: {st:?}");
    };
    assert!(preview.contains(LIMITED_UNDO), "{preview}");
}

#[tokio::test]
async fn app_undo_over_the_cap_whose_token_fails_says_so() {
    let r = rig_with(Some((1024, 1000)));
    let marks = r.file("Marks.xlsx", &"x".repeat(4096));
    r.helper.set_documents(2, vec![marks.clone()]);
    let mut s = session();
    r.helper.push_invoke_doing(done(Some(b"sheet-1")), move || {
        fs::write(marks, "changed").unwrap()
    });
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    let id = r.screen_history()[0].change_id;
    *r.app.fail.lock().unwrap() = Some(UndoError::Failed("The app couldn't take it back.".into()));
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(words.contains("The app couldn't take it back"), "{words}");
    assert!(!words.contains("Put back"), "{words}");
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("changed"));
}

#[tokio::test]
async fn a_step_said_to_be_final_is_never_listed_as_undoable() {
    let r = rig();
    let f = r.file("Essay.odt", "text");
    r.helper.set_file_token("tokE", &f);
    let mut s = session();
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#3", "files.open", json!({"file": "tokE"})),
    )
    .await;
    say_yes(&r, &mut s).await;
    let hist = r.screen_history();
    assert_eq!(hist.len(), 1);
    assert!(
        !undoable(&r, hist[0].change_id),
        "it said: This can't be undone."
    );
}

#[tokio::test]
async fn a_download_in_a_watched_folder_survives_undo() {
    for view in ["folder", "search"] {
        let r = rig();
        let a = r.file("Downloads/A.txt", "alpha");
        if view == "folder" {
            let folder = r.home.join("Downloads").to_string_lossy().into_owned();
            r.helper.set_documents(3, vec![folder]);
        }
        r.helper.set_file_token("tokA", &a);
        let mut s = session();
        let (from, to) = (a.clone(), r.home.join("Downloads/A2.txt"));
        r.helper
            .push_invoke_doing(done(None), move || fs::rename(from, to).unwrap());
        let st = step(
            &r,
            &mut s,
            VERB,
            app_verb(
                "#3",
                "files.rename",
                json!({"file": "tokA", "name": "A2.txt"}),
            ),
        )
        .await;
        assert_eq!(st, SessionState::Running, "{view}");
        // Later, a download lands in the same folder.
        r.file("Downloads/lecture.pdf", "slides");
        let id = r.screen_history()[0].change_id;
        let said = r.exec.undo_change(id).await.unwrap();
        assert!(said.starts_with("Put back: Rename"), "{view}: {said}");
        assert_eq!(
            r.read("Downloads/A.txt").as_deref(),
            Some("alpha"),
            "{view}"
        );
        assert!(r.read("Downloads/A2.txt").is_none(), "{view}");
        assert_eq!(
            r.read("Downloads/lecture.pdf").as_deref(),
            Some("slides"),
            "{view}: the download is not the task's"
        );
    }
}

#[tokio::test]
async fn a_file_edited_after_the_task_asks_before_undo() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "sheet");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    let home = r.home.clone();
    r.helper.push_invoke_doing(done(None), move || {
        fs::write(home.join("Marks (2).pdf"), "pdf").unwrap()
    });
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    // The student edits the sheet by hand afterwards.
    r.file("Marks.xlsx", "sheet, edited by hand");
    let id = r.screen_history()[0].change_id;
    let Err(ExecError::UndoNeedsYes { id: ask, question }) = r.exec.undo_change(id).await else {
        panic!("a later edit: a question first");
    };
    assert!(
        question.contains("1 of those files changed since the agent's step"),
        "{question}"
    );
    assert!(!question.contains("you changed"), "{question}");
    assert!(question.contains("7 days"), "{question}");
    assert!(question.ends_with('?'), "{question}");
    // Nothing was touched yet, and it is still undoable.
    assert_eq!(
        r.read("Marks.xlsx").as_deref(),
        Some("sheet, edited by hand")
    );
    assert_eq!(r.read("Marks (2).pdf").as_deref(), Some("pdf"));
    assert!(undoable(&r, id));
    // No: nothing changes.
    assert!(r.exec.decline_undo(ask));
    assert!(
        r.exec.approve_undo(ask).await.is_none(),
        "a question answers once"
    );
    assert_eq!(
        r.read("Marks.xlsx").as_deref(),
        Some("sheet, edited by hand")
    );
    // Asked again, and yes: put back, and the edit is kept in the safe folder.
    let Err(ExecError::UndoNeedsYes { id: ask, .. }) = r.exec.undo_change(id).await else {
        panic!("asks again");
    };
    let said = r.exec.approve_undo(ask).await.unwrap().unwrap();
    assert!(
        said.starts_with("Put back: Export PDF in Marks.xlsx"),
        "{said}"
    );
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("sheet"));
    assert!(r.read("Marks (2).pdf").is_none());
    let kept = walk(&r.staging)
        .into_iter()
        .any(|p| fs::read_to_string(&p).ok().as_deref() == Some("sheet, edited by hand"));
    assert!(kept, "the hand edit is in the safe folder");
}

#[tokio::test]
async fn token_steps_are_put_back_with_the_task_copy() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks.clone()]);
    let mut s = session();
    let saved = marks.clone();
    r.helper.push_invoke_doing(done(Some(b"sheet-1")), move || {
        fs::write(saved, "v2").unwrap()
    });
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.insert_row", json!({"above": 3})),
    )
    .await;
    r.helper.push_invoke(done(None));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    let hist = r.screen_history();
    let mut events = r.exec.events().subscribe();
    r.exec.undo_change(hist[1].change_id).await.unwrap();
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v1"));
    // The token step's change is gone from disk too: it is put back, not offered.
    assert!(!undoable(&r, hist[0].change_id));
    assert!(matches!(
        r.exec.undo_change(hist[0].change_id).await,
        Err(ExecError::AlreadyUndone)
    ));
    assert!(
        r.app.calls.lock().unwrap().is_empty(),
        "its token was never sent"
    );
    let mut put_back = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let Response::Changed { change_id, .. } = e {
            put_back.extend(change_id);
        }
    }
    assert!(put_back.contains(&hist[0].change_id), "{put_back:?}");
}

#[tokio::test]
async fn a_step_after_a_restore_starts_a_new_copy() {
    let r = rig();
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks.clone()]);
    let mut s = session();
    let saved = marks.clone();
    r.helper
        .push_invoke_doing(done(None), move || fs::write(saved, "v2").unwrap());
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    let first = r.screen_history()[0].clone();
    r.exec.undo_change(first.change_id).await.unwrap();
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v1"));
    // The task goes on.
    let saved = marks.clone();
    r.helper
        .push_invoke_doing(done(None), move || fs::write(saved, "v3").unwrap());
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    let second = r.screen_history()[1].clone();
    let (c1, c2) = (
        first.snapshot.unwrap().id,
        second.snapshot.clone().unwrap().id,
    );
    assert_ne!(c1, c2, "a new copy, from after the first was put back");
    assert!(undoable(&r, second.change_id));
    r.exec.undo_change(second.change_id).await.unwrap();
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v1"));
}

#[cfg(unix)]
#[tokio::test]
async fn undo_never_writes_through_a_folder_that_became_a_link() {
    let r = rig();
    let marks = r.file("Physics/Marks.xlsx", "v1");
    r.helper.set_documents(2, vec![marks.clone()]);
    let mut s = session();
    let gone = marks.clone();
    r.helper
        .push_invoke_doing(done(None), move || fs::remove_file(gone).unwrap());
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    // Physics is swapped for a link to somewhere else.
    let elsewhere = r.home.join("Elsewhere");
    fs::rename(r.home.join("Physics"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.home.join("Physics")).unwrap();
    let id = r.screen_history()[0].change_id;
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(words.contains("is a link now"), "{words}");
    assert!(!words.starts_with("Put back"), "{words}");
    assert!(
        fs::symlink_metadata(elsewhere.join("Marks.xlsx")).is_err(),
        "nothing was written through the link"
    );
}

// ---- fix round 2: steps Plutos can't undo say so -----------------------------------------------

/// The session's log lines.
fn log_of(s: &Session) -> Vec<String> {
    s.steps().iter().map(|l| l.text.clone()).collect()
}

#[tokio::test]
async fn a_token_from_a_step_plutos_calls_final_is_never_offered() {
    let r = rig();
    let mut s = session();
    // The app says change with its own undo; Plutos reads "send".
    let st = step(&r, &mut s, VERB, app_verb("#4", "notes.share", json!({}))).await;
    let SessionState::WaitingApproval { preview, .. } = st else {
        panic!("send asks first: {st:?}");
    };
    assert!(preview.ends_with(CANT_UNDO), "{preview}");
    r.helper.push_invoke(done(Some(b"notes-share-1")));
    say_yes(&r, &mut s).await;
    let hist = r.screen_history();
    assert_eq!(hist.len(), 1);
    assert!(hist[0].snapshot.is_none(), "its token is not an undo");
    assert!(!undoable(&r, hist[0].change_id));
    assert_eq!(hist[0].summary, "Send to class. I can't undo this one.");
    let last = log_of(&s).last().cloned().unwrap();
    assert!(last.ends_with("I can't undo this one."), "{last}");
    assert!(r.exec.undo_change(hist[0].change_id).await.is_err());
    assert!(r.app.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_step_with_no_undo_says_so_in_the_log_and_history() {
    let r = rig();
    let mut s = session();
    // An app-undo step that came back without a token, with no files known.
    r.helper.push_invoke(done(None));
    step(&r, &mut s, VERB, app_verb("#4", "notes.new", json!({}))).await;
    let hist = r.screen_history();
    assert!(!undoable(&r, hist[0].change_id));
    assert_eq!(hist[0].summary, "New note. I can't undo this one.");
    let last = log_of(&s).last().cloned().unwrap();
    assert!(last.ends_with(". I can't undo this one."), "{last}");
    // One that can be put back says nothing of the kind.
    r.helper.push_invoke(done(Some(b"notes-2")));
    step(&r, &mut s, VERB, app_verb("#4", "notes.new", json!({}))).await;
    let hist = r.screen_history();
    assert_eq!(hist[1].summary, "New note");
    let last = log_of(&s).last().cloned().unwrap();
    assert!(!last.contains("can't undo"), "{last}");
}

#[tokio::test]
async fn a_change_with_neither_token_nor_copy_asks_once() {
    // Moving to the bin asks (delete); a file nobody can name makes its
    // undo limited, and the same one question says so.
    let r = rig();
    let mut s = session();
    let st = step(
        &r,
        &mut s,
        VERB,
        app_verb("#3", "files.move_to_bin", json!({"file": "tokX"})),
    )
    .await;
    let SessionState::WaitingApproval { preview, .. } = st else {
        panic!("delete asks: {st:?}");
    };
    assert!(
        preview.contains(LIMITED_UNDO),
        "one question says both: {preview}"
    );
    assert!(r.helper.invokes().is_empty(), "nothing before the yes");
    say_yes(&r, &mut s).await;
    assert_eq!(r.helper.invokes().len(), 1, "one yes was enough");
    let last = r.screen_history().last().unwrap().clone();
    assert!(!undoable(&r, last.change_id), "nothing to put it back with");
}

#[tokio::test]
async fn the_question_counts_files_not_folders() {
    let r = rig();
    r.file("Physics/a.txt", "a");
    r.file("Physics/b.txt", "b");
    r.file("Physics/c.txt", "c");
    let folder = r.home.join("Physics").to_string_lossy().into_owned();
    r.helper.set_documents(3, vec![folder]);
    let a = r.home.join("Physics/a.txt").to_string_lossy().into_owned();
    r.helper.set_file_token("tokA", &a);
    let mut s = session();
    let (from, to) = (a.clone(), r.home.join("Physics/a2.txt"));
    r.helper
        .push_invoke_doing(done(None), move || fs::rename(from, to).unwrap());
    step(
        &r,
        &mut s,
        VERB,
        app_verb(
            "#3",
            "files.rename",
            json!({"file": "tokA", "name": "a2.txt"}),
        ),
    )
    .await;
    // Two files in the folder are edited by hand afterwards.
    r.file("Physics/b.txt", "b, edited");
    r.file("Physics/c.txt", "c, edited");
    let id = r.screen_history()[0].change_id;
    let Err(ExecError::UndoNeedsYes { question, .. }) = r.exec.undo_change(id).await else {
        panic!("a question");
    };
    assert!(question.contains("2 of those files changed"), "{question}");
}

#[tokio::test]
async fn an_undo_question_nobody_answers_expires() {
    let clock = Arc::new(Mutex::new(std::time::Instant::now()));
    let c = clock.clone();
    let r = rig_full(None, Some(Arc::new(move || *c.lock().unwrap())));
    let marks = r.file("Marks.xlsx", "sheet");
    r.helper.set_documents(2, vec![marks]);
    let mut s = session();
    r.helper.push_invoke(done(None));
    step(
        &r,
        &mut s,
        VERB,
        app_verb("#2", "sheet.export_pdf", json!({})),
    )
    .await;
    r.file("Marks.xlsx", "edited");
    let id = r.screen_history()[0].change_id;
    let Err(ExecError::UndoNeedsYes { id: ask, .. }) = r.exec.undo_change(id).await else {
        panic!("a question");
    };
    *clock.lock().unwrap() += Duration::from_secs(11 * 60);
    r.exec.sweep_expired();
    assert!(
        r.exec.approve_undo(ask).await.is_none(),
        "dropped once it expired"
    );
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("edited"));
}

// ---- a change made in an Office tab (Task 22b) --------------------------------------------------

const OFFICE: &str = "org.pikkoos.Office";
/// What the helper says when an app says no, and when it doesn't answer.
const APP_REFUSED: &str = "The app didn't do it.";
const TIMED_OUT: &str = "It didn't answer in time; it may or may not have happened.";

/// The ids of tab `n` in one tree: its node, and its app verbs' indices.
/// `look` is how many times its page started its tree over: every id is new.
fn tab_ids(n: u64, look: u64) -> (u64, u32) {
    let at = 100 * (look + 1) + 10 * n;
    (at, u32::try_from(at).unwrap() + 1000)
}

/// Office's window (2) with a tab `(n, name)` each, as the helper merges
/// them: the tab's node (`tab.<n>`) and the page under it both offer the
/// page's verbs, at indices of its own, and the window offers none.
fn office(tabs: &[(u64, &str)], look: u64) -> Mirror {
    let mut nodes = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![2],
            bounds: rect(0, 0, 1440, 900),
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{OFFICE}")),
            name: "Office".into(),
            bounds: rect(0, 0, 800, 600),
            states: States::ENABLED,
            children: std::iter::once(3)
                .chain(tabs.iter().map(|(n, _)| tab_ids(*n, look).0))
                .collect(),
            ..Node::new(2, Role::Window)
        },
        Node::new(3, Role::GenericContainer),
    ];
    let mut actions = Vec::new();
    for (n, name) in tabs {
        let (id, index) = tab_ids(*n, look);
        let verbs = vec![index, index + 1, index + 2];
        nodes.push(Node {
            key: Some(format!("tab.{n}")),
            name: (*name).into(),
            states: States::ENABLED,
            actions: verbs.clone(),
            children: vec![id + 1],
            ..Node::new(id, Role::Tab)
        });
        nodes.push(Node {
            name: (*name).into(),
            states: States::ENABLED,
            actions: verbs,
            ..Node::new(id + 1, Role::RootWebArea)
        });
        for (i, (id, label, undo, param)) in [
            (
                "sheet.insert_row",
                "Insert row",
                UndoKind::App,
                Some(number_param("above")),
            ),
            (
                "sheet.undo",
                "Undo",
                UndoKind::None,
                Some(text_param("token")),
            ),
            ("sheet.export_pdf", "Export PDF", UndoKind::Files, None),
        ]
        .into_iter()
        .enumerate()
        {
            let params = param.into_iter().collect();
            let i = index + u32::try_from(i).unwrap();
            actions.push(verb(i, id, label, Risk::Change, undo, params));
        }
    }
    let mut m = Mirror::from_tree(SEQ, 1, nodes, None);
    m.set_actions(actions);
    m
}

/// `office`, without the tabs' `sheet.undo`.
fn office_without_undo(tabs: &[(u64, &str)]) -> Mirror {
    let mut m = office(tabs, 0);
    let kept: Vec<Action> = m
        .actions()
        .iter()
        .filter(|a| a.id != "sheet.undo")
        .cloned()
        .collect();
    let nodes: Vec<Node> = m
        .iter()
        .cloned()
        .map(|mut n| {
            n.actions.retain(|i| kept.iter().any(|a| a.index == *i));
            n
        })
        .collect();
    m = Mirror::from_tree(SEQ, 1, nodes, None);
    m.set_actions(kept);
    m
}

/// The app's undo is the real computer service, with the session's helper.
fn real_undo(r: &Rig) -> Arc<ComputerService> {
    let svc = ComputerService::new(
        Arc::new(On),
        Arc::new(Unlocked),
        r.exec.events(),
        Arc::new(NoVision),
        Arc::new(Same(r.helper.clone())),
        Arc::new(FakeClock::new()),
        Duration::from_secs(30),
    );
    let as_dyn: Arc<dyn AppUndo> = svc.clone();
    r.slot.set(&as_dyn);
    svc
}

/// One `sheet.insert_row` in tab `n` of `tree`, answered with `token`.
/// Returns the change's id.
async fn insert_in_tab(r: &Rig, tree: &Mirror, n: u64, token: &[u8]) -> uuid::Uuid {
    let mut s = session();
    s.show_tree(tree.clone());
    r.helper.push_invoke(done(Some(token)));
    let node = format!("#{}", tab_ids(n, 0).0);
    r.model.push(
        VERB,
        app_verb(&node, "sheet.insert_row", json!({"above": 3})),
    );
    assert_eq!(s.step(&r.deps).await, SessionState::Running);
    r.screen_history().last().expect("a change").change_id
}

/// The undo invokes: the node each was sent to, and the token it carried.
fn undos(r: &Rig) -> Vec<(Option<u64>, Value)> {
    r.helper
        .invokes()
        .into_iter()
        .filter(|i| i.action.ends_with(".undo"))
        .map(|i| (i.node, i.params["token"].clone()))
        .collect()
}

fn says_no() -> Result<PapInvokeOutcome, HelperError> {
    Ok(PapInvokeOutcome::Refused(APP_REFUSED.into()))
}

#[tokio::test(start_paused = true)]
async fn undo_of_a_tabs_verb_reaches_the_tab() {
    let r = rig();
    let _svc = real_undo(&r);
    let id = insert_in_tab(&r, &office(&[(0, "Marks")], 0), 0, b"sheet-a-1").await;
    // Undo starts a new look: the tab's ids aren't what they were.
    r.helper.push_pap(frames(&office(&[(0, "Marks")], 1)));
    r.helper.push_invoke(done(None));
    let said = r.exec.undo_change(id).await.unwrap();
    assert_eq!(said, "Put back: Insert row");
    assert_eq!(undos(&r), [(Some(tab_ids(0, 1).0), json!("sheet-a-1"))]);
    let reads = r.helper.pap_reads();
    assert_eq!(reads.last().unwrap().scope, PapScope::App(OFFICE.into()));
}

#[tokio::test(start_paused = true)]
async fn of_two_tabs_the_one_that_made_the_change_is_asked() {
    let r = rig();
    let _svc = real_undo(&r);
    let two = [(0, "Marks"), (1, "Term2")];
    let id = insert_in_tab(&r, &office(&two, 0), 1, b"sheet-b-1").await;
    r.helper.push_pap(frames(&office(&two, 1)));
    r.helper.push_invoke(done(None));
    r.exec.undo_change(id).await.unwrap();
    assert_eq!(undos(&r), [(Some(tab_ids(1, 1).0), json!("sheet-b-1"))]);
}

/// A tab number is used again: the document there now never made the token,
/// so it says no, and so does every other. Nothing is put back.
#[tokio::test(start_paused = true)]
async fn a_tab_number_another_document_has_now_is_refused_and_nothing_is_put_back() {
    let r = rig();
    let _svc = real_undo(&r);
    let id = insert_in_tab(&r, &office(&[(0, "Marks")], 0), 0, b"sheet-a-1").await;
    let now = [(0, "Other"), (1, "Term2")];
    r.helper.push_pap(frames(&office(&now, 1)));
    r.helper.push_invoke(says_no());
    r.helper.push_invoke(says_no());
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(words.contains("couldn't take it back"), "{words}");
    assert!(words.contains("closed, or changed since"), "{words}");
    // Each was asked once (not its page too), the tab's number first.
    let nodes: Vec<_> = undos(&r).into_iter().map(|(n, _)| n).collect();
    assert_eq!(nodes, [Some(tab_ids(0, 1).0), Some(tab_ids(1, 1).0)]);
}

#[tokio::test(start_paused = true)]
async fn a_closed_tab_is_said_plainly_and_no_other_tab_is_asked() {
    let r = rig();
    let _svc = real_undo(&r);
    let two = [(0, "Marks"), (1, "Term2")];
    let id = insert_in_tab(&r, &office(&two, 0), 0, b"sheet-a-1").await;
    r.helper.push_pap(frames(&office(&[(1, "Term2")], 1)));
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(
        words.contains("That document isn't open any more."),
        "{words}"
    );
    assert!(undos(&r).is_empty());
    assert!(undoable(&r, id), "nothing was put back");
}

/// The only tab's document, so its file copy covers it: what undo puts back
/// once the tab is closed.
#[tokio::test(start_paused = true)]
async fn a_closed_tabs_document_is_put_back_from_the_copy_that_covers_it() {
    let r = rig();
    let _svc = real_undo(&r);
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(tab_ids(0, 0).0, vec![marks.clone()]);
    let mut s = session();
    s.show_tree(office(&[(0, "Marks")], 0));
    r.helper
        .push_invoke_doing(done(Some(b"sheet-a-1")), move || {
            fs::write(marks, "v2").unwrap()
        });
    let node = format!("#{}", tab_ids(0, 0).0);
    r.model.push(
        VERB,
        app_verb(&node, "sheet.insert_row", json!({"above": 3})),
    );
    s.step(&r.deps).await;
    let id = r.screen_history()[0].change_id;
    r.helper.push_pap(frames(&office(&[], 1)));
    let said = r.exec.undo_change(id).await.unwrap();
    assert!(
        said.starts_with("Put back: Insert row in Marks.xlsx."),
        "{said}"
    );
    assert!(said.contains("That document isn't open any more"), "{said}");
    assert_eq!(r.read("Marks.xlsx").as_deref(), Some("v1"));
}

/// With several tabs open nothing says which file is this tab's (or that it
/// has one): the copy never stands in, and no other tab's file is touched.
#[tokio::test(start_paused = true)]
async fn a_closed_tab_never_puts_back_another_tabs_file() {
    let r = rig();
    let _svc = real_undo(&r);
    let term2 = r.file("Term2.xlsx", "t1");
    let two = [(0, "Untitled"), (1, "Term2")];
    r.helper
        .set_shared_documents(tab_ids(0, 0).0, vec![term2.clone()]);
    let id = insert_in_tab(&r, &office(&two, 0), 0, b"sheet-a-1").await;
    let entry = r.screen_history()[0].clone();
    assert_eq!(entry.summary, "Insert row", "never another document's name");
    assert!(entry.fallback.is_none(), "Term2 isn't what it changed");
    r.helper.push_pap(frames(&office(&[(1, "Term2")], 1)));
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(
        words.contains("That document isn't open any more."),
        "{words}"
    );
    assert!(!words.contains("Put back"), "{words}");
    assert_eq!(r.read("Term2.xlsx").as_deref(), Some("t1"));
}

/// The window is closed: said at once, and nothing waited for.
#[tokio::test(start_paused = true)]
async fn a_closed_office_window_is_said_plainly() {
    let r = rig();
    let _svc = real_undo(&r);
    let id = insert_in_tab(&r, &office(&[(0, "Marks")], 0), 0, b"sheet-a-1").await;
    r.helper.push_pap(frames(&tree()));
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(
        words.contains("That app's window isn't open any more."),
        "{words}"
    );
    assert_eq!(r.helper.pap_reads().len(), 1);
}

/// An undo that may have happened is never tried in another tab.
#[tokio::test(start_paused = true)]
async fn an_undo_that_may_have_happened_is_not_tried_elsewhere() {
    let maybe: [Result<PapInvokeOutcome, HelperError>; 4] = [
        Ok(PapInvokeOutcome::Failed(TIMED_OUT.into())),
        Ok(PapInvokeOutcome::HandOver("Please check.".into())),
        Ok(PapInvokeOutcome::Paused),
        Err(HelperError::Failed("The helper stopped.".into())),
    ];
    for answer in maybe {
        let r = rig();
        let _svc = real_undo(&r);
        let two = [(0, "Marks"), (1, "Term2")];
        let id = insert_in_tab(&r, &office(&two, 0), 0, b"sheet-a-1").await;
        r.helper.push_pap(frames(&office(&two, 1)));
        r.helper.push_invoke(answer.clone());
        let words = r.exec.undo_change(id).await.unwrap_err().to_string();
        assert!(words.contains("couldn't take it back"), "{words}");
        assert_eq!(undos(&r).len(), 1, "asked once after {answer:?}");
    }
}

/// Two windows of an app each offer the verb at an index of their own: the
/// first says no, the next is asked; after a timeout it isn't.
#[tokio::test(start_paused = true)]
async fn every_window_that_offers_the_verb_is_asked_until_one_may_have_done_it() {
    let mut nodes: Vec<Node> = tree().iter().cloned().collect();
    for n in &mut nodes {
        if n.id == 1 {
            n.children = vec![4, 5];
        }
    }
    let second = Node {
        id: 5,
        actions: vec![130],
        ..nodes.iter().find(|n| n.id == 4).unwrap().clone()
    };
    nodes.retain(|n| [1, 4].contains(&n.id));
    nodes.push(second);
    let mut two = Mirror::from_tree(SEQ, 1, nodes, None);
    let mut actions = tree().actions().to_vec();
    let mut other = actions.iter().find(|a| a.index == 121).unwrap().clone();
    other.index = 130;
    actions.push(other);
    two.set_actions(actions);
    for (first, asked) in [
        (says_no(), vec![Some(4), Some(5)]),
        (
            Ok(PapInvokeOutcome::Failed(TIMED_OUT.into())),
            vec![Some(4)],
        ),
    ] {
        let r = rig();
        let _svc = real_undo(&r);
        let mut s = session();
        r.helper.push_invoke(done(Some(b"notes-1")));
        step(&r, &mut s, VERB, app_verb("#4", "notes.new", json!({}))).await;
        r.helper.push_pap(frames(&two));
        r.helper.push_invoke(first);
        r.helper.push_invoke(done(None));
        let id = r.screen_history()[0].change_id;
        let said = r.exec.undo_change(id).await;
        assert_eq!(said.is_ok(), asked.len() == 2, "{said:?}");
        let nodes: Vec<_> = undos(&r).into_iter().map(|(n, _)| n).collect();
        assert_eq!(nodes, asked);
    }
}

/// A helper just started has the window before the tab's own tree: undo
/// looks again, for a while.
#[tokio::test(start_paused = true)]
async fn undo_waits_a_moment_for_the_tabs_tree() {
    let r = rig();
    let _svc = real_undo(&r);
    let two = [(0, "Marks"), (1, "Term2")];
    let id = insert_in_tab(&r, &office(&two, 0), 0, b"sheet-a-1").await;
    r.helper.push_pap(frames(&office(&[], 1)));
    r.helper.push_pap(frames(&office(&[(1, "Term2")], 1)));
    r.helper.push_pap(frames(&office(&two, 1)));
    r.helper.push_invoke(done(None));
    r.exec.undo_change(id).await.unwrap();
    assert_eq!(undos(&r), [(Some(tab_ids(0, 1).0), json!("sheet-a-1"))]);
}

/// The tab's page started its tree over between the read and the undo:
/// nothing was sent, so it is looked for again.
#[tokio::test(start_paused = true)]
async fn a_tab_whose_ids_changed_meanwhile_is_found_again() {
    let r = rig();
    let _svc = real_undo(&r);
    let one = [(0, "Marks")];
    let id = insert_in_tab(&r, &office(&one, 0), 0, b"sheet-a-1").await;
    r.helper.push_pap(frames(&office(&one, 1)));
    r.helper.push_pap(frames(&office(&one, 2)));
    r.helper.push_invoke(Ok(PapInvokeOutcome::Gone));
    r.helper.push_invoke(done(None));
    r.exec.undo_change(id).await.unwrap();
    let nodes: Vec<_> = undos(&r).into_iter().map(|(n, _)| n).collect();
    assert_eq!(nodes, [Some(tab_ids(0, 1).0), Some(tab_ids(0, 2).0)]);
}

/// The helper reads a tab's name for the risk, as for any node: the undo
/// says the same risk, or the helper would refuse it as changed.
#[tokio::test(start_paused = true)]
async fn the_undo_is_judged_with_the_tabs_name() {
    let r = rig();
    let _svc = real_undo(&r);
    let id = insert_in_tab(&r, &office(&[(0, "Marks")], 0), 0, b"sheet-a-1").await;
    r.helper
        .push_pap(frames(&office(&[(0, "Delete these rows")], 1)));
    r.helper.push_invoke(done(None));
    r.exec.undo_change(id).await.unwrap();
    assert_eq!(r.helper.invokes().last().unwrap().risk, Risk::Delete);
}

/// A verb that says its app can undo it, where nothing offers that undo, is
/// never presented as undoable by it.
#[tokio::test]
async fn a_verb_whose_app_offers_no_undo_is_not_said_to_be_undoable() {
    let r = rig();
    let one = office_without_undo(&[(0, "Marks")]);
    let node = format!("#{}", tab_ids(0, 0).0);
    let insert = || app_verb(&node, "sheet.insert_row", json!({"above": 3}));
    // Its files unknown: a question first.
    let mut s = session();
    s.show_tree(one.clone());
    r.model.push(VERB, insert());
    let SessionState::WaitingApproval { preview, .. } = s.step(&r.deps).await else {
        panic!("no way back: asks first");
    };
    assert!(preview.contains(LIMITED_UNDO), "{preview}");
    // Its file copied: that is its undo, not the token.
    let marks = r.file("Marks.xlsx", "v1");
    r.helper.set_documents(tab_ids(0, 0).0, vec![marks]);
    let mut s = session();
    s.show_tree(one);
    r.model.push(VERB, insert());
    r.helper.push_invoke(done(Some(b"sheet-a-1")));
    assert_eq!(s.step(&r.deps).await, SessionState::Running);
    let entry = r.screen_history().last().unwrap().clone();
    assert!(matches!(
        entry.snapshot.unwrap().kind,
        SnapshotKind::TaskFiles { .. }
    ));
}

/// Undo records from before a tab was kept with the token.
#[tokio::test(start_paused = true)]
async fn a_record_from_before_still_loads_and_works() {
    let old = |app: &str, namespace: &str| -> Snapshot {
        serde_json::from_value(json!({
            "id": "k1",
            "label": "Before: New note",
            "created": {"secs_since_epoch": 1_760_000_000, "nanos_since_epoch": 0},
            "kind": {"AppToken": {
                "app": app,
                "namespace": namespace,
                "window_key": format!("window.{app}"),
                "token": b"old-1".to_vec(),
                "label": "New note",
            }},
        }))
        .expect("an old record loads")
    };
    let store = |r: &Rig| {
        RoutedUndo::staging(Box::new(FallbackUndo::new(r.staging.clone())))
            .with_app_undo(r.slot.clone())
    };
    // Notes: its verbs are on the window.
    let r = rig();
    let _svc = real_undo(&r);
    r.helper.push_pap(frames(&tree()));
    r.helper.push_invoke(done(None));
    store(&r).restore(&old(NOTES, "notes")).await.unwrap();
    assert_eq!(undos(&r), [(Some(4), json!("old-1"))]);
    // An Office tab's, with no tab named: each is asked until one says yes.
    let r = rig();
    let _svc = real_undo(&r);
    let two = [(0, "Marks"), (1, "Term2")];
    r.helper.push_pap(frames(&office(&two, 1)));
    r.helper.push_invoke(says_no());
    r.helper.push_invoke(done(None));
    store(&r).restore(&old(OFFICE, "sheet")).await.unwrap();
    let nodes: Vec<_> = undos(&r).into_iter().map(|(n, _)| n).collect();
    assert_eq!(nodes, [Some(tab_ids(0, 1).0), Some(tab_ids(1, 1).0)]);
}

// ---- several tabs and the files undo; a helper that says not now (review 1) ---------------------

const BUSY: &str = "The app is busy, so I didn't do it.";
const TWO: [(u64, &str); 2] = [(0, "Marks"), (1, "Term2")];

/// A step of `s` on `verb` in tab 0 of `tree`, with a yes if it asks; true
/// when it asked, with what it can't put back.
async fn in_first_tab(r: &Rig, s: &mut Session, tree: &Mirror, verb: &str, params: Value) -> bool {
    s.show_tree(tree.clone());
    let node = format!("#{}", tab_ids(0, 0).0);
    r.model.push(VERB, app_verb(&node, verb, params));
    let st = s.step(&r.deps).await;
    let SessionState::WaitingApproval { id, preview, .. } = st else {
        assert_eq!(st, SessionState::Running);
        return false;
    };
    assert!(preview.contains(LIMITED_UNDO), "{preview}");
    s.approve(id);
    s.show_tree(tree.clone());
    assert_eq!(s.step(&r.deps).await, SessionState::Running);
    true
}

/// Export PDF is undone by the files, and in one of several tabs nothing
/// says which file is its own: it asks first, and no tab's file is copied.
/// So does a verb whose app offers no undo, for the same reason.
#[tokio::test]
async fn a_files_undo_in_one_of_several_tabs_asks_and_copies_no_tabs_file() {
    for (tree, verb, params) in [
        (office(&TWO, 0), "sheet.export_pdf", json!({})),
        (
            office_without_undo(&TWO),
            "sheet.insert_row",
            json!({"above": 3}),
        ),
    ] {
        let r = rig();
        let files = vec![r.file("Marks.xlsx", "m1"), r.file("Term2.xlsx", "t1")];
        r.helper.set_shared_documents(tab_ids(0, 0).0, files);
        r.helper.push_invoke(done(None));
        let mut s = session();
        assert!(
            in_first_tab(&r, &mut s, &tree, verb, params).await,
            "{verb} asks first"
        );
        assert_eq!(r.task_dirs(), 0, "{verb} copied nothing");
        let entry = r.screen_history()[0].clone();
        assert!(!entry.summary.contains("xlsx"), "{}", entry.summary);
        assert!(!undoable(&r, entry.change_id), "never said to be undoable");
    }
}

/// The student saves the other tab's file between two exports of one task:
/// undoing either never puts the older one back.
#[tokio::test]
async fn undo_of_an_export_keeps_what_the_student_saved_in_another_tab() {
    for undone in [0, 1] {
        let r = rig();
        let files = vec![r.file("Marks.xlsx", "m1"), r.file("Term2.xlsx", "t1")];
        r.helper.set_shared_documents(tab_ids(0, 0).0, files);
        let tree = office(&TWO, 0);
        let mut s = session();
        r.helper.push_invoke(done(None));
        in_first_tab(&r, &mut s, &tree, "sheet.export_pdf", json!({})).await;
        r.file("Term2.xlsx", "saved by the student");
        r.helper.push_invoke(done(None));
        in_first_tab(&r, &mut s, &tree, "sheet.export_pdf", json!({})).await;
        let id = r.screen_history()[undone].change_id;
        let _ = r.exec.undo_change(id).await;
        assert_eq!(
            r.read("Term2.xlsx").as_deref(),
            Some("saved by the student"),
            "undoing export {undone}"
        );
    }
}

/// A file the step itself names is still copied, whatever the tabs have open.
#[tokio::test]
async fn a_file_the_step_names_is_still_copied_in_one_of_several_tabs() {
    let r = rig();
    let term2 = r.file("Term2.xlsx", "t1");
    let named = r.file("Photo.png", "p1");
    r.helper.set_shared_documents(3, vec![term2]);
    r.helper.set_file_token("tokP", &named);
    let mut s = session();
    let rename = json!({"file": "tokP", "name": "P2.png"});
    step(&r, &mut s, VERB, app_verb("#3", "files.rename", rename)).await;
    r.helper.push_invoke(done(None));
    say_yes(&r, &mut s).await;
    let copies: Vec<String> = walk(&r.staging)
        .into_iter()
        .filter_map(|p| fs::read_to_string(p).ok())
        .collect();
    assert!(copies.iter().any(|c| c == "p1"), "{copies:?}");
    assert!(!copies.iter().any(|c| c == "t1"), "{copies:?}");
}

/// The helper said no before it sent anything (the app was busy, or the
/// tab's name changed since the read): the page that has the token hasn't
/// been asked, so it is, with a new read. One that said no itself isn't.
#[tokio::test(start_paused = true)]
async fn a_tab_the_helper_could_not_ask_is_asked_again() {
    for not_sent in [CHANGED, BUSY] {
        let r = rig();
        let _svc = real_undo(&r);
        let id = insert_in_tab(&r, &office(&TWO, 0), 0, b"sheet-a-1").await;
        r.helper.push_pap(frames(&office(&TWO, 1)));
        r.helper
            .push_invoke(Ok(PapInvokeOutcome::Refused(not_sent.into())));
        r.helper.push_invoke(says_no());
        r.helper.push_invoke(done(None));
        r.exec.undo_change(id).await.unwrap();
        let nodes: Vec<_> = undos(&r).into_iter().map(|(n, _)| n).collect();
        let (first, second) = (Some(tab_ids(0, 1).0), Some(tab_ids(1, 1).0));
        assert_eq!(nodes, [first, second, first], "after {not_sent:?}");
        assert_eq!(r.helper.pap_reads().len(), 2);
    }
}

/// Never asked in all that time: the reason is said, not that the document
/// may have been closed.
#[tokio::test(start_paused = true)]
async fn an_undo_that_could_not_be_asked_says_why() {
    let r = rig();
    let _svc = real_undo(&r);
    let one = [(0, "Marks")];
    let id = insert_in_tab(&r, &office(&one, 0), 0, b"sheet-a-1").await;
    r.helper.push_pap(frames(&office(&one, 1)));
    for _ in 0..100 {
        r.helper
            .push_invoke(Ok(PapInvokeOutcome::Refused(BUSY.into())));
    }
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(words.contains(BUSY), "{words}");
    assert!(!words.contains("closed"), "{words}");
    let asked = undos(&r).len();
    assert!((2..=30).contains(&asked), "asked {asked} times in 5 s");
    assert!(undoable(&r, id), "it may be tried again");
}

/// The window is open and has no undo for it any more: not called closed.
#[tokio::test(start_paused = true)]
async fn an_open_window_with_no_undo_is_not_called_closed() {
    let r = rig();
    let _svc = real_undo(&r);
    let mut s = session();
    r.helper.push_invoke(done(Some(b"notes-1")));
    step(&r, &mut s, VERB, app_verb("#4", "notes.new", json!({}))).await;
    let mut now = tree();
    now.set_actions(
        tree()
            .actions()
            .iter()
            .filter(|a| a.id != "notes.undo")
            .cloned()
            .collect(),
    );
    r.helper.push_pap(frames(&now));
    let id = r.screen_history()[0].change_id;
    let words = r.exec.undo_change(id).await.unwrap_err().to_string();
    assert!(!words.contains("isn't open"), "{words}");
    assert!(
        words.contains("That app's window can't take it back any more."),
        "{words}"
    );
}
