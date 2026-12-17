//! What the Wayland half needs of a provider: answers that wait for the tree
//! that shows them, the app's own verbs, and frames marked with how they may
//! travel.

use std::cell::RefCell;
use std::rc::Rc;

use accesskit::{
    Action, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, TreeId, TreeInfo,
    TreeUpdate,
};
use pap_accesskit::{Carry, Delivery, Provider, Transport, VerbHandler};
use pap_schema::{Body, Frame, MAX_PART_BYTES, decode_frame, pb};
use pap_tree::{Action as Verb, Mirror, ParamSpec, Risk, UndoKind};

const NOW: u64 = 1_000_000;

/// Frames as sent, with how each may travel.
type Sent = Vec<(Vec<u8>, Carry)>;

#[derive(Clone, Default)]
struct Wire {
    sent: Rc<RefCell<Sent>>,
}

impl Transport for Wire {
    fn send(&mut self, frame: Vec<u8>, carry: Carry) -> Delivery {
        self.sent.borrow_mut().push((frame, carry));
        Delivery::Taken
    }
}

#[derive(Default)]
struct App {
    asked: Vec<ActionRequest>,
}

#[derive(Default)]
struct Verbs {
    asked: Vec<(String, Vec<pb::ParamValue>)>,
}

impl ActionHandler for App {
    fn do_action(&mut self, request: ActionRequest) {
        self.asked.push(request);
    }
}

impl ActivationHandler for App {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        None
    }
}

impl VerbHandler for Verbs {
    fn do_verb(&mut self, verb: &str, params: &[pb::ParamValue]) {
        self.asked.push((verb.to_owned(), params.to_vec()));
    }
}

struct Rig {
    p: Provider<Wire>,
    wire: Wire,
    mirror: Mirror,
    app: App,
    verbs: Verbs,
}

impl Rig {
    fn new() -> Rig {
        let wire = Wire::default();
        let mut r = Rig {
            p: Provider::new(wire.clone()),
            wire,
            mirror: Mirror::new(),
            app: App::default(),
            verbs: Verbs::default(),
        };
        r.p.update_if_active(|| window("Save")).unwrap();
        r.p.activate(&mut r.app).unwrap();
        r.read();
        r
    }

    fn read(&mut self) -> Vec<(Frame, Carry)> {
        let sent = std::mem::take(&mut *self.wire.sent.borrow_mut());
        sent.into_iter()
            .map(|(bytes, carry)| {
                let f = decode_frame(&bytes, MAX_PART_BYTES).unwrap();
                self.mirror.apply(&f).unwrap();
                (f, carry)
            })
            .collect()
    }

    fn answers(&mut self) -> Vec<pb::InvokeResult> {
        self.read()
            .into_iter()
            .filter_map(|(f, _)| match f.body {
                Body::InvokeResult(r) => Some(r),
                _ => None,
            })
            .collect()
    }

    fn call(&mut self, inv: &pb::Invoke) {
        self.p.invoke_with(inv, NOW, &mut self.app, &mut self.verbs);
    }

    fn save(&self) -> u64 {
        self.mirror.iter().find(|n| n.name == "Save").unwrap().id
    }
}

/// A window with one button (1) named `save`, and a long note (2).
fn window(save: &str) -> TreeUpdate {
    let mut root = Node::new(Role::Window);
    root.set_children(vec![NodeId(1), NodeId(2)]);
    let mut button = Node::new(Role::Button);
    button.set_label(save);
    button.add_action(Action::Click);
    let mut note = Node::new(Role::MultilineTextInput);
    note.set_label("Note");
    note.set_value("0123456789 ".repeat(4_000));
    TreeUpdate {
        nodes: vec![(NodeId(0), root), (NodeId(1), button), (NodeId(2), note)],
        tree: Some(TreeInfo::new(NodeId(0))),
        tree_id: TreeId::ROOT,
        focus: NodeId(0),
    }
}

fn press(request_id: u64, node: u64) -> pb::Invoke {
    pb::Invoke {
        request_id,
        node: Some(node),
        action: 1,
        deadline_unix_ms: NOW + 2_000,
        ..pb::Invoke::default()
    }
}

fn status(r: &pb::InvokeResult) -> pb::InvokeStatus {
    pb::InvokeStatus::try_from(r.status).unwrap()
}

// ---- answers ----------------------------------------------------------------

#[test]
fn an_answer_waits_its_time_for_a_tree_and_then_goes_without() {
    let mut r = Rig::new();
    let save = r.save();
    r.call(&press(1, save));
    assert_eq!(r.app.asked.len(), 1);
    assert!(r.answers().is_empty());
    // Not yet: it waits for the app's next tree a while.
    let due = r.p.poll(NOW + 1).expect("a time to look again");
    assert_eq!(due, NOW + pap_accesskit::ANSWER_HOLD_MS);
    assert!(r.answers().is_empty());
    // The app showed nothing: done, and nothing names a frame.
    assert_eq!(r.p.poll(due), None);
    let got = r.answers();
    assert_eq!(got.len(), 1);
    assert_eq!(
        (status(&got[0]), got[0].result_seq),
        (pb::InvokeStatus::Done, 0)
    );
}

#[test]
fn an_answer_never_waits_past_the_deadline() {
    let mut r = Rig::new();
    let save = r.save();
    let soon = pb::Invoke {
        deadline_unix_ms: NOW + 10,
        ..press(1, save)
    };
    r.call(&soon);
    assert_eq!(r.p.poll(NOW + 1), Some(NOW + 10));
    r.p.poll(NOW + 10);
    assert_eq!(r.answers().len(), 1);
}

#[test]
fn an_invoke_sent_again_while_its_answer_waits_runs_once() {
    let mut r = Rig::new();
    let save = r.save();
    r.call(&press(1, save));
    r.call(&press(1, save));
    assert_eq!(r.app.asked.len(), 1);
    r.p.update_if_active(|| window("Saved")).unwrap();
    let got = r.answers();
    assert_eq!(got.len(), 1);
    assert_ne!(got[0].result_seq, 0);
    // Asked once more after that, it gets the same answer and runs not again.
    r.call(&press(1, save));
    assert_eq!(r.answers(), got);
    assert_eq!(r.app.asked.len(), 1);
}

#[test]
fn refusals_do_not_wait() {
    let mut r = Rig::new();
    let save = r.save();
    let late = pb::Invoke {
        deadline_unix_ms: NOW - 1,
        ..press(1, save)
    };
    r.call(&late);
    r.call(&press(2, 999));
    let got = r.answers();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].message.as_deref(), Some("late"));
    assert!(got.iter().all(|a| status(a) == pb::InvokeStatus::Refused));
    assert!(r.app.asked.is_empty());
}

#[test]
fn a_reader_that_goes_takes_no_answers_along() {
    let mut r = Rig::new();
    let save = r.save();
    r.call(&press(1, save));
    r.p.deactivate();
    assert_eq!(r.p.poll(u64::MAX), None);
    assert!(r.wire.sent.borrow().is_empty());
}

#[test]
fn a_lost_answer_is_sent_again_naming_the_tree_as_it_is() {
    let mut r = Rig::new();
    let save = r.save();
    r.call(&press(1, save));
    r.p.update_if_active(|| window("Saved")).unwrap();
    let mut got = r.answers();
    // The transport lost it and the frames around it: a whole tree, then the
    // answer again.
    r.p.resync().unwrap();
    r.p.resend_answer(got.remove(0));
    let frames = r.read();
    let last_tree = frames
        .iter()
        .filter(|(f, _)| !matches!(f.body, Body::InvokeResult(_)))
        .map(|(f, _)| f.header.seq)
        .max()
        .unwrap();
    match &frames.last().unwrap().0.body {
        Body::InvokeResult(a) => assert_eq!(a.result_seq, last_tree),
        other => panic!("not an answer: {other:?}"),
    }
}

// ---- how frames travel ------------------------------------------------------

#[test]
fn a_whole_tree_goes_as_parts_and_answers_as_answers() {
    let mut r = Rig::new();
    r.p.resync().unwrap();
    let frames = r.read();
    // The note is long: its text goes as text deltas between the parts.
    assert!(frames.len() > 2, "{}", frames.len());
    assert!(
        frames
            .iter()
            .any(|(f, _)| matches!(f.body, Body::TextDelta(_)))
    );
    assert!(frames.iter().all(|(_, c)| *c == Carry::Part));
    let save = r.save();
    r.call(&press(1, save));
    r.p.update_if_active(|| window("Saved")).unwrap();
    let frames = r.read();
    let carries: Vec<Carry> = frames.iter().map(|(_, c)| *c).collect();
    assert_eq!(carries, [Carry::Change, Carry::Answer]);
    // A text edit outside a whole tree is a change.
    let mut edited = window("Saved");
    edited.nodes[2].1.set_value("0123456789 ".repeat(3_999));
    r.p.update_if_active(|| edited).unwrap();
    let frames = r.read();
    assert!(!frames.is_empty());
    assert!(frames.iter().all(|(_, c)| *c == Carry::Change));
}

// ---- the app's own verbs ----------------------------------------------------

fn verb(index: u32, id: &str, params: &[(&str, pb::ParamKind)]) -> Verb {
    Verb {
        index,
        id: id.into(),
        label: id.into(),
        params: params
            .iter()
            .map(|&(name, kind)| ParamSpec {
                name: name.into(),
                kind: kind as i32,
                choices: Vec::new(),
            })
            .collect(),
        risk: Risk::Change,
        undo: UndoKind::None,
        shortcut: None,
    }
}

fn call_verb(request_id: u64, index: u32, params: Vec<pb::ParamValue>) -> pb::Invoke {
    pb::Invoke {
        request_id,
        node: None,
        action: index,
        params,
        deadline_unix_ms: NOW + 2_000,
        ..pb::Invoke::default()
    }
}

fn text(name: &str, v: &str) -> pb::ParamValue {
    pb::ParamValue {
        name: name.into(),
        value: Some(pb::param_value::Value::Text(v.into())),
    }
}

fn number(name: &str, v: f64) -> pb::ParamValue {
    pb::ParamValue {
        name: name.into(),
        value: Some(pb::param_value::Value::Number(v)),
    }
}

#[test]
fn app_verbs_are_described_and_run() {
    let mut r = Rig::new();
    let typing = verb(
        100,
        "note.type",
        &[
            ("text", pb::ParamKind::String),
            ("at", pb::ParamKind::Number),
        ],
    );
    r.p.set_verbs(vec![typing.clone(), verb(101, "note.clear", &[])])
        .unwrap();
    r.read();
    assert_eq!(r.mirror.action(100), Some(&typing));
    assert!(r.mirror.action(101).is_some());

    let params = vec![text("text", "hi"), number("at", 2.0)];
    r.call(&call_verb(1, 100, params.clone()));
    assert_eq!(r.verbs.asked, [("note.type".to_owned(), params)]);
    assert!(r.app.asked.is_empty());
    r.p.poll(u64::MAX);
    let got = r.answers();
    assert_eq!(status(&got[0]), pb::InvokeStatus::Done);
    // A whole tree describes them too.
    r.p.resync().unwrap();
    r.read();
    assert_eq!(r.mirror.action(100), Some(&typing));
}

#[test]
fn an_app_verb_is_refused_on_a_node_with_wrong_values_or_unknown() {
    let mut r = Rig::new();
    r.p.set_verbs(vec![verb(
        100,
        "note.type",
        &[("text", pb::ParamKind::String)],
    )])
    .unwrap();
    r.read();
    let save = r.save();
    let asks = [
        // App verbs take no node.
        pb::Invoke {
            node: Some(save),
            ..call_verb(1, 100, vec![text("text", "hi")])
        },
        // A value missing, of the wrong kind, unknown, or twice.
        call_verb(2, 100, Vec::new()),
        call_verb(3, 100, vec![number("text", 1.0)]),
        call_verb(4, 100, vec![text("text", "hi"), text("more", "x")]),
        call_verb(5, 100, vec![text("text", "hi"), text("text", "ho")]),
        // A verb never described.
        call_verb(6, 107, Vec::new()),
    ];
    for inv in &asks {
        r.call(inv);
    }
    let got = r.answers();
    assert_eq!(got.len(), asks.len());
    assert!(
        got.iter().all(|a| status(a) == pb::InvokeStatus::Refused),
        "{got:?}"
    );
    assert!(r.verbs.asked.is_empty());
}

#[test]
fn only_dotted_verbs_from_100_on_are_taken() {
    let mut r = Rig::new();
    r.p.set_verbs(vec![
        verb(1, "press", &[]),
        verb(99, "note.low", &[]),
        verb(100, "nodot", &[]),
        verb(
            101,
            "note.unknown_kind",
            &[("x", pb::ParamKind::Unspecified)],
        ),
        verb(102, "note.good", &[]),
    ])
    .unwrap();
    r.read();
    let ids: Vec<&str> = r.mirror.actions().iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["note.good"]);
}
