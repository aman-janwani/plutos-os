//! Computer control with "This device only" on (Task 38): the text loop on
//! the on-device model named by `local_agent_model`, with no picture taken
//! and no cloud call made. Without that model, or with the text loop off,
//! look and do refuse in today's words.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use image::{ImageFormat, Rgba, RgbaImage};
use pikko_agent::computer::consent::{FileAccess, ScreenAccess};
use pikko_agent::computer::pap::rights::{app_name, question_summary};
use pikko_agent::computer::service::{
    CLOUD_LOOK_SENTENCE, ComputerService, DEVICE_ONLY_WORDS, HelperFactory, VisionSource,
};
use pikko_agent::computer::session::{
    CANT_READ_ON_DEVICE, PICTURE_NEEDS_CLOUD, waiting_hidden_words,
};
use pikko_agent::computer::*;
use pikko_agent::ipc::{Response, SessionPhase, SessionView, Where};
use pikko_agent::lock::LockWatch;
use pikko_agent::model::{
    ModelChooser, ModelError, OpenAiCompatClient, SpendTracker, Used, VisionRoute, VisionSetupError,
};
use pikko_agent::models_cmd::{ModelKey, parse_key, read_models, set_model};
use pikko_agent::secrets::{MemoryStore, SecretStore};
use serde_json::{Value, json};
use uuid::Uuid;

const DONE: &str = "computer__session__done";
const LOOK: &str = "computer__screen__look";
const ACT: &str = "computer__node__act";

// ---- the rig ------------------------------------------------------------------

fn png() -> Vec<u8> {
    let img = RgbaImage::from_fn(200, 150, |x, y| {
        Rgba([(x % 200) as u8 + 30, (y % 100) as u8 + 60, 200, 255])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

struct Unlocked;
impl LockWatch for Unlocked {
    fn locked(&self) -> bool {
        false
    }
}

/// A cloud model that must never be reached.
struct CloudPanics;
#[async_trait]
impl VisionModel for CloudPanics {
    async fn next_action(
        &self,
        _: &str,
        _: &[u8],
        _: &str,
        _: &[String],
    ) -> Result<(String, Value), ModelError> {
        panic!("the cloud model was called");
    }
    async fn next_action_turns(
        &self,
        _: &str,
        _: &[pikko_agent::computer::pap::Turn],
        _: Option<&[u8]>,
    ) -> Result<(String, Value), ModelError> {
        panic!("the cloud model was called");
    }
    async fn describe(&self, _: &[u8], _: &str) -> Result<String, ModelError> {
        panic!("the cloud model was called");
    }
    async fn describe_outline(&self, _: &str) -> Result<String, ModelError> {
        panic!("the cloud model was called");
    }
}

struct Source {
    device_only: AtomicBool,
    /// The on-device model; none: `local_agent_model` is not set.
    local: Mutex<Option<Arc<FakeVisionModel>>>,
    /// How many times a cloud route was asked for (with device-only on, it panics).
    cloud_asks: AtomicUsize,
    /// A working cloud model, for a session that starts on the cloud; none:
    /// a model that panics if called.
    cloud: Mutex<Option<Arc<FakeVisionModel>>>,
}

/// What `route_local_text` says with no `local_agent_model` (model.rs).
const NO_LOCAL_MODEL: &str = "I don't know which on-device model to use yet. Choose one with: pikko models set local_agent_model <id>";

#[async_trait]
impl VisionSource for Source {
    fn device_only(&self) -> bool {
        self.device_only.load(SeqCst)
    }
    async fn cloud_route(&self) -> Result<VisionRoute, VisionSetupError> {
        self.cloud_asks.fetch_add(1, SeqCst);
        if self.device_only.load(SeqCst) {
            panic!("a cloud route was asked for with \"This device only\" on");
        }
        let model: Arc<dyn VisionModel> = match &*self.cloud.lock().unwrap() {
            Some(m) => m.clone(),
            None => Arc::new(CloudPanics),
        };
        Ok(VisionRoute {
            model,
            budget: Arc::new(NoBudget),
            used: Used::Cloud,
        })
    }
    async fn local_route(&self) -> Result<VisionRoute, VisionSetupError> {
        match &*self.local.lock().unwrap() {
            Some(m) => Ok(VisionRoute {
                model: m.clone(),
                budget: Arc::new(NoBudget),
                used: Used::Local,
            }),
            None => Err(VisionSetupError(NO_LOCAL_MODEL.into())),
        }
    }
}

struct Factory {
    helper: Arc<FakeHelper>,
    starts: AtomicUsize,
}
impl HelperFactory for Factory {
    fn start(&self) -> Result<Arc<dyn InputHelper>, String> {
        self.starts.fetch_add(1, SeqCst);
        Ok(self.helper.clone())
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    computer: Arc<ComputerService>,
    helper: Arc<FakeHelper>,
    local: Arc<FakeVisionModel>,
    source: Arc<Source>,
    factory: Arc<Factory>,
    events: Arc<pikko_agent::events::EventHub>,
}

/// "This device only" on, an on-device model set, and `[pap]` as `pap`.
fn rig_with(pap: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let access = Arc::new(FileAccess(dir.path().join("screen-access")));
    access.set(true).unwrap();
    let helper = Arc::new(FakeHelper::new());
    helper.set_screens(vec![Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 150.0,
    }]);
    helper.push_step(
        vec![],
        Capture {
            png: png(),
            origin: Point { x: 0.0, y: 0.0 },
            scale: 1.0,
        },
    );
    let local = Arc::new(FakeVisionModel::new());
    let source = Arc::new(Source {
        device_only: AtomicBool::new(true),
        local: Mutex::new(Some(local.clone())),
        cloud_asks: AtomicUsize::new(0),
        cloud: Mutex::new(None),
    });
    let factory = Arc::new(Factory {
        helper: helper.clone(),
        starts: AtomicUsize::new(0),
    });
    let events = Arc::new(pikko_agent::events::EventHub::new());
    let computer = ComputerService::new(
        access,
        Arc::new(Unlocked),
        events.clone(),
        source.clone(),
        factory.clone(),
        Arc::new(FakeClock::new()),
        Duration::from_secs(30),
    );
    let config = dir.path().join("config.toml");
    std::fs::write(&config, pap).unwrap();
    computer.set_pap_config(config);
    Rig {
        _dir: dir,
        computer,
        helper,
        local,
        source,
        factory,
        events,
    }
}

const TEXT_ON: &str = "[pap]\ntext_loop = true\nsettle_ms = 0\n";

fn rig() -> Rig {
    rig_with(TEXT_ON)
}

/// The practice window (2) on the desktop (1), with an "Apply" button (5)
/// and four named fields, as the helper's snapshot at seq 10.
fn pap_frames() -> Vec<Vec<u8>> {
    pap_frames_with(false)
}

/// As [`pap_frames`]; with `unnamed`, the window also has a button with no
/// name, so its page is thin however few nodes `thin_min_nodes` asks for
/// (`is_thin`: a control the model can't tell apart).
fn pap_frames_with(unnamed: bool) -> Vec<Vec<u8>> {
    use pap_tree::{Mirror, Node, RectI, Role, States};
    let named = |id: u64, role: Role, name: &str, actions: Vec<u32>| Node {
        name: name.into(),
        states: States::ENABLED,
        bounds: Some(RectI {
            x: 10,
            y: 10 * id as i32,
            w: 50,
            h: 8,
        }),
        actions,
        ..Node::new(id, role)
    };
    let mut nodes = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![2],
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some("window.org.pikkoos.CcPractice".into()),
            name: "Practice".into(),
            bounds: Some(RectI {
                x: 0,
                y: 0,
                w: 200,
                h: 150,
            }),
            children: vec![5, 6, 7, 8, 9],
            ..Node::new(2, Role::Window)
        },
        named(5, Role::Button, "Apply", vec![1]),
    ];
    for (id, name) in [(6, "To"), (7, "Subject"), (8, "Cc"), (9, "Body")] {
        nodes.push(named(id, Role::TextInput, name, vec![2]));
    }
    if unnamed {
        nodes[1].children.push(10);
        nodes.push(named(10, Role::Button, "", vec![1]));
    }
    let m = Mirror::from_tree(10, 1, nodes, Some(6));
    let mut strings = pap_schema::StringTable::default();
    let parts = m.to_snapshot(&mut strings);
    pap_schema::encode_parts(11 - parts.len() as u64, &parts)
}

fn approval_id(r: &Response) -> Uuid {
    match r {
        Response::NeedsApproval { id, .. } => *id,
        other => panic!("expected a question, got {other:?}"),
    }
}

fn refused(r: Response) -> String {
    match r {
        Response::Refused { message, .. } => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

async fn run_session(r: &Rig, goal: &str) -> Response {
    let ask = r.computer.start(goal.into(), false).await;
    let started = r.computer.approve(approval_id(&ask)).await.expect("ours");
    until("the session to end", || !r.computer.session_active()).await;
    started
}

fn events(rx: &mut tokio::sync::broadcast::Receiver<Response>) -> Vec<Response> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(e) => out.push(e),
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => break,
        }
    }
    out
}

fn views(seen: &[Response]) -> Vec<SessionView> {
    seen.iter()
        .filter_map(|e| match e {
            Response::Session(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

fn turns_text(c: &ModelCall) -> String {
    pikko_agent::computer::pap::turns_text("g", &c.turns)
}

// ---- the brief's tests ----------------------------------------------------------

#[tokio::test]
async fn device_only_with_local_model_runs_text_loop() {
    let r = rig();
    r.helper.push_pap(pap_frames());
    r.local
        .push(ACT, json!({ "node": "#6", "action": "focus" }));
    r.local.push(DONE, json!({ "summary": "Applied." }));
    run_session(&r, "Press Apply").await;
    let calls = r.local.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls.iter().all(|c| c.by_turns), "the text loop");
    assert!(calls.iter().all(|c| c.picture.is_none()), "no picture");
    assert!(
        turns_text(&calls[0]).contains("\"Apply\""),
        "{}",
        turns_text(&calls[0])
    );
    assert_eq!(r.helper.invokes().len(), 1, "the named action ran");
    assert_eq!(r.helper.captures(), 0);
    let log = r.computer.last_session_log();
    assert!(
        log.iter().any(|s| s.text.starts_with("Finished")),
        "{log:?}"
    );
    assert_eq!(r.source.cloud_asks.load(SeqCst), 0);
}

#[tokio::test]
async fn device_only_never_captures() {
    // Every window is thin (fewer than 50 named nodes, and a button with no
    // name): on the cloud a picture would go with each step.
    let r = rig_with("[pap]\ntext_loop = true\nsettle_ms = 0\nthin_min_nodes = 50\n");
    r.helper.push_pap(pap_frames_with(true));
    r.local.push(LOOK, json!({}));
    r.local.push(DONE, json!({ "summary": "ok" }));
    run_session(&r, "Press Apply").await;
    assert_eq!(r.helper.captures(), 0, "no picture taken");
    let calls = r.local.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    for c in &calls {
        assert!(c.picture.is_none());
        assert!(c.png.is_empty());
        // The model is told why it gets no picture.
        let t = turns_text(c);
        assert!(t.contains(PICTURE_NEEDS_CLOUD), "{t}");
    }
    // And the step log says so.
    let log = r.computer.last_session_log();
    assert!(log.iter().any(|s| s.text == PICTURE_NEEDS_CLOUD), "{log:?}");
    assert_eq!(
        PICTURE_NEEDS_CLOUD,
        "Part of this screen can only be read with a picture, which needs the cloud."
    );
}

#[tokio::test]
async fn device_only_never_calls_cloud() {
    let r = rig();
    let mut rx = r.events.subscribe();
    r.helper.push_pap(pap_frames());
    r.local.push(LOOK, json!({}));
    r.local
        .push(ACT, json!({ "node": "#6", "action": "focus" }));
    r.local.push(DONE, json!({ "summary": "Done." }));
    // A whole session, then a look: the cloud route panics if asked for,
    // and its model panics if called.
    run_session(&r, "Fill the form").await;
    r.local.push_text("A practice window with an Apply button.");
    let ask = r.computer.look(None).await;
    let looked = r.computer.approve(approval_id(&ask)).await.expect("ours");
    assert!(matches!(looked, Response::Looked { .. }), "{looked:?}");
    assert_eq!(r.source.cloud_asks.load(SeqCst), 0);
    assert_eq!(r.helper.captures(), 0);
    let seen = events(&mut rx);
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, Response::CloudUse { active: true })),
        "the cloud indicator never came on: {seen:?}"
    );
    assert!(
        seen.iter().all(|e| match e {
            Response::Session(v) => v.place == Some(Where::Device),
            Response::NeedsApproval { place, .. } | Response::Question { place, .. } =>
                *place == Some(Where::Device),
            Response::Looked { place, .. } => *place == Some(Where::Device),
            _ => true,
        }),
        "{seen:?}"
    );
}

#[tokio::test]
async fn device_only_without_local_model_keeps_todays_words() {
    // No on-device model, with the text loop on: the route's own words say
    // how to choose one (founder's ruling, fix round 1).
    let r = rig();
    *r.source.local.lock().unwrap() = None;
    assert_eq!(refused(r.computer.look(None).await), NO_LOCAL_MODEL);
    assert_eq!(
        refused(r.computer.start("x".into(), false).await),
        NO_LOCAL_MODEL
    );
    // A model, but the text loop off: a picture would be needed every step.
    // (The text loop is on by default on the PAP branch, so it is turned
    // off by name.)
    {
        let r = rig_with("[pap]\ntext_loop = false\n");
        assert_eq!(refused(r.computer.look(None).await), DEVICE_ONLY_WORDS);
        assert_eq!(
            refused(r.computer.start("x".into(), false).await),
            DEVICE_ONLY_WORDS
        );
        assert_eq!(r.factory.starts.load(SeqCst), 0);
        assert!(r.computer.pending().is_empty());
        assert!(r.local.calls().is_empty());
    }
    assert_eq!(r.factory.starts.load(SeqCst), 0);
    assert!(r.computer.pending().is_empty());
    assert_eq!(r.source.cloud_asks.load(SeqCst), 0);
}

#[tokio::test]
async fn device_only_hides_an_unanswered_app_asks_and_goes_on() {
    // The founder's ruling on Tasks 24 and 38: with "This device only" on,
    // an app whose first-use question has no answer is hidden (left out of
    // the tree), its question is asked, and the session goes on on the
    // device: no picture, no cloud, no giving up.
    let r = rig();
    // A rights gate with nothing saved: the practice app isn't built in,
    // so it is unanswered.
    r.computer
        .set_pap_rights(r._dir.path().join("pap-rights.toml"));
    let mut rx = r.events.subscribe();
    r.helper.push_pap(pap_frames());
    r.local.push(LOOK, json!({}));
    r.local
        .push(DONE, json!({ "summary": "Nothing I may use." }));
    run_session(&r, "Press Apply").await;
    let calls = r.local.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls.iter().all(|c| c.by_turns && c.picture.is_none()));
    let text = turns_text(&calls[1]);
    assert!(!text.contains("Apply"), "the app's tree is hidden: {text}");
    let name = app_name("org.pikkoos.CcPractice");
    assert!(text.contains(&waiting_hidden_words(&name)), "{text}");
    assert!(!text.contains("blacked out"), "{text}");
    assert_eq!(r.helper.captures(), 0);
    assert_eq!(r.source.cloud_asks.load(SeqCst), 0);
    // Its question was asked.
    let seen = events(&mut rx);
    assert!(
        seen.iter().any(|e| matches!(
            e,
            Response::NeedsApproval { summary, .. } if *summary == question_summary(&name)
        )),
        "{seen:?}"
    );
    // The session went on to the model's own end, not CANT_READ_ON_DEVICE.
    let log = r.computer.last_session_log();
    assert!(
        log.iter().any(|s| s.text.starts_with("Finished")),
        "{log:?}"
    );
    assert!(!log.iter().any(|s| s.text.contains(CANT_READ_ON_DEVICE)));
}

#[tokio::test]
async fn device_only_a_slow_read_takes_no_picture() {
    // The merge of the bench fixes and Task 38: a read too slow to send
    // falls back to a picture step on the cloud; on the device it can't,
    // so the session stops in the device's words, with no picture taken.
    let r = rig();
    let mut rx = r.events.subscribe();
    r.helper
        .fail_reads_with(HelperError::Failed("I couldn't read the screen.".into()));
    run_session(&r, "Press Apply").await;
    assert_eq!(r.helper.captures(), 0);
    assert!(r.local.calls().is_empty());
    assert_eq!(r.source.cloud_asks.load(SeqCst), 0);
    let seen = views(&events(&mut rx));
    let last = seen.last().expect("a view");
    assert_eq!(last.phase, SessionPhase::GaveUp);
    assert!(last.text.starts_with(CANT_READ_ON_DEVICE), "{}", last.text);
}

#[tokio::test]
async fn start_question_says_device() {
    let r = rig();
    let mut rx = r.events.subscribe();
    let ask = r.computer.start("Turn on Bluetooth".into(), false).await;
    match &ask {
        Response::NeedsApproval {
            summary,
            details,
            approve_label,
            place,
            ..
        } => {
            assert_eq!(summary, "Use your computer to: Turn on Bluetooth");
            assert_eq!(
                details,
                &vec![pikko_agent::computer::session::start_preview(
                    "Turn on Bluetooth"
                )],
                "no cloud sentence and no cost"
            );
            assert!(!details.iter().any(|d| d == CLOUD_LOOK_SENTENCE));
            assert_eq!(approve_label.as_deref(), Some("Start"));
            assert_eq!(*place, Some(Where::Device));
        }
        other => panic!("{other:?}"),
    }
    let q = r.computer.pending().remove(0);
    assert_eq!(q.place, Some(Where::Device));
    r.helper.push_pap(pap_frames());
    r.local.push(DONE, json!({ "summary": "Bluetooth is on." }));
    match r.computer.approve(q.id).await.expect("ours") {
        Response::Session(v) => {
            assert_eq!(v.phase, SessionPhase::Starting);
            assert_eq!(v.place, Some(Where::Device));
        }
        other => panic!("{other:?}"),
    }
    until("the session to end", || !r.computer.session_active()).await;
    let seen = views(&events(&mut rx));
    assert_eq!(seen.last().map(|v| v.phase), Some(SessionPhase::Done));
    assert!(
        seen.iter().all(|v| v.place == Some(Where::Device)),
        "{seen:?}"
    );
}

// ---- around them ----------------------------------------------------------------

#[tokio::test]
async fn device_only_look_reads_the_tree_without_a_picture() {
    let r = rig();
    r.helper.push_pap(pap_frames());
    r.local.push_text("A practice form with an Apply button.");
    let ask = r.computer.look(None).await;
    match &ask {
        Response::NeedsApproval { details, place, .. } => {
            assert!(!details.iter().any(|d| d == CLOUD_LOOK_SENTENCE));
            assert_eq!(*place, Some(Where::Device));
        }
        other => panic!("{other:?}"),
    }
    match r.computer.approve(approval_id(&ask)).await.expect("ours") {
        Response::Looked { description, place } => {
            assert_eq!(description, "A practice form with an Apply button.");
            assert_eq!(place, Some(Where::Device));
        }
        other => panic!("{other:?}"),
    }
    let d = r.local.describe_calls();
    assert_eq!(d.len(), 1);
    assert!(d[0].picture.is_none(), "no picture");
    assert!(d[0].png.is_empty());
    assert!(d[0].outline.contains("\"Apply\""), "{}", d[0].outline);
    assert_eq!(r.helper.captures(), 0);
    assert_eq!(
        r.helper.bar_states(),
        vec![BarState::Looking, BarState::Hidden]
    );
    assert!(r.helper.pap_ends() >= 1, "the trees are let go");
}

#[tokio::test]
async fn device_only_with_no_readable_tree_stops_without_a_picture() {
    // The helper can't read app trees (the Mac's, an old one): on the
    // cloud the session would go on with screenshots; here it stops.
    let r = rig();
    r.local.push(DONE, json!({ "summary": "never" }));
    run_session(&r, "Press Apply").await;
    assert_eq!(r.helper.captures(), 0);
    assert!(r.local.calls().is_empty());
    // The look says the same.
    let ask = r.computer.look(None).await;
    let m = refused(r.computer.approve(approval_id(&ask)).await.expect("ours"));
    assert_eq!(m, CANT_READ_ON_DEVICE);
    assert_eq!(r.helper.captures(), 0);
}

#[tokio::test]
async fn the_last_words_of_a_session_that_cannot_read_say_why() {
    let r = rig();
    let mut rx = r.events.subscribe();
    run_session(&r, "Press Apply").await;
    let seen = views(&events(&mut rx));
    let last = seen.last().expect("a view");
    assert_eq!(last.phase, SessionPhase::GaveUp);
    assert!(last.text.starts_with(CANT_READ_ON_DEVICE), "{}", last.text);
}

#[tokio::test]
async fn a_question_asked_on_the_device_still_runs_after_device_only_goes_off() {
    let r = rig();
    r.helper.push_pap(pap_frames());
    r.local.push(DONE, json!({ "summary": "ok" }));
    let ask = r.computer.start("x".into(), false).await;
    r.source.device_only.store(false, SeqCst);
    assert!(matches!(
        r.computer.approve(approval_id(&ask)).await.expect("ours"),
        Response::Session(_)
    ));
    until("the session to end", || !r.computer.session_active()).await;
    assert_eq!(r.local.calls().len(), 1, "the device's model, as asked");
    assert_eq!(r.helper.captures(), 0);
}

// ---- the route and the model on the wire ------------------------------------------

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn done_reply() -> Value {
    json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[
        {"id":"c1","type":"function","function":{"name":"computer__session__done","arguments":"{\"summary\":\"ok\"}"}}]}}]})
}

async fn server() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(done_reply()))
        .mount(&s)
        .await;
    s
}

fn chooser(local: &MockServer, cloud: &MockServer, models: &std::path::Path) -> ModelChooser {
    let store = MemoryStore::default();
    store.set(pikko_agent::model::OPENROUTER_KEY, "k").unwrap();
    ModelChooser::new(
        Arc::new(OpenAiCompatClient::local(
            format!("{}/v1", local.uri()),
            "chat",
        )),
        format!("{}/v1", cloud.uri()),
        "cloud-model".into(),
        Arc::new(store),
        Arc::new(SpendTracker::new(0.0)),
    )
    .with_models_file(models.to_path_buf())
    .with_local_url(format!("{}/v1", local.uri()))
}

#[tokio::test]
async fn the_local_route_uses_local_agent_model_with_a_short_prompt_and_few_tools() {
    let local = server().await;
    let cloud = server().await;
    let d = tempfile::tempdir().unwrap();
    let models = d.path().join("models.toml");
    std::fs::write(
        &models,
        "cloud_vision_model = \"test/cloud\"\nlocal_agent_model = \"test/on-device\"\n",
    )
    .unwrap();
    let c = chooser(&local, &cloud, &models);
    c.set_device_only(true);
    let route = c.vision_handle().route_local_text().await.unwrap();
    assert_eq!(route.used, Used::Local);
    // No spending check: the cap is 0 and the step still goes.
    assert!(route.budget.before_model_call());
    assert!(route.budget.step_estimate(500_000).is_none());
    let turns = [pikko_agent::computer::pap::Turn::Outline(
        "[#5] button \"Apply\"".into(),
    )];
    route
        .model
        .next_action_turns("Press Apply", &turns, None)
        .await
        .unwrap();
    assert!(cloud.received_requests().await.unwrap().is_empty());
    let reqs = local.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 1);
    let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(body["model"], "test/on-device");
    let system = body["messages"][0]["content"].as_str().unwrap();
    assert_eq!(system, device_system_prompt());
    assert!(system.len() < text_loop_system_prompt().len());
    assert!(
        body["messages"][1]["content"].is_string(),
        "text only: {}",
        body["messages"][1]
    );
    let names: Vec<&str> = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), device_tool_schemas().len());
    assert!(names.len() < text_loop_tool_schemas().len());
    for must in [
        "computer__node__act",
        "computer__node__read_text",
        "computer__session__done",
        "computer__session__give_up",
    ] {
        assert!(names.contains(&must), "{names:?}");
    }
    for never in [
        "computer__screen__look",
        "computer__pointer__click",
        "computer__pointer__drag",
    ] {
        assert!(!names.contains(&never), "{names:?}");
    }
}

#[tokio::test]
async fn the_local_route_never_sends_a_picture_even_if_given_one() {
    let local = server().await;
    let cloud = server().await;
    let d = tempfile::tempdir().unwrap();
    let models = d.path().join("models.toml");
    std::fs::write(&models, "local_agent_model = \"test/on-device\"\n").unwrap();
    let route = chooser(&local, &cloud, &models)
        .vision_handle()
        .route_local_text()
        .await
        .unwrap();
    let turns = [pikko_agent::computer::pap::Turn::Outline(String::new())];
    route
        .model
        .next_action_turns("g", &turns, Some(&png()))
        .await
        .unwrap();
    let reqs = local.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert!(body["messages"][1]["content"].is_string());
    assert!(!String::from_utf8_lossy(&reqs[0].body).contains("image_url"));
}

#[tokio::test]
async fn the_local_route_without_local_agent_model_says_how_to_set_it() {
    let local = server().await;
    let cloud = server().await;
    let d = tempfile::tempdir().unwrap();
    let models = d.path().join("models.toml");
    // A local vision model is not the agent model.
    std::fs::write(&models, "local_vision_model = \"test/v\"\n").unwrap();
    let e = chooser(&local, &cloud, &models)
        .vision_handle()
        .route_local_text()
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("pikko models set local_agent_model <id>"), "{e}");
    assert!(local.received_requests().await.unwrap().is_empty());
    assert!(cloud.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_local_route_refuses_a_server_off_this_device() {
    let cloud = server().await;
    let d = tempfile::tempdir().unwrap();
    let models = d.path().join("models.toml");
    std::fs::write(&models, "local_agent_model = \"test/on-device\"\n").unwrap();
    for far in [
        "http://192.0.2.1:11434/v1",
        "https://example.org/v1",
        "nonsense",
    ] {
        let c = ModelChooser::new(
            Arc::new(OpenAiCompatClient::local(far.into(), "chat")),
            format!("{}/v1", cloud.uri()),
            "cloud-model".into(),
            Arc::new(MemoryStore::default()),
            Arc::new(SpendTracker::new(0.0)),
        )
        .with_models_file(models.clone())
        .with_local_url(far.into());
        assert!(c.vision_handle().route_local_text().await.is_err(), "{far}");
    }
    for near in [
        "http://127.0.0.1:11434/v1",
        "http://localhost:8080/v1",
        "http://[::1]:11434/v1",
    ] {
        let c = ModelChooser::new(
            Arc::new(OpenAiCompatClient::local(near.into(), "chat")),
            format!("{}/v1", cloud.uri()),
            "cloud-model".into(),
            Arc::new(MemoryStore::default()),
            Arc::new(SpendTracker::new(0.0)),
        )
        .with_models_file(models.clone())
        .with_local_url(near.into());
        assert!(c.vision_handle().route_local_text().await.is_ok(), "{near}");
    }
}

#[tokio::test]
async fn the_chooser_source_routes_device_only_to_the_local_agent_model() {
    use pikko_agent::computer::service::ChooserVision;
    let local = server().await;
    let cloud = server().await;
    let d = tempfile::tempdir().unwrap();
    let models = d.path().join("models.toml");
    std::fs::write(&models, "local_agent_model = \"test/on-device\"\n").unwrap();
    let c = chooser(&local, &cloud, &models);
    let source = ChooserVision(c.vision_handle());
    let route = source.local_route().await.unwrap();
    assert_eq!(route.used, Used::Local);
}

#[tokio::test]
async fn the_on_device_look_is_text_only() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"choices":[{"message":{"role":"assistant","content":"A form."}}]}),
        ))
        .mount(&s)
        .await;
    let m = OpenAiVisionModel::on_device(Arc::new(OpenAiCompatClient::local(
        format!("{}/v1", s.uri()),
        "test/on-device",
    )));
    assert_eq!(
        m.describe_outline("[#5] button \"Apply\"").await.unwrap(),
        "A form."
    );
    let reqs = s.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    let user = body["messages"][1]["content"].as_str().unwrap();
    assert!(user.contains("Apply"), "{user}");
    assert!(!String::from_utf8_lossy(&reqs[0].body).contains("image_url"));
}

// ---- `pikko models set local_agent_model` ---------------------------------------

#[test]
fn local_agent_model_can_be_set_and_local_vision_model_still_cannot() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("models.toml");
    std::fs::write(&p, "# mine\ncloud_vision_model = \"a/b\"\n").unwrap();
    let key = parse_key("local_agent_model").unwrap();
    assert_eq!(key, ModelKey::LocalAgent);
    assert_eq!(key.name(), "local_agent_model");
    set_model(&p, key, "qwen2.5:7b-instruct").unwrap();
    let m = read_models(&p).unwrap();
    assert_eq!(m.local_agent_model.as_deref(), Some("qwen2.5:7b-instruct"));
    assert_eq!(m.cloud_vision_model.as_deref(), Some("a/b"));
    assert!(std::fs::read_to_string(&p).unwrap().contains("# mine"));
    // The vision key stays refused, without contradicting the text model.
    let e = parse_key("local_vision_model").unwrap_err();
    assert!(!e.contains("arrives in an update"), "{e}");
    assert!(e.contains("pikko models set local_agent_model <id>"), "{e}");
    let e = parse_key("favourite_colour").unwrap_err();
    assert!(e.contains("cloud_vision_model"), "{e}");
    assert!(e.contains("local_agent_model"), "{e}");
}

// ---- fix round 1 -------------------------------------------------------------------

/// With "This device only" on and the text loop on, the real chooser's
/// words reach the person: how to choose a model, and why an address off
/// this computer isn't used.
#[tokio::test]
async fn device_only_says_the_routes_own_words() {
    let d = tempfile::tempdir().unwrap();
    let models = d.path().join("models.toml");
    for (file, url, words) in [
        (
            "",
            "http://127.0.0.1:11434/v1",
            "pikko models set local_agent_model <id>",
        ),
        (
            "local_agent_model = \"test/on-device\"\n",
            "http://192.0.2.1:11434/v1",
            "isn't on this computer",
        ),
    ] {
        std::fs::write(&models, file).unwrap();
        let c = ModelChooser::new(
            Arc::new(OpenAiCompatClient::local(url.into(), "chat")),
            "http://127.0.0.1:1/v1".into(),
            "cloud-model".into(),
            Arc::new(MemoryStore::default()),
            Arc::new(SpendTracker::new(0.0)),
        )
        .with_models_file(models.clone())
        .with_local_url(url.into());
        c.set_device_only(true);
        let r = rig();
        let computer = ComputerService::new(
            {
                let access = Arc::new(FileAccess(d.path().join("screen-access")));
                access.set(true).unwrap();
                access
            },
            Arc::new(Unlocked),
            r.events.clone(),
            Arc::new(pikko_agent::computer::service::ChooserVision(
                c.vision_handle(),
            )),
            r.factory.clone(),
            Arc::new(FakeClock::new()),
            Duration::from_secs(30),
        );
        let config = d.path().join("config.toml");
        std::fs::write(&config, TEXT_ON).unwrap();
        computer.set_pap_config(config);
        let m = refused(computer.look(None).await);
        assert!(m.contains(words), "{m}");
        assert!(!m.contains("arrives in an update"), "{m}");
        let m = refused(computer.start("x".into(), false).await);
        assert!(m.contains(words), "{m}");
    }
}

/// A cloud session that is running when "This device only" is switched on
/// stops before its next model call, in words, and sends nothing more.
#[tokio::test]
async fn device_only_switched_on_mid_session_stops_the_cloud_session() {
    let r = rig();
    r.source.device_only.store(false, SeqCst);
    let cloud = Arc::new(FakeVisionModel::new());
    *r.source.cloud.lock().unwrap() = Some(cloud.clone());
    let source = r.source.clone();
    // The switch goes on while the first model call is out.
    cloud.on_call(move |n| {
        if n == 0 {
            source.device_only.store(true, SeqCst);
        }
    });
    cloud.push(
        "computer__pointer__scroll",
        json!({ "direction": "down", "amount": 1 }),
    );
    cloud.push(
        "computer__pointer__scroll",
        json!({ "direction": "down", "amount": 1 }),
    );
    cloud.push(DONE, json!({ "summary": "never" }));
    let mut rx = r.events.subscribe();
    let ask = r.computer.start("Scroll".into(), false).await;
    let started = r.computer.approve(approval_id(&ask)).await.expect("ours");
    assert!(matches!(started, Response::Session(_)), "{started:?}");
    until("the session to end", || !r.computer.session_active()).await;
    assert_eq!(cloud.calls().len(), 1, "no model call after the switch");
    assert_eq!(r.helper.captures(), 1, "no picture after the switch");
    let seen = views(&events(&mut rx));
    let last = seen.last().expect("a view");
    assert_eq!(last.phase, SessionPhase::Stopped, "{seen:?}");
    assert_eq!(
        last.text,
        pikko_agent::computer::service::DEVICE_ONLY_STOPPED,
        "{seen:?}"
    );
    assert!(!r.events.cloud_in_use(), "the cloud indicator is off");
}

/// The local client sends the outline only where it was told: a redirect
/// from the server on this computer is not followed.
#[tokio::test]
async fn the_local_client_follows_no_redirect() {
    let far = server().await;
    let near = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(307).insert_header(
            "location",
            format!("{}/v1/chat/completions", far.uri()).as_str(),
        ))
        .mount(&near)
        .await;
    let m = OpenAiVisionModel::on_device(Arc::new(OpenAiCompatClient::local(
        format!("{}/v1", near.uri()),
        "test/on-device",
    )));
    let turns = [pikko_agent::computer::pap::Turn::Outline(
        "[#5] button \"Apply\" secret-outline".into(),
    )];
    assert!(m.next_action_turns("g", &turns, None).await.is_err());
    assert_eq!(near.received_requests().await.unwrap().len(), 1);
    assert!(
        far.received_requests().await.unwrap().is_empty(),
        "the redirect was followed"
    );
}
