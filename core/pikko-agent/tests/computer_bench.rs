//! The benchmark's step timings (Task 7): both loops time their parts and
//! hand one line per step to `deps.bench`; `[pap] bench_log` makes that a
//! JSONL file. The log never holds screen text, names or values.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use image::{ImageFormat, Rgba, RgbaImage};
use pap_schema::{Body, StringTable, encode_frame, encode_parts};
use pap_tree::{Mirror, Node, NodeValue, RectI, Role, States};
use pikko_agent::computer::bench::{BenchPath, BenchSink, Fallback, JsonlSink, StepTiming};
use pikko_agent::computer::pap::{PapInvokeOutcome, PapSettings, Turn, load_pap_settings};
use pikko_agent::computer::*;
use pikko_agent::model::{OpenAiCompatClient, Usage};
use serde_json::{Value, json};

const APP: &str = "org.pikkoos.CcPractice";
const ACT: &str = "computer__node__act";
const CLICK: &str = "computer__pointer__click";
const SCROLL: &str = "computer__pointer__scroll";
const DONE: &str = "computer__session__done";
const GOAL: &str = "Write the practice note";

// Screen text that must never reach the bench log.
const WINDOW_TITLE: &str = "Quarterly Secrets Window";
const FIELD_NAME: &str = "Zanzibar Field";
const FIELD_VALUE: &str = "hunter2-wobbly-value";
const BUTTON_NAME: &str = "Frobnicate Button";
const TYPED: &str = "typed-marigold-text";

fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<RectI> {
    Some(RectI { x, y, w, h })
}

fn node(id: u64, role: Role, name: &str) -> Node {
    Node {
        name: name.into(),
        states: States::ENABLED,
        ..Node::new(id, role)
    }
}

/// The desktop (1) with one window (2): 5 a text field with a value
/// (focused), 6 a button with a press, 7 a label with no actions, and
/// enough named nodes that the tree is never thin.
fn desk_with(edit: impl FnOnce(&mut Vec<Node>)) -> Mirror {
    let mut n = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![2],
            bounds: rect(0, 0, 1440, 900),
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{APP}")),
            name: WINDOW_TITLE.into(),
            bounds: rect(0, 0, 800, 600),
            children: vec![5, 6, 7, 8, 9],
            ..Node::new(2, Role::Window)
        },
        Node {
            value: Some(NodeValue::Text(FIELD_VALUE.into())),
            bounds: rect(10, 10, 300, 30),
            actions: vec![2, 3],
            ..node(5, Role::TextInput, FIELD_NAME)
        },
        Node {
            bounds: rect(10, 50, 100, 30),
            actions: vec![1],
            ..node(6, Role::Button, BUTTON_NAME)
        },
        Node {
            bounds: rect(10, 90, 100, 30),
            ..node(7, Role::Label, "Plain label")
        },
        Node {
            bounds: rect(10, 130, 100, 30),
            actions: vec![2, 3],
            ..node(8, Role::TextInput, "Second field")
        },
        Node {
            bounds: rect(10, 170, 100, 30),
            actions: vec![2, 3],
            ..node(9, Role::TextInput, "Third field")
        },
    ];
    edit(&mut n);
    Mirror::from_tree(0, 1, n, Some(5))
}

fn desk() -> Mirror {
    desk_with(|_| {})
}

fn snap(m: &Mirror, seq: u64) -> Vec<Vec<u8>> {
    let mut strings = StringTable::default();
    let parts = m.to_snapshot(&mut strings);
    let first = seq + 1 - parts.len() as u64;
    encode_parts(first, &parts)
}

fn diff_frame(old: &Mirror, new: &Mirror, base: u64, seq: u64) -> Vec<Vec<u8>> {
    let mut strings = StringTable::default();
    let d = pap_tree::diff(old, new, &mut strings);
    vec![encode_frame(seq, base, &Body::Diff(d))]
}

fn png() -> Vec<u8> {
    let img = RgbaImage::from_fn(200, 150, |x, y| {
        Rgba([(x * 7 % 251) as u8, (y * 13 % 241) as u8, 77, 255])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn capture() -> Capture {
    Capture {
        png: png(),
        origin: Point { x: 0.0, y: 0.0 },
        scale: 1.0,
    }
}

fn element(id: &str, role: &str, name: &str) -> Element {
    Element {
        id: ElementId(id.into()),
        role: role.into(),
        name: name.into(),
        frame: Rect {
            x: 10.0,
            y: 10.0,
            width: 50.0,
            height: 20.0,
        },
        secure: false,
        enabled: true,
        app_bundle: APP.into(),
        window_title: WINDOW_TITLE.into(),
        default_button: false,
        default_button_unknown: false,
    }
}

struct Rig {
    helper: Arc<FakeHelper>,
    model: Arc<FakeVisionModel>,
    deps: SessionDeps,
    log: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

/// A rig whose bench log is a JSONL file, labelled `task` run 2.
fn rig(text_loop: bool) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("bench.jsonl");
    let helper = Arc::new(FakeHelper::new());
    helper.set_screens(vec![Rect {
        x: 0.0,
        y: 0.0,
        width: 1440.0,
        height: 900.0,
    }]);
    helper.push_step(
        vec![
            element("e1", "AXTextField", FIELD_NAME),
            element("e2", "AXButton", BUTTON_NAME),
        ],
        capture(),
    );
    let model = Arc::new(FakeVisionModel::new());
    let mut deps = SessionDeps::new(helper.clone(), model.clone());
    deps.clock = Arc::new(FakeClock::new());
    deps.pap = load_pap_settings(&format!(
        "[pap]\ntext_loop = {text_loop}\nbench_log = \"{}\"\nbench_task = \"settings-bluetooth\"\nbench_run = 2\n",
        log.display()
    ));
    deps.bench = pikko_agent::computer::bench::sink_for(&deps.pap);
    Rig {
        helper,
        model,
        deps,
        log,
        _dir: dir,
    }
}

fn session() -> Session {
    let mut s = Session::new(GOAL);
    let SessionState::WaitingApproval { id, .. } = s.state().clone() else {
        panic!("a new session waits for a yes");
    };
    s.approve(id);
    s
}

async fn step(r: &Rig, s: &mut Session, tool: &str, args: Value) -> SessionState {
    r.model.push(tool, args);
    s.step(&r.deps).await
}

fn scroll() -> Value {
    json!({ "direction": "down", "amount": 1 })
}

fn lines(log: &Path) -> Vec<Value> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).expect("each line is JSON"))
        .collect()
}

/// The step lines (step 0 is the calibration call).
fn steps(log: &Path) -> Vec<Value> {
    lines(log)
        .into_iter()
        .filter(|l| l["step"].as_u64() != Some(0))
        .collect()
}

// ---- the brief's tests ------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn each_step_logs_one_timing_line() {
    for text_loop in [true, false] {
        let r = rig(text_loop);
        r.helper.push_pap(snap(&desk(), 10));
        let mut s = session();
        step(&r, &mut s, SCROLL, scroll()).await;
        step(&r, &mut s, SCROLL, scroll()).await;
        let st = step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
        assert!(matches!(st, SessionState::Done { .. }), "{st:?}");
        let got = steps(&r.log);
        assert_eq!(got.len(), 3, "text_loop {text_loop}: {got:?}");
        let path = if text_loop { "pap" } else { "screenshot" };
        for (i, l) in got.iter().enumerate() {
            assert_eq!(l["step"], json!(i + 1), "{l}");
            assert_eq!(l["path"], path, "{l}");
            assert_eq!(l["task"], "settings-bluetooth", "{l}");
            assert_eq!(l["run"], 2, "{l}");
            for part in ["read_ms", "redact_ms", "model_ms", "act_ms", "settle_ms"] {
                let ms = l[part].as_f64().unwrap_or(-1.0);
                assert!(ms >= 0.0, "{part}: {l}");
            }
            assert!(l["prompt_tokens"].is_null(), "the fake model says no usage");
            assert!(l["fallback"].is_null(), "{l}");
        }
        // Exactly one calibration line, first.
        let all = lines(&r.log);
        assert_eq!(all[0]["step"], 0, "{all:?}");
        assert_eq!(all.iter().filter(|l| l["step"] == 0).count(), 1);
        assert_eq!(r.model.calibrations(), vec![text_loop]);
    }
}

#[tokio::test(start_paused = true)]
async fn bench_log_holds_no_screen_text() {
    // The text loop: a typed value, a press, a read of a value, a diff.
    let r = rig(true);
    let filled = desk_with(|n| {
        n[2].value = Some(NodeValue::Text(format!("{FIELD_VALUE} {TYPED}")));
    });
    r.helper.push_pap(snap(&desk(), 10));
    r.helper.push_pap(diff_frame(&desk(), &filled, 10, 11));
    r.helper.push_pap(snap(&filled, 12));
    r.helper
        .push_invoke(Ok(PapInvokeOutcome::FellBack(Fallback::Point)));
    let mut s = session();
    step(
        &r,
        &mut s,
        ACT,
        json!({ "node": "#5", "action": "set_value", "params": { "value": TYPED } }),
    )
    .await;
    step(&r, &mut s, ACT, json!({ "node": "#6", "action": "press" })).await;
    step(
        &r,
        &mut s,
        "computer__node__read_text",
        json!({ "node": "#5", "from": 0, "len": 40 }),
    )
    .await;
    step(
        &r,
        &mut s,
        "computer__keyboard__type",
        json!({ "text": TYPED }),
    )
    .await;
    step(&r, &mut s, DONE, json!({ "summary": FIELD_VALUE })).await;
    // The screenshot loop: an outline with the names, a click, a summary.
    let r2 = rig(false);
    r2.helper
        .set_element_at(Some(element("e2", "AXButton", BUTTON_NAME)));
    let mut s2 = session();
    step(&r2, &mut s2, CLICK, json!({ "element": "e2" })).await;
    step(&r2, &mut s2, DONE, json!({ "summary": BUTTON_NAME })).await;

    for log in [&r.log, &r2.log] {
        let text = std::fs::read_to_string(log).unwrap();
        assert!(!text.is_empty());
        for secret in [
            WINDOW_TITLE,
            FIELD_NAME,
            FIELD_VALUE,
            BUTTON_NAME,
            TYPED,
            "Plain label",
            "Second field",
            GOAL,
            APP,
        ] {
            assert!(
                !text.contains(secret),
                "{secret:?} in the bench log:\n{text}"
            );
        }
        // Every key is one of the timing fields: nothing else can carry text.
        for l in lines(log) {
            let keys: Vec<&String> = l.as_object().unwrap().keys().collect();
            for k in keys {
                assert!(
                    [
                        "path",
                        "task",
                        "run",
                        "step",
                        "read_ms",
                        "redact_ms",
                        "model_ms",
                        "act_ms",
                        "settle_ms",
                        "settle_reads",
                        "settle_read_ms",
                        "settle_changes",
                        "idle_wake_ms",
                        "idle_stable_ms",
                        "prompt_tokens",
                        "screen_bytes",
                        "picture",
                        "fallback"
                    ]
                    .contains(&k.as_str()),
                    "unexpected key {k}"
                );
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn screenshot_path_logs_picture_bytes() {
    let r = rig(false);
    let mut s = session();
    step(&r, &mut s, SCROLL, scroll()).await;
    let calls = r.model.calls();
    let got = steps(&r.log);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["picture"], true);
    assert_eq!(got[0]["path"], "screenshot");
    // What the model was sent about the screen: the picture and the outline.
    let sent = calls[0].png.len() + calls[0].outline.len();
    assert!(calls[0].png.len() > 1000, "a real picture");
    assert_eq!(got[0]["screen_bytes"], json!(sent));
}

#[tokio::test(start_paused = true)]
async fn pap_path_logs_diff_bytes() {
    let r = rig(true);
    let (a, b) = (
        desk(),
        desk_with(|n| n[2].value = Some(NodeValue::Text("x".into()))),
    );
    r.helper.push_pap(snap(&a, 10));
    r.helper.push_pap(diff_frame(&a, &b, 10, 11));
    r.helper.push_pap(snap(&b, 12));
    let mut s = session();
    step(
        &r,
        &mut s,
        ACT,
        json!({ "node": "#5", "action": "set_value", "params": { "value": "x" } }),
    )
    .await;
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let calls = r.model.calls();
    let got = steps(&r.log);
    assert_eq!(got.len(), 2);
    let Turn::Outline(outline) = &calls[0].turns[0] else {
        panic!("{:?}", calls[0].turns);
    };
    let Some(Turn::Step { diff, .. }) = calls[1].turns.last() else {
        panic!("{:?}", calls[1].turns);
    };
    assert!(!diff.is_empty());
    assert_eq!(got[0]["screen_bytes"], json!(outline.len()), "the outline");
    assert_eq!(got[1]["screen_bytes"], json!(diff.len()), "only the diff");
    assert!(diff.len() < outline.len());
    for l in &got {
        assert_eq!(l["picture"], false, "{l}");
        assert_eq!(l["path"], "pap", "{l}");
    }
}

// ---- more ------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_step_that_ends_the_session_on_an_error_keeps_its_line() {
    // Task 8's list-150 runs ended on a failed read and lost their step
    // lines; any helper error after the model call ends the session the
    // same way.
    let r = rig(true);
    r.helper.push_pap(snap(&desk(), 10));
    r.helper.fail_next_perform(HelperError::Unreachable);
    let mut s = session();
    // A click on the label, which has no press: the helper clicks it.
    let st = step(&r, &mut s, CLICK, json!({ "element": "#7" })).await;
    assert!(matches!(st, SessionState::GaveUp { .. }), "{st:?}");
    let got = steps(&r.log);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["step"], 1);
    assert_eq!(got[0]["path"], "pap");
    assert!(got[0]["read_ms"].as_f64().unwrap() >= 0.0);
}

#[tokio::test(start_paused = true)]
async fn a_picture_step_for_a_window_too_slow_to_read_is_the_pap_paths() {
    let r = rig(true);
    // The practice window, hidden whole: it wasn't read in time.
    let slow = desk_with(|n| {
        n[1].children.clear();
        n[1].name = "window that didn't answer".into();
        n[1].states = States::HIDDEN;
    });
    r.helper.push_pap(snap(&slow, 10));
    let mut s = session();
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let got = steps(&r.log);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["path"], "pap", "a PAP run's step, with a picture");
    assert_eq!(got[0]["picture"], true);
    assert!(!r.model.calls()[0].by_turns, "today's step");
}

#[tokio::test(start_paused = true)]
async fn prompt_tokens_come_from_the_models_usage() {
    let r = rig(true);
    r.helper.push_pap(snap(&desk(), 10));
    r.model.set_calibration_usage(Some(Usage {
        prompt_tokens: 900,
        completion_tokens: 5,
    }));
    r.model.push_usage(Some(Usage {
        prompt_tokens: 1234,
        completion_tokens: 7,
    }));
    let mut s = session();
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let all = lines(&r.log);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0]["step"], 0);
    assert_eq!(all[0]["prompt_tokens"], 900, "the fixed part");
    assert_eq!(all[0]["screen_bytes"], 0);
    assert_eq!(all[1]["prompt_tokens"], 1234);
}

#[tokio::test(start_paused = true)]
async fn fallbacks_are_logged_on_the_pap_path() {
    let r = rig(true);
    r.helper.push_pap(snap(&desk(), 10));
    r.helper
        .push_invoke(Ok(PapInvokeOutcome::FellBack(Fallback::Shortcut)));
    let mut s = session();
    // A press the app didn't do by name.
    step(&r, &mut s, ACT, json!({ "node": "#6", "action": "press" })).await;
    // A press it did.
    step(&r, &mut s, ACT, json!({ "node": "#6", "action": "press" })).await;
    // A click at a point on a node: the model guessed a point. A point
    // outside a canvas asks first (Task 34); the step that asked has no
    // fallback, and its tail after the yes has the guess.
    r.helper
        .set_element_at(Some(element("e7", "AXStaticText", "Plain label")));
    let st = step(&r, &mut s, CLICK, json!({ "x": 50, "y": 100 })).await;
    let SessionState::WaitingApproval { id, .. } = st else {
        panic!("{st:?}");
    };
    s.approve(id);
    s.step(&r.deps).await;
    // A click on a node with no press: the helper clicks its centre.
    step(&r, &mut s, CLICK, json!({ "element": "#7" })).await;
    let got: Vec<Value> = steps(&r.log)
        .iter()
        .map(|l| l["fallback"].clone())
        .collect();
    assert_eq!(
        got,
        vec![
            json!("shortcut"),
            Value::Null,
            Value::Null,
            json!("guessed_point"),
            json!("point")
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_yes_finishes_its_step_on_the_same_line_number() {
    let r = rig(true);
    r.helper.push_pap(snap(&desk(), 10));
    let mut s = session();
    // "Frobnicate" is harmless; a Send is not.
    let send = desk_with(|n| n[3].name = "Send".into());
    r.helper.push_pap(snap(&send, 11));
    step(&r, &mut s, SCROLL, scroll()).await;
    let st = step(&r, &mut s, ACT, json!({ "node": "#6", "action": "press" })).await;
    let SessionState::WaitingApproval { id, .. } = st else {
        panic!("{st:?}");
    };
    s.approve(id);
    s.step(&r.deps).await;
    let got: Vec<u64> = steps(&r.log)
        .iter()
        .map(|l| l["step"].as_u64().unwrap())
        .collect();
    // The yes's action is the tail of step 2: no model call, same number.
    assert_eq!(got, vec![1, 2, 2]);
    let tail = steps(&r.log).pop().unwrap();
    assert_eq!(tail["model_ms"], 0.0);
    assert!(tail["prompt_tokens"].is_null());
    assert_eq!(tail["screen_bytes"], 0);
}

#[tokio::test(start_paused = true)]
async fn no_bench_log_means_no_calibration_and_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let helper = Arc::new(FakeHelper::new());
    helper.push_pap(snap(&desk(), 10));
    let model = Arc::new(FakeVisionModel::new());
    let mut deps = SessionDeps::new(helper.clone(), model.clone());
    deps.pap = PapSettings {
        text_loop: true,
        ..PapSettings::default()
    };
    assert!(deps.pap.bench_log.is_none());
    model.push(DONE, json!({ "summary": "ok" }));
    let mut s = session();
    s.step(&deps).await;
    assert!(model.calibrations().is_empty(), "no extra model call");
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn bench_labels_load_from_pap_and_stay_plain() {
    let s = load_pap_settings(
        "[pap]\nbench_log = \"/tmp/b.jsonl\"\nbench_task = \"mail-send\"\nbench_run = 4\n",
    );
    assert_eq!(s.bench_task, "mail-send");
    assert_eq!(s.bench_run, 4);
    // Anything but a short plain label is left out, so no text rides in it.
    for bad in ["Practice Mail", "a\"b", "x/y", &"a".repeat(65), ""] {
        let s = load_pap_settings(&format!("[pap]\nbench_task = {bad:?}\n"));
        assert_eq!(s.bench_task, "", "{bad:?}");
    }
    let s = load_pap_settings("[pap]\nbench_run = -1\n");
    assert_eq!(s.bench_run, 0);
}

#[test]
fn jsonl_sink_appends_one_line_per_step_and_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.jsonl");
    let sink = JsonlSink(path.clone());
    let t = StepTiming {
        path: BenchPath::Pap,
        task: "list-150".into(),
        run: 1,
        step: 3,
        read_ms: 1.5,
        redact_ms: 0.25,
        model_ms: 640.0,
        act_ms: 4.0,
        settle_ms: 180.0,
        settle_reads: 4,
        settle_read_ms: 120.5,
        settle_changes: 1,
        idle_wake_ms: Some(170.5),
        idle_stable_ms: None,
        prompt_tokens: Some(321),
        screen_bytes: 77,
        picture: false,
        fallback: Some(Fallback::GuessedPoint),
    };
    sink.step(&t);
    sink.step(&t);
    let got = lines(&path);
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[0],
        json!({"path":"pap","task":"list-150","run":1,"step":3,"read_ms":1.5,"redact_ms":0.25,
               "model_ms":640.0,"act_ms":4.0,"settle_ms":180.0,"settle_reads":4,"settle_read_ms":120.5,
               "settle_changes":1,"idle_wake_ms":170.5,"idle_stable_ms":null,"prompt_tokens":321,
               "screen_bytes":77,"picture":false,"fallback":"guessed_point"})
    );
    let back: StepTiming = serde_json::from_value(got[1].clone()).unwrap();
    assert_eq!(back, t);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // A sink that can't write never fails the session.
    JsonlSink(dir.path().join("no/such/dir/b.jsonl")).step(&t);
}

/// The settle is one wait in the helper (Task 29): one call, timed on its
/// own; agentd sees no changes, so it counts none.
#[tokio::test(start_paused = true)]
async fn the_settles_wait_is_logged() {
    let mut r = rig(true);
    r.deps.pap = PapSettings {
        settle_ms: 300,
        ..r.deps.pap.clone()
    };
    r.helper.push_pap(snap(&desk(), 10));
    let mut s = session();
    step(&r, &mut s, SCROLL, scroll()).await;
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let got = steps(&r.log);
    assert_eq!(got[0]["settle_reads"], 1, "{:?}", got[0]);
    assert_eq!(got[0]["settle_changes"], 0, "{:?}", got[0]);
    assert!(got[0]["settle_read_ms"].as_f64().unwrap() >= 0.0);
    assert_eq!(r.helper.pap_waits().len(), 1);
    // The next step reads the whole desktop again: its own read.
    let reads = r.helper.pap_reads();
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(reads[1].keep, "{reads:?}");
    // A step that did nothing on screen has no settle.
    assert_eq!(got[1]["settle_reads"], 0, "{:?}", got[1]);
    assert_eq!(got[1]["settle_changes"], 0);
}

#[tokio::test]
async fn calibration_sends_the_paths_prompt_with_no_picture_and_no_history() {
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices":[{"message":{"role":"assistant","content":"ok"}}],
            "usage":{"prompt_tokens":812,"completion_tokens":1,"total_tokens":813}})))
        .mount(&server)
        .await;
    let client = Arc::new(OpenAiCompatClient::local(
        format!("{}/v1", server.uri()),
        "test/vision-model",
    ));
    let m = OpenAiVisionModel::new(client);
    for text_loop in [true, false] {
        let used = m.calibrate("Select Item 150", text_loop).await.unwrap();
        assert_eq!(used.map(|u| u.prompt_tokens), Some(812));
    }
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 2);
    let tools = |b: &Value| {
        b["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    for (i, text_loop) in [(0, true), (1, false)] {
        let body: Value = serde_json::from_slice(&reqs[i].body).unwrap();
        let user = &body["messages"][1];
        let text = user["content"].as_str().expect("text only: no picture");
        assert!(text.contains("Goal: Select Item 150"), "{text}");
        assert!(text.contains("(none yet)"), "no history: {text}");
        let system = body["messages"][0]["content"].as_str().unwrap();
        if text_loop {
            assert_eq!(system, system_prompt_for(true));
            assert!(tools(&body).contains(&"computer__node__act".to_string()));
        } else {
            assert_eq!(system, system_prompt_for(false));
            assert!(!tools(&body).contains(&"computer__node__act".to_string()));
        }
    }
}

fn system_prompt_for(text_loop: bool) -> String {
    if text_loop {
        text_loop_system_prompt()
    } else {
        system_prompt()
    }
}

// ---- the stage 4 benchmark (Task 30) ------------------------------------------

fn unix_us() -> u64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    u64::try_from(d.as_micros()).unwrap()
}

/// From an app's idle frame (a test build's stamp) to agentd waking from
/// its wait, when the app said idle after the step's action began. Test
/// builds of agentd only.
#[cfg(feature = "test-hooks")]
#[tokio::test(start_paused = true)]
async fn the_wake_after_an_apps_idle_frame_is_logged() {
    let r = rig(true);
    r.helper.push_pap(snap(&desk(), 10));
    // During the wait the app said idle, 40 ms before the wait answered;
    // its tree last changed 12 ms after that.
    r.helper.push_wait_with(|| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        Ok(pap_tree::WaitOutcome::True {
            after_ms: 160,
            idle: Some(pap_tree::IdleMark {
                at_us: unix_us() - 40_000,
                stable_ms: Some(12),
            }),
        })
    });
    // An idle frame from before this step's action: not its own.
    r.helper.push_wait(Ok(pap_tree::WaitOutcome::True {
        after_ms: 150,
        idle: Some(pap_tree::IdleMark {
            at_us: 1_000_000,
            stable_ms: None,
        }),
    }));
    let mut s = session();
    step(&r, &mut s, SCROLL, scroll()).await;
    step(&r, &mut s, SCROLL, scroll()).await;
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let got = steps(&r.log);
    assert_eq!(got.len(), 3, "{got:?}");
    let wake = got[0]["idle_wake_ms"].as_f64().expect("the wake is timed");
    assert!((40.0..5_000.0).contains(&wake), "{:?}", got[0]);
    assert_eq!(got[0]["idle_stable_ms"], json!(12.0), "{:?}", got[0]);
    for l in &got[1..] {
        assert!(l["idle_wake_ms"].is_null(), "{l}");
        assert!(l["idle_stable_ms"].is_null(), "{l}");
    }
    // Every line has both fields, null or not.
    for l in &got {
        assert!(
            l.get("idle_wake_ms").is_some() && l.get("idle_stable_ms").is_some(),
            "{l}"
        );
    }
}

/// agentd built without test hooks never uses a stamp, even one a helper
/// passed on (ADR-0038).
#[cfg(not(feature = "test-hooks"))]
#[tokio::test(start_paused = true)]
async fn a_release_agentd_ignores_an_idle_stamp() {
    let r = rig(true);
    r.helper.push_pap(snap(&desk(), 10));
    r.helper.push_wait_with(|| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        Ok(pap_tree::WaitOutcome::True {
            after_ms: 160,
            idle: Some(pap_tree::IdleMark {
                at_us: unix_us() - 10_000,
                stable_ms: Some(12),
            }),
        })
    });
    let mut s = session();
    step(&r, &mut s, SCROLL, scroll()).await;
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let got = steps(&r.log);
    assert_eq!(got[0]["settle_reads"], 1, "{:?}", got[0]);
    assert!(got[0]["idle_wake_ms"].is_null(), "{:?}", got[0]);
    assert!(got[0]["idle_stable_ms"].is_null(), "{:?}", got[0]);
}
