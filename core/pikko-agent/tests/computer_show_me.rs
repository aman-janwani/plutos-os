//! Do-it-yourself mode (Task 33): the assistant points at each step with
//! marks and waits for the person to do it. It never clicks, types or
//! invokes anything; a step goes on only when the person did it.

use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{ImageFormat, Rgba, RgbaImage};
use pap_schema::{Body, StringTable, decode_frame, encode_frame, encode_parts, pb};
use pap_tree::{Mirror, Node, NodeValue, RectI, Role, States, WaitOutcome, Waiter};
use pikko_agent::computer::pap::{PapSettings, Turn, load_pap_settings};
use pikko_agent::computer::session::{
    SHOW_ME_CANT_TELL, SHOW_ME_NEEDS_TREES, SHOW_ME_PAUSED, SHOW_ME_YOUR_TURN,
};
use pikko_agent::computer::show_me::{self, SHOW_ME_NO_ACT};
use pikko_agent::computer::*;
use serde_json::{Value, json};

const OFFICE: &str = "org.pikkoos.Office";
const SHOW: &str = "computer__teach__show";
const DONE: &str = "computer__session__done";
const LOOK: &str = "computer__screen__look";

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

/// The desktop (1) with Office (2): "Export PDF" (5, key `export.pdf`),
/// "Save" (6, key `save`), "Name" (7, a field with no key), "Bold" (8) and
/// "Italic" (9).
fn desk() -> Mirror {
    let nodes = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![2],
            bounds: rect(0, 0, 1440, 900),
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{OFFICE}")),
            name: "Marks - Office".into(),
            bounds: rect(0, 0, 1000, 700),
            children: vec![5, 6, 7, 8, 9],
            ..Node::new(2, Role::Window)
        },
        Node {
            key: Some("export.pdf".into()),
            bounds: rect(10, 10, 100, 30),
            actions: vec![1],
            ..node(5, Role::Button, "Export PDF")
        },
        Node {
            key: Some("save".into()),
            bounds: rect(120, 10, 100, 30),
            actions: vec![1],
            ..node(6, Role::Button, "Save")
        },
        Node {
            value: Some(NodeValue::Text(String::new())),
            bounds: rect(10, 50, 300, 30),
            actions: vec![2, 3],
            ..node(7, Role::TextInput, "Name")
        },
        Node {
            bounds: rect(230, 10, 60, 30),
            actions: vec![1],
            ..node(8, Role::Button, "Bold")
        },
        Node {
            bounds: rect(300, 10, 60, 30),
            actions: vec![1],
            ..node(9, Role::Button, "Italic")
        },
    ];
    Mirror::from_tree(0, 1, nodes, Some(7))
}

fn snap(m: &Mirror, seq: u64) -> Vec<Vec<u8>> {
    let mut strings = StringTable::default();
    let parts = m.to_snapshot(&mut strings);
    let first = seq + 1 - parts.len() as u64;
    encode_parts(first, &parts)
}

fn png() -> Vec<u8> {
    let img = RgbaImage::from_fn(200, 150, |x, y| {
        Rgba([(x % 200) as u8 + 30, (y % 100) as u8 + 60, 200, 255])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

struct Rig {
    helper: Arc<FakeHelper>,
    model: Arc<FakeVisionModel>,
    deps: SessionDeps,
}

fn rig(pap: PapSettings) -> Rig {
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
    helper.push_pap(snap(&desk(), 10));
    let model = Arc::new(FakeVisionModel::new());
    let mut deps = SessionDeps::new(helper.clone(), model.clone());
    deps.clock = Arc::new(FakeClock::new());
    deps.pap = pap;
    Rig {
        helper,
        model,
        deps,
    }
}

fn text_on() -> PapSettings {
    PapSettings {
        text_loop: true,
        ..PapSettings::default()
    }
}

/// A lesson the person said yes to.
fn lesson() -> Session {
    let mut s = Session::new("Export the workbook as a PDF");
    s.show_me();
    let SessionState::WaitingApproval { id, .. } = s.state().clone() else {
        panic!("a new session waits for a yes");
    };
    s.approve(id);
    s
}

fn logs(s: &Session) -> Vec<String> {
    s.steps().iter().map(|l| l.text.clone()).collect()
}

async fn step(r: &Rig, s: &mut Session, tool: &str, args: Value) -> SessionState {
    r.model.push(tool, args);
    s.step(&r.deps).await
}

/// The mark on Export PDF, as the model sends it.
fn arrow_on(node: &str) -> Value {
    json!({ "marks": [{ "kind": "arrow", "node": node, "text": "Press this" }] })
}

const FIVE_MIN: Duration = Duration::from_secs(300);

// ---- the brief's tests ------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn show_me_never_acts() {
    let r = rig(text_on());
    let mut s = lesson();
    // Everything that acts, as the model might name it anyway.
    let acts = [
        (
            "computer__pointer__click",
            json!({ "element": "[export.pdf]" }),
        ),
        ("computer__pointer__click", json!({ "x": 50, "y": 20 })),
        (
            "computer__pointer__drag",
            json!({ "from": { "x": 1, "y": 1 }, "to": { "x": 9, "y": 9 } }),
        ),
        (
            "computer__pointer__scroll",
            json!({ "direction": "down", "amount": 1 }),
        ),
        ("computer__keyboard__type", json!({ "text": "Asha" })),
        ("computer__keyboard__press", json!({ "combo": "enter" })),
        ("computer__app__open", json!({ "name": "Office" })),
        (
            "computer__node__act",
            json!({ "node": "[export.pdf]", "action": "press" }),
        ),
        (
            "computer__app__verb",
            json!({ "verb": "sheet.export_pdf", "params": {} }),
        ),
        (
            "computer__node__read_text",
            json!({ "node": "[#7]", "from": 0, "len": 10 }),
        ),
    ];
    for (tool, args) in &acts {
        let st = step(&r, &mut s, tool, args.clone()).await;
        assert_eq!(st, SessionState::Running, "{tool}");
    }
    // A step it may do: point, and wait for the person.
    let st = step(&r, &mut s, SHOW, arrow_on("[export.pdf]")).await;
    assert_eq!(st, SessionState::Running);
    let st = step(&r, &mut s, DONE, json!({ "summary": "You exported it." })).await;
    assert!(matches!(st, SessionState::Done { .. }), "{st:?}");

    assert_eq!(r.helper.performed(), vec![], "nothing was done on screen");
    assert!(r.helper.invokes().is_empty(), "nothing was invoked");
    let refused = logs(&s).iter().filter(|l| *l == SHOW_ME_NO_ACT).count();
    assert_eq!(refused, acts.len(), "{:?}", logs(&s));
    // Every model call was a lesson's.
    let calls = r.model.calls();
    assert_eq!(calls.len(), acts.len() + 2);
    assert!(calls.iter().all(|c| c.lesson && c.picture.is_none()));
    // The one wait: for the person's own press.
    assert_eq!(
        r.helper.pap_waits(),
        vec![("pressed export.pdf".to_string(), FIVE_MIN)]
    );
}

#[test]
fn the_lesson_offers_nothing_that_acts() {
    let names = show_me::tool_names();
    for must in [
        LOOK,
        DONE,
        "computer__session__give_up",
        "computer__session__ask_user",
    ] {
        assert!(names.iter().any(|n| n == must), "{must} in {names:?}");
    }
    for n in &names {
        assert!(
            n == LOOK || n.starts_with("computer__teach__") || n.starts_with("computer__session__"),
            "{n} is offered"
        );
    }
    for wire in [
        "computer__pointer__click",
        "computer__pointer__drag",
        "computer__pointer__scroll",
        "computer__keyboard__type",
        "computer__keyboard__press",
        "computer__app__open",
        "computer__node__act",
        "computer__app__verb",
        "computer__node__read_text",
    ] {
        assert!(!show_me::offered(wire), "{wire}");
        assert!(!names.iter().any(|n| n == wire), "{wire}");
    }
    // The teach tool (Task 32), when there, says what else ends a step.
    for t in show_me::tool_schemas() {
        if t["function"]["name"] == SHOW {
            assert!(t["function"]["parameters"]["properties"]["wait_for"].is_object());
        }
    }
    assert!(show_me::system_prompt().contains("You never act on the screen yourself"));
}

#[tokio::test(start_paused = true)]
async fn advances_only_on_student_press() {
    let r = rig(text_on());
    let mut s = lesson();
    // Five minutes and no press: the lesson pauses, and the model isn't
    // asked for another step.
    r.helper.push_wait(Ok(WaitOutcome::TimedOut));
    let st = step(&r, &mut s, SHOW, arrow_on("[export.pdf]")).await;
    assert_eq!(
        st,
        SessionState::Paused {
            why: "I waited 5 minutes for you to do this step, so I paused.".into()
        }
    );
    assert_eq!(r.model.calls().len(), 1);
    assert_eq!(
        r.helper.pap_waits(),
        vec![("pressed export.pdf".to_string(), FIVE_MIN)]
    );
    // Resume: the model points again, and the person presses it.
    s.resume();
    r.helper.push_wait(Ok(WaitOutcome::True { after_ms: 4000 }));
    let st = step(&r, &mut s, SHOW, arrow_on("export.pdf")).await;
    assert_eq!(st, SessionState::Running);
    assert!(
        logs(&s).contains(&"You did this step (pressed export.pdf).".to_string()),
        "{:?}",
        logs(&s)
    );
    // Only then the next step: the model is asked again, and told.
    let st = step(&r, &mut s, DONE, json!({ "summary": "Done." })).await;
    assert!(matches!(st, SessionState::Done { .. }), "{st:?}");
    assert_eq!(r.model.calls().len(), 3);
    let Some(Turn::Step { did, .. }) = r.model.calls()[2].turns.last().cloned() else {
        panic!("the last turn says what was done");
    };
    assert!(did.contains("You did this step"), "{did}");
}

#[tokio::test(start_paused = true)]
async fn agent_invoke_does_not_count_as_student_press() {
    // A lesson never invokes: what it waits for is the person's press.
    let r = rig(text_on());
    let mut s = lesson();
    step(&r, &mut s, SHOW, arrow_on("[export.pdf]")).await;
    assert!(r.helper.invokes().is_empty());
    let (cond, _) = r.helper.pap_waits()[0].clone();
    // That condition, as the helper checks it: an invoke's press (the
    // agent's, `by_user` false) never makes it true; the person's does.
    let t0 = Instant::now();
    let mut m = desk();
    let mut w = Waiter::new(pap_tree::parse(&cond).unwrap(), FIVE_MIN, t0);
    let press = |seq: u64, by_user: bool| {
        let bytes = encode_frame(
            seq,
            seq - 1,
            &Body::Activated(pb::Activated { node: 5, by_user }),
        );
        decode_frame(&bytes, 1 << 20).unwrap()
    };
    let a = m.apply(&press(1, false)).unwrap();
    w.applied(&m, &a);
    assert_eq!(w.check(&m, t0 + Duration::from_millis(10)), None);
    let a = m.apply(&press(2, true)).unwrap();
    w.applied(&m, &a);
    assert!(matches!(
        w.check(&m, t0 + Duration::from_millis(20)),
        Some(WaitOutcome::True { .. })
    ));
}

// ---- more of the lesson -----------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_typing_step_waits_for_what_the_model_said() {
    let r = rig(text_on());
    let mut s = lesson();
    // The helper waits at most 10 s at a time for a value: asked again
    // until it comes, with the bar saying it is their turn.
    r.helper.push_wait(Ok(WaitOutcome::TimedOut));
    r.helper.push_wait(Ok(WaitOutcome::TimedOut));
    r.helper.push_wait(Ok(WaitOutcome::True { after_ms: 100 }));
    let args = json!({
        "marks": [{ "kind": "highlight", "node": "[#7]" }],
        "wait_for": "value [#7] = \"Asha\"",
    });
    let st = step(&r, &mut s, SHOW, args).await;
    assert_eq!(st, SessionState::Running);
    let waits = r.helper.pap_waits();
    assert_eq!(waits.len(), 3, "{waits:?}");
    assert!(waits.iter().all(|(c, _)| c == "value [#7] = \"Asha\""));
    assert!(
        r.helper
            .bar_during_waits()
            .iter()
            .all(|b| *b == Some(BarState::NeedsYou(SHOW_ME_YOUR_TURN.into())))
    );
    // A condition time alone makes true is never a step.
    let st = step(
        &r,
        &mut s,
        SHOW,
        json!({ "marks": [{ "kind": "arrow", "node": "[save]" }], "wait_for": "settled 100" }),
    )
    .await;
    assert_eq!(st, SessionState::Running);
    assert_eq!(r.helper.pap_waits().len(), 3);
    assert!(logs(&s).contains(&show_me::SHOW_ME_BAD_WAIT.to_string()));
    // A node not in the tree: nothing to wait for.
    step(&r, &mut s, SHOW, arrow_on("[nowhere]")).await;
    assert_eq!(r.helper.pap_waits().len(), 3);
    assert!(logs(&s).contains(&show_me::SHOW_ME_NO_NODE.to_string()));
    // A step's time is the config's.
    let pap = load_pap_settings("[pap]\ntext_loop = true\nshow_me_step_ms = 90000\n");
    assert_eq!(pap.show_me_step_ms, 90_000);
    assert_eq!(PapSettings::default().show_me_step_ms, 300_000);
    let r = rig(pap);
    let mut s = lesson();
    step(&r, &mut s, SHOW, arrow_on("[save]")).await;
    assert_eq!(
        r.helper.pap_waits(),
        vec![("pressed save".to_string(), Duration::from_secs(90))]
    );
}

#[tokio::test(start_paused = true)]
async fn the_persons_input_pauses_and_stop_ends() {
    // Their own input that isn't the press: paused, in plain words.
    let r = rig(text_on());
    let mut s = lesson();
    r.helper.push_wait(Ok(WaitOutcome::Interrupted));
    let st = step(&r, &mut s, SHOW, arrow_on("[export.pdf]")).await;
    assert_eq!(
        st,
        SessionState::Paused {
            why: SHOW_ME_PAUSED.into()
        }
    );
    // Stop during the wait ends the lesson.
    let r = rig(text_on());
    let mut s = lesson();
    r.helper.push_wait(Ok(WaitOutcome::Stopped));
    let st = step(&r, &mut s, SHOW, arrow_on("[export.pdf]")).await;
    assert_eq!(st, SessionState::Stopped);
    // A step the helper can't watch (an app the bridge reads): handed over.
    let r = rig(text_on());
    let mut s = lesson();
    r.helper
        .push_wait(Err(HelperError::Failed(pap_tree::CANT_WAIT.into())));
    let st = step(&r, &mut s, SHOW, arrow_on("[export.pdf]")).await;
    assert_eq!(
        st,
        SessionState::HandedOver {
            reason: SHOW_ME_CANT_TELL.into()
        }
    );
    assert!(r.helper.performed().is_empty() && r.helper.invokes().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_lesson_needs_the_apps_trees() {
    let r = rig(PapSettings {
        text_loop: false,
        ..PapSettings::default()
    });
    let mut s = lesson();
    let st = step(&r, &mut s, LOOK, json!({})).await;
    assert_eq!(
        st,
        SessionState::GaveUp {
            reason: SHOW_ME_NEEDS_TREES.into()
        }
    );
    assert!(r.model.calls().is_empty());
    assert_eq!(r.helper.captures(), 0);
    // An ordinary session is unchanged.
    assert!(!Session::new("x").is_show_me());
}
