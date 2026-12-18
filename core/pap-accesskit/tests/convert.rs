//! AccessKit tree updates in, PAP frames out, and invokes back.
//!
//! Every frame the provider sends is decoded and applied to a mirror, as the
//! helper does, so each test reads what a consumer would hold.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, Affine, CustomAction,
    Invalid, Node, NodeId, Rect, Role, TextPosition, TextSelection, Toggled, TreeId, TreeInfo,
    TreeUpdate, Uuid,
};
use pap_accesskit::{Carry, Delivery, Provider, ROLES, Transport, UpdateError, role};
use pap_schema::{Body, Frame, MAX_PART_BYTES, decode_frame, pb};
use pap_tree::{Mirror, NodeValue, RectI, RelationKind, States, outline_line};

const ROOT: NodeId = NodeId(0);

// ---- a consumer -------------------------------------------------------------

#[derive(Clone, Default)]
struct Wire {
    sent: Rc<RefCell<Vec<Vec<u8>>>>,
    lose: Rc<Cell<bool>>,
}

impl Transport for Wire {
    fn send(&mut self, frame: Vec<u8>, _: Carry) -> Delivery {
        if self.lose.get() {
            return Delivery::Lost;
        }
        self.sent.borrow_mut().push(frame);
        Delivery::Taken
    }
}

#[derive(Default)]
struct App {
    asked: Vec<ActionRequest>,
    first: Option<TreeUpdate>,
}

impl ActionHandler for App {
    fn do_action(&mut self, request: ActionRequest) {
        self.asked.push(request);
    }
}

impl ActivationHandler for App {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.first.take()
    }
}

/// A provider with someone reading it.
struct Rig {
    p: Provider<Wire>,
    wire: Wire,
    mirror: Mirror,
    app: App,
    /// Every byte that ever left.
    all: Vec<u8>,
}

impl Rig {
    fn new(first: TreeUpdate) -> Rig {
        let wire = Wire::default();
        let mut r = Rig {
            p: Provider::new(wire.clone()),
            wire,
            mirror: Mirror::new(),
            app: App {
                first: Some(first),
                ..App::default()
            },
            all: Vec::new(),
        };
        r.p.activate(&mut r.app).unwrap();
        r.read();
        r
    }

    /// What was sent since the last read, applied to the mirror.
    fn read(&mut self) -> Vec<Frame> {
        let sent = std::mem::take(&mut *self.wire.sent.borrow_mut());
        sent.iter()
            .map(|bytes| {
                self.all.extend_from_slice(bytes);
                let f = decode_frame(bytes, MAX_PART_BYTES).unwrap();
                self.mirror.apply(&f).unwrap();
                f
            })
            .collect()
    }

    fn update(&mut self, u: TreeUpdate) -> Vec<Frame> {
        self.p.update_if_active(|| u).unwrap();
        self.read()
    }

    /// The one diff an update becomes.
    fn diff(&mut self, u: TreeUpdate) -> pb::Diff {
        match self.update(u).as_slice() {
            [
                Frame {
                    body: Body::Diff(d),
                    ..
                },
            ] => d.clone(),
            other => panic!("not one diff: {other:?}"),
        }
    }

    fn named(&self, name: &str) -> &pap_tree::Node {
        self.mirror
            .iter()
            .find(|n| n.name == name)
            .unwrap_or_else(|| panic!("no {name:?}"))
    }

    fn has(&self, name: &str) -> bool {
        self.mirror.iter().any(|n| n.name == name)
    }

    /// Its answer, not waiting for the app's next update.
    fn invoke(&mut self, inv: pb::Invoke) -> pb::InvokeResult {
        self.p.invoke(&inv, NOW, &mut self.app);
        self.p.poll(u64::MAX);
        match self.read().as_slice() {
            [
                Frame {
                    body: Body::InvokeResult(r),
                    ..
                },
            ] => r.clone(),
            other => panic!("not one result: {other:?}"),
        }
    }

    fn leaked(&self, secret: &str) -> bool {
        self.all
            .windows(secret.len())
            .any(|w| w == secret.as_bytes())
    }
}

const NOW: u64 = 1_000_000;

fn ask(request_id: u64, node: u64, action: u32) -> pb::Invoke {
    pb::Invoke {
        request_id,
        node: Some(node),
        action,
        deadline_unix_ms: NOW + 2_000,
        ..pb::Invoke::default()
    }
}

fn with_value(mut inv: pb::Invoke, v: pb::param_value::Value) -> pb::Invoke {
    inv.params.push(pb::ParamValue {
        name: "value".into(),
        value: Some(v),
    });
    inv
}

fn text(s: &str) -> pb::param_value::Value {
    pb::param_value::Value::Text(s.into())
}

fn status(r: &pb::InvokeResult) -> pb::InvokeStatus {
    pb::InvokeStatus::try_from(r.status).unwrap()
}

// ---- trees ------------------------------------------------------------------

fn parent(role: Role, children: &[u64]) -> Node {
    let mut n = Node::new(role);
    n.set_children(children.iter().map(|&c| NodeId(c)).collect::<Vec<_>>());
    n
}

fn labelled(role: Role, label: &str) -> Node {
    let mut n = Node::new(role);
    n.set_label(label);
    n
}

fn button(label: &str) -> Node {
    let mut n = labelled(Role::Button, label);
    n.add_action(Action::Click);
    n.add_action(Action::Focus);
    n
}

fn label(s: &str) -> Node {
    let mut n = Node::new(Role::Label);
    n.set_value(s);
    n
}

fn full(nodes: Vec<(u64, Node)>) -> TreeUpdate {
    TreeUpdate {
        tree: Some(TreeInfo::new(ROOT)),
        ..part(nodes, 0)
    }
}

fn part(nodes: Vec<(u64, Node)>, focus: u64) -> TreeUpdate {
    TreeUpdate {
        nodes: nodes.into_iter().map(|(i, n)| (NodeId(i), n)).collect(),
        tree: None,
        tree_id: TreeId::ROOT,
        focus: NodeId(focus),
    }
}

/// A window with Save (1) and Close (2).
fn two_buttons() -> TreeUpdate {
    full(vec![
        (0, parent(Role::Window, &[1, 2])),
        (1, button("Save")),
        (2, button("Close")),
    ])
}

// ---- the brief's tests ------------------------------------------------------

#[test]
fn whole_node_resend_becomes_field_diff() {
    let mut r = Rig::new(two_buttons());
    let save = r.named("Save").id;
    let mut off = button("Save");
    off.set_disabled();
    let d = r.diff(part(
        vec![
            (0, parent(Role::Window, &[1, 2])),
            (1, off),
            (2, button("Close")),
        ],
        0,
    ));
    assert_eq!(
        d,
        pb::Diff {
            upserts: vec![pb::Node {
                id: save,
                states: Some(0),
                ..pb::Node::default()
            }],
            ..pb::Diff::default()
        }
    );
    // The same nodes again change nothing, so nothing is sent.
    let mut off = button("Save");
    off.set_disabled();
    assert!(r.update(part(vec![(1, off)], 0)).is_empty());
}

#[test]
fn every_accesskit_role_maps() {
    // By name, both ways: no AccessKit role is missing or wrong, and no PAP
    // role of AccessKit's range is never sent.
    let sent: BTreeSet<String> = ROLES
        .iter()
        .map(|&r| {
            let name = format!("{r:?}");
            let proto: String = name
                .chars()
                .flat_map(|c| {
                    let gap = c.is_ascii_uppercase().then_some('_');
                    gap.into_iter().chain([c.to_ascii_uppercase()])
                })
                .collect();
            assert_eq!(role(r).as_str_name(), format!("ROLE{proto}"));
            name
        })
        .collect();
    assert_eq!(sent.len(), ROLES.len());
    let pap = (0..1000)
        .filter(|&n| pap_tree::Role::try_from(n).is_ok())
        .count();
    assert_eq!(ROLES.len(), pap);
}

#[test]
fn click_invoke_becomes_click_request() {
    let mut r = Rig::new(two_buttons());
    let save = r.named("Save").id;
    let got = r.invoke(ask(7, save, 1));
    assert_eq!((got.request_id, status(&got)), (7, pb::InvokeStatus::Done));
    assert_eq!(
        r.app.asked,
        [ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: NodeId(1),
            data: None,
        }]
    );
}

#[test]
fn a_press_is_answered_with_the_frame_that_shows_it() {
    let mut r = Rig::new(two_buttons());
    let save = r.named("Save").id;
    r.p.invoke(&ask(1, save, 1), NOW, &mut r.app);
    assert_eq!(r.app.asked.len(), 1);
    // AccessKit's app does what it was asked in its own time, and says so
    // with its next update.
    assert!(
        r.read().is_empty(),
        "answered before the app showed what the press did"
    );
    let frames = r.update(part(vec![(1, button("Saved"))], 0));
    let shows = frames
        .iter()
        .find(|f| matches!(f.body, Body::Diff(_)))
        .expect("a diff")
        .header
        .seq;
    let got = frames
        .iter()
        .find_map(|f| match &f.body {
            Body::InvokeResult(r) => Some(r.clone()),
            _ => None,
        })
        .expect("the answer");
    assert_eq!(status(&got), pb::InvokeStatus::Done);
    assert_eq!(got.result_seq, shows);
    assert!(r.has("Saved"));
}

#[test]
fn focus_is_sent_every_update_but_diffed() {
    let mut r = Rig::new(two_buttons());
    assert_eq!(r.mirror.focus(), None, "focus on the root is no focus");
    let (save, close) = (r.named("Save").id, r.named("Close").id);

    let d = r.diff(part(vec![], 1));
    assert_eq!(d.focus, Some(save));
    assert_eq!(d.upserts.len(), 1, "its focused bit");
    assert!(r.named("Save").states.contains(States::FOCUSED));

    // AccessKit says the focus with every update: the same again is nothing.
    assert!(r.update(part(vec![], 1)).is_empty());
    let d = r.diff(part(vec![(2, labelled(Role::Button, "Shut"))], 1));
    assert_eq!(d.focus, None);

    assert_eq!(r.diff(part(vec![], 2)).focus, Some(close));
    assert_eq!(r.diff(part(vec![], 0)).focus, Some(0));
    assert_eq!(r.mirror.focus(), None);
}

// ---- secure nodes -----------------------------------------------------------

#[test]
fn a_password_never_leaves() {
    let password = |v: &str| {
        let mut n = parent(Role::PasswordInput, &[4]);
        n.set_label("Password");
        n.set_value(v);
        n.add_action(Action::Focus);
        n.add_action(Action::SetValue);
        n
    };
    let run = |v: &str| {
        let mut n = Node::new(Role::TextRun);
        n.set_value(v);
        n.set_character_lengths(vec![1; v.len()]);
        n
    };
    // A node that takes its name and description from inside the field.
    let mut nosy = Node::new(Role::Button);
    nosy.set_labelled_by(vec![NodeId(4), NodeId(3)]);
    nosy.set_described_by(vec![NodeId(4)]);
    // And a pressable parent, whose name comes from what is in it.
    let mut form = parent(Role::Form, &[3]);
    form.add_action(Action::Click);

    let mut r = Rig::new(full(vec![
        (0, parent(Role::Document, &[2, 5])),
        (2, form),
        (3, password("hunter2")),
        (4, run("hunter2")),
        (5, nosy),
    ]));
    let n = r.named("Password").clone();
    assert!(n.is_secure() && n.states.contains(States::SECURE));
    assert_eq!((&n.value, &n.text, n.children.len()), (&None, &None, 0));
    assert!(!n.actions.contains(&3), "set_value is not offered");
    let set = with_value(ask(1, n.id, 3), text("x"));
    assert_eq!(status(&r.invoke(set)), pb::InvokeStatus::Refused);

    // Typing more changes nothing a reader sees, and sends nothing.
    let typed = part(vec![(3, password("hunter2345")), (4, run("hunter2345"))], 3);
    r.update(typed);
    let typed = part(vec![(3, password("swordfish")), (4, run("swordfish"))], 3);
    assert!(r.update(typed).is_empty());

    // "Show password" turns it into a plain field: still a secret, and still
    // one when someone else starts to read.
    let shown = || {
        let mut n = parent(Role::TextInput, &[4]);
        n.set_label("Password");
        n.set_value("swordfish");
        n
    };
    r.update(part(vec![(3, shown())], 3));
    assert!(r.named("Password").is_secure());
    r.app.first = Some(full(vec![
        (0, parent(Role::Document, &[3])),
        (3, shown()),
        (4, run("swordfish")),
    ]));
    r.p.deactivate();
    r.p.activate(&mut r.app).unwrap();
    r.read();
    assert!(r.named("Password").is_secure());

    for secret in ["hunter2", "swordfish"] {
        assert!(!r.leaked(secret));
    }
    assert!(r.leaked("Password"), "the search does find what was sent");
}

#[test]
fn a_field_that_becomes_a_password_loses_its_value() {
    let field = |role| {
        let mut n = labelled(role, "Code");
        n.set_value("1234");
        n
    };
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1])),
        (1, field(Role::TextInput)),
    ]));
    assert_eq!(r.named("Code").value_text(), Some("1234"));
    let d = r.diff(part(vec![(1, field(Role::PasswordInput))], 0));
    assert_eq!(d.upserts[0].value, Some(pb::Value { kind: None }));
    assert_eq!(r.named("Code").value, None);
}

// ---- structure --------------------------------------------------------------

#[test]
fn a_removed_node_takes_its_children_along() {
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1, 2])),
        (1, button("Save")),
        (2, parent(Role::Group, &[3])),
        (3, button("Inside")),
    ]));
    let inside = r.named("Inside").id;
    let group = r.mirror.root().unwrap().children[1];
    let d = r.diff(part(vec![(0, parent(Role::Window, &[1]))], 0));
    assert_eq!(d.removed, [group], "the top of what went");
    assert_eq!(r.mirror.len(), 2);

    // It can't be pressed any more, and a node that comes back under the
    // same AccessKit id is another node: PAP ids are never used twice.
    let gone = r.invoke(ask(1, inside, 1));
    assert_eq!(status(&gone), pb::InvokeStatus::Refused);
    r.update(part(
        vec![(0, parent(Role::Window, &[1, 3])), (3, button("Inside"))],
        0,
    ));
    assert_ne!(r.named("Inside").id, inside);
    assert!(r.app.asked.is_empty());
}

#[test]
fn focus_moves_to_a_node_added_in_the_same_update() {
    let mut r = Rig::new(two_buttons());
    let d = r.diff(part(
        vec![(0, parent(Role::Window, &[1, 2, 3])), (3, button("New"))],
        3,
    ));
    let new = r.named("New");
    assert_eq!(d.focus, Some(new.id));
    assert_eq!(r.mirror.focus(), Some(new.id));
    assert!(new.states.contains(States::FOCUSED));
}

#[test]
fn a_new_root_is_a_new_snapshot() {
    let mut r = Rig::new(two_buttons());
    let save = r.named("Save").id;
    let mut u = part(
        vec![(9, parent(Role::Dialog, &[1, 8])), (8, button("Cancel"))],
        9,
    );
    u.tree = Some(TreeInfo::new(NodeId(9)));
    let frames = r.update(u);
    assert!(matches!(&frames[..], [f] if matches!(f.body, Body::Snapshot(_))));
    assert_eq!(r.mirror.root().unwrap().role, pap_tree::Role::Dialog);
    assert_eq!(r.mirror.len(), 3);
    assert_eq!(r.named("Save").id, save, "a node that stays keeps its id");
    // Diffs go on from there.
    r.diff(part(vec![(8, button("Back"))], 9));
    assert!(r.has("Back"));
}

#[test]
fn a_bad_update_is_an_error_and_takes_the_tree_away() {
    let other_root = |nodes, root| TreeUpdate {
        tree: Some(TreeInfo::new(NodeId(root))),
        ..part(nodes, root)
    };
    let cases: Vec<(&str, TreeUpdate, UpdateError)> = vec![
        (
            "a child that isn't there",
            part(vec![(0, parent(Role::Window, &[1, 2, 99]))], 0),
            UpdateError::MissingChild(NodeId(99)),
        ),
        (
            "a cycle through the root",
            part(vec![(1, parent(Role::Group, &[0]))], 0),
            UpdateError::ListedTwice(NodeId(0)),
        ),
        (
            "a cycle below it",
            part(
                vec![
                    (1, parent(Role::Group, &[3])),
                    (3, parent(Role::Group, &[1])),
                ],
                0,
            ),
            UpdateError::ListedTwice(NodeId(1)),
        ),
        (
            "a cycle on its own",
            part(
                vec![
                    (3, parent(Role::Group, &[4])),
                    (4, parent(Role::Group, &[3])),
                ],
                0,
            ),
            UpdateError::Unattached(NodeId(3)),
        ),
        (
            "its own child",
            part(vec![(1, parent(Role::Group, &[1]))], 0),
            UpdateError::ListedTwice(NodeId(1)),
        ),
        (
            "two parents",
            part(vec![(1, parent(Role::Group, &[2]))], 0),
            UpdateError::ListedTwice(NodeId(2)),
        ),
        (
            "focus nowhere",
            part(vec![], 99),
            UpdateError::MissingFocus(NodeId(99)),
        ),
        (
            "a root nowhere",
            other_root(vec![], 99),
            UpdateError::MissingRoot(NodeId(99)),
        ),
    ];
    for (what, bad, want) in cases {
        let mut r = Rig::new(two_buttons());
        let save = r.named("Save").id;
        assert_eq!(r.p.update_if_active(|| bad), Err(want), "{what}");
        r.read();
        // Nothing of a tree that no longer follows the app may be pressed.
        assert_eq!(r.mirror.len(), 1, "{what}");
        assert!(r.mirror.root().unwrap().actions.is_empty(), "{what}");
        assert_eq!(
            status(&r.invoke(ask(1, save, 1))),
            pb::InvokeStatus::Refused
        );
        assert!(r.app.asked.is_empty(), "{what}");
        // A part can't mend it; a whole tree does, under new ids.
        assert_eq!(
            r.p.update_if_active(|| part(vec![(1, button("Save"))], 0)),
            Err(UpdateError::NoTree),
            "{what}"
        );
        r.update(two_buttons());
        assert!(r.named("Save").id > save, "{what}");
    }
}

#[test]
fn a_tree_over_the_readers_limit_is_an_error() {
    let mut r = Rig::new(two_buttons());
    // Under groups: one list that long would be cut to fit a frame.
    let groups: Vec<u64> = (1..=101).map(|g| g * 1_000).collect();
    let mut nodes = vec![(0, parent(Role::Window, &groups))];
    for g in groups {
        let cells: Vec<u64> = (g + 1..g + 1_000).collect();
        nodes.push((g, parent(Role::Row, &cells)));
        nodes.extend(cells.iter().map(|&i| (i, Node::new(Role::Cell))));
    }
    let got = r.p.update_if_active(|| part(nodes, 0));
    assert!(matches!(got, Err(UpdateError::TooBig(_))), "{got:?}");
    r.read();
    assert_eq!(r.mirror.len(), 1);
    r.update(two_buttons());
    assert!(r.has("Save"));
}

#[test]
fn a_subtree_of_another_tree_is_refused_and_this_one_stays() {
    let mut r = Rig::new(two_buttons());
    let mut u = part(vec![(1, button("Other"))], 1);
    u.tree_id = TreeId(Uuid::from_u128(5));
    assert_eq!(r.p.update_if_active(|| u), Err(UpdateError::OtherTree));
    assert!(r.read().is_empty());
    assert!(r.has("Save"));
}

#[test]
fn a_deep_tree_neither_recurses_nor_repeats() {
    let deep = 50_000;
    let mut nodes: Vec<(u64, Node)> = (0..deep)
        .map(|i| (i, parent(Role::GenericContainer, &[i + 1])))
        .collect();
    nodes.push((deep, button("Deep")));
    let r = Rig::new(full(nodes));
    assert_eq!(r.mirror.len() as u64, deep + 1);
    assert!(r.has("Deep"));
}

// ---- what a node says -------------------------------------------------------

#[test]
fn states_values_and_relations_map() {
    let mut check = labelled(Role::CheckBox, "Wrap");
    check.set_toggled(Toggled::True);
    check.set_author_id("wrap");
    check.set_required();
    let mut half = labelled(Role::CheckBox, "Half");
    half.set_toggled(Toggled::Mixed);
    let mut item = labelled(Role::TreeItem, "Folder");
    item.set_selected(true);
    item.set_expanded(true);
    item.set_busy();
    let mut slider = labelled(Role::Slider, "Volume");
    slider.set_numeric_value(0.5);
    slider.set_value("50 percent");
    let mut email = Node::new(Role::EmailInput);
    email.set_labelled_by(vec![NodeId(6)]);
    email.set_error_message(NodeId(7));
    email.set_invalid(Invalid::True);
    email.set_value("a@");
    email.set_description("Where the answer goes");
    let mut list = parent(Role::ListBox, &[]);
    list.set_label("Songs");
    list.set_size_of_set(5_000);
    let mut odd = Node::new(Role::Unknown);
    odd.set_role_description("sparkline");

    let r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1, 2, 3, 4, 5, 6, 7, 8, 9])),
        (1, check),
        (2, half),
        (3, item),
        (4, slider),
        (5, email),
        (6, label("Email")),
        (7, label("Not an address")),
        (8, list),
        (9, odd),
    ]));
    let wrap = r.named("Wrap");
    assert_eq!(wrap.key.as_deref(), Some("wrap"));
    assert_eq!(
        wrap.states,
        States::ENABLED | States::CHECKED | States::REQUIRED
    );
    assert_eq!(r.named("Half").states, States::ENABLED);
    assert_eq!(
        r.named("Folder").states,
        States::ENABLED | States::SELECTED | States::EXPANDED | States::BUSY
    );
    assert_eq!(r.named("Volume").value, Some(NodeValue::Number(0.5)));
    let email = r
        .mirror
        .iter()
        .find(|n| n.role == pap_tree::Role::EmailInput)
        .unwrap();
    assert_eq!(email.name, "Email");
    assert_eq!(email.description, "Where the answer goes");
    assert_eq!(email.value_text(), Some("a@"));
    assert!(email.states.contains(States::INVALID));
    let kinds: Vec<_> = email.relations.iter().map(|x| x.kind).collect();
    assert_eq!(
        kinds,
        [RelationKind::LabelledBy, RelationKind::ErrorMessage]
    );
    assert_eq!(email.relations[1].targets, [r.named("Not an address").id]);
    assert_eq!(r.named("Songs").row_count, Some(5_000));
    let odd = r.mirror.iter().last().unwrap();
    assert_eq!(odd.role_raw.as_deref(), Some("sparkline"));
}

#[test]
fn bounds_are_surface_points_and_clipped_nodes_are_offscreen() {
    let rect = |x0, y0, x1, y1| Rect { x0, y0, x1, y1 };
    let mut root = parent(Role::Window, &[1]);
    root.set_bounds(rect(0.0, 0.0, 800.0, 600.0));
    let mut list = parent(Role::ScrollView, &[2, 3]);
    list.set_bounds(rect(0.0, 0.0, 200.0, 100.0));
    list.set_transform(Affine::translate((20.0, 40.0)));
    list.set_clips_children();
    let mut near = button("Near");
    near.set_bounds(rect(10.0, 10.0, 110.0, 30.0));
    let mut far = button("Far");
    far.set_bounds(rect(10.0, 300.0, 110.0, 320.0));
    let mut r = Rig::new(full(vec![(0, root), (1, list), (2, near), (3, far)]));
    let at = |x, y, w, h| Some(RectI { x, y, w, h });
    assert_eq!(r.named("Near").bounds, at(30, 50, 100, 20));
    assert!(!r.named("Near").states.contains(States::OFFSCREEN));
    assert!(r.named("Far").states.contains(States::OFFSCREEN));

    // AccessKit counts in the screen's own pixels, a surface in points.
    r.p.set_scale(2.0).unwrap();
    r.read();
    assert_eq!(r.named("Near").bounds, at(15, 25, 50, 10));
}

#[test]
fn hidden_nodes_are_not_sent_and_disabled_covers_what_is_inside() {
    let mut hidden = parent(Role::Group, &[2]);
    hidden.set_hidden();
    let mut off = parent(Role::Group, &[4]);
    off.set_disabled();
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1, 3])),
        (1, hidden),
        (2, button("Unseen")),
        (3, off),
        (4, button("Off")),
    ]));
    assert!(!r.has("Unseen"));
    let off = r.named("Off").clone();
    assert!(!off.states.contains(States::ENABLED));
    assert_eq!(
        status(&r.invoke(ask(1, off.id, 1))),
        pb::InvokeStatus::Refused
    );
    assert!(r.app.asked.is_empty());
}

#[test]
fn a_pressable_node_is_named_by_the_words_on_it() {
    // Plutos judges a press by the node's name: the words must be there,
    // wherever the toolkit put them.
    let mut plain = parent(Role::Button, &[2]);
    plain.add_action(Action::Click);
    let mut card = parent(Role::GenericContainer, &[4, 6]);
    card.add_action(Action::Click);
    let mut icon = Node::new(Role::Button);
    icon.add_action(Action::Click);
    icon.set_tooltip("Delete");
    let mut run = Node::new(Role::TextRun);
    run.set_value("everything");
    let r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1, 3, 7])),
        (1, plain),
        (2, label("Send")),
        (3, card),
        (4, parent(Role::Paragraph, &[5])),
        (5, run),
        (6, button("Pay")),
        (7, icon),
    ]));
    let risk = |role| {
        let n = r
            .mirror
            .iter()
            .find(|n| n.role == role && n.actions.contains(&1))
            .unwrap();
        (n.name.clone(), pap_tree::plutos_risk("press", "", &n.name))
    };
    assert_eq!(
        risk(pap_tree::Role::Button),
        ("Send".into(), pap_tree::Risk::Send)
    );
    assert_eq!(
        risk(pap_tree::Role::GenericContainer).0,
        "everything",
        "a button inside speaks for itself"
    );
    assert!(r.has("Delete"), "a tooltip, when there is nothing else");
    // No risk is ever declared, so none can be too low.
    assert!(r.mirror.actions().is_empty());
}

// ---- text -------------------------------------------------------------------

/// A field whose text is in two runs, as a toolkit's editor gives it.
fn editor(lines: [&[&str]; 2], caret: (u64, usize), anchor: (u64, usize)) -> Vec<(u64, Node)> {
    let pos = |(node, character_index)| TextPosition {
        node: NodeId(node),
        character_index,
    };
    let mut field = parent(Role::MultilineTextInput, &[2, 3]);
    field.set_label("குறிப்பு");
    field.set_text_selection(TextSelection {
        anchor: pos(anchor),
        focus: pos(caret),
    });
    let run = |chars: &[&str]| {
        let mut n = Node::new(Role::TextRun);
        n.set_value(chars.concat());
        n.set_character_lengths(chars.iter().map(|c| c.len() as u8).collect::<Vec<_>>());
        n
    };
    vec![(1, field), (2, run(lines[0])), (3, run(lines[1]))]
}

#[test]
fn emoji_and_tamil_text_keep_their_letters_and_caret() {
    // "தமிழ்" is three letters of five code points, the family one of five.
    let first: &[&str] = &["த", "மி", "ழ்", " ", "👨‍👩‍👧", "\n"];
    let mut nodes = editor([first, &["a", "b"]], (3, 1), (2, 2));
    nodes.push((0, parent(Role::Window, &[1])));
    let mut r = Rig::new(full(nodes));
    let n = r.named("குறிப்பு").clone();
    assert_eq!(n.value_text(), Some("தமிழ் 👨‍👩‍👧\nab"));
    assert!(n.children.is_empty(), "the runs are its text, not nodes");
    let t = n.text.unwrap();
    // Offsets count code points: த மி, then all 12 of line one and one more.
    assert_eq!(t.caret, Some(13));
    assert_eq!((t.selection_start, t.selection_end), (Some(3), Some(13)));

    // Typing sends the edit alone, at a code point.
    let frames = r.update(part(editor([first, &["a", "🙂", "b"]], (3, 2), (3, 2)), 1));
    let Body::TextDelta(d) = &frames[0].body else {
        panic!("{frames:?}")
    };
    assert_eq!((d.start, d.delete_len, d.insert.as_str()), (13, 0, "🙂"));
    let n = r.named("குறிப்பு");
    assert_eq!(n.value_text(), Some("தமிழ் 👨‍👩‍👧\na🙂b"));
    let t = n.text.clone().unwrap();
    assert_eq!((t.caret, t.selection_start), (Some(14), None));
}

#[test]
fn an_edit_never_splits_a_letter() {
    // These share their first bytes: 🙂 and 🙃, த and ந.
    let field = |v: &str| {
        let mut n = labelled(Role::TextInput, "Field");
        n.set_value(v);
        n
    };
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1])),
        (1, field("x🙂தy")),
    ]));
    for v in ["x🙃தy", "x🙃நy", "நy", "", "🙂🙂", "🙂🙂🙂", "🙂"] {
        r.update(part(vec![(1, field(v))], 0));
        assert_eq!(r.named("Field").value_text(), Some(v));
    }
}

#[test]
fn a_bad_caret_is_left_out() {
    for caret in [(3, 99), (2, 7), (1, 0), (0, 0)] {
        let mut nodes = editor([&["a", "b"], &["c"]], caret, (2, 0));
        nodes.push((0, parent(Role::Window, &[1])));
        // A run whose letters don't add up to its text.
        if caret == (2, 7) {
            nodes[1].1.set_character_lengths(vec![200; 9]);
        }
        let r = Rig::new(full(nodes));
        let n = r.named("குறிப்பு");
        assert_eq!((n.value_text(), &n.text), (Some("abc"), &None));
    }
}

#[test]
fn a_long_essay_goes_in_parts_and_then_by_the_letter() {
    let essay = "நீண்ட கட்டுரை. ".repeat(10_000);
    let doc = |v: &str| {
        let mut n = labelled(Role::MultilineTextInput, "Essay");
        n.set_value(v);
        n
    };
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1])),
        (1, doc(&essay)),
    ]));
    assert_eq!(r.named("Essay").value_text(), Some(essay.as_str()));
    r.all.clear();
    let more = format!("{essay}!");
    r.update(part(vec![(1, doc(&more))], 0));
    assert_eq!(r.named("Essay").value_text(), Some(more.as_str()));
    assert!(r.all.len() < 100, "{} bytes for one letter", r.all.len());
    // A paste too big for a frame.
    let twice = format!("{essay}{more}");
    r.update(part(vec![(1, doc(&twice))], 0));
    assert_eq!(r.named("Essay").value_text(), Some(twice.as_str()));
}

#[test]
fn a_name_too_long_for_the_wire_is_sent_once() {
    let long = "நீளம் ".repeat(2_000);
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1])),
        (1, label(&long)),
    ]));
    // The name is cut where every string is; the whole text is the value.
    let n = r.mirror.iter().last().unwrap();
    assert!(n.name.len() <= pap_schema::MAX_STRING_BYTES && long.starts_with(&n.name));
    assert_eq!(n.value_text(), Some(long.as_str()));
    assert!(r.update(part(vec![(1, label(&long))], 0)).is_empty());
}

// ---- invokes ----------------------------------------------------------------

#[test]
fn every_verb_becomes_its_action() {
    let mut n = button("All");
    for a in [
        Action::SetValue,
        Action::Expand,
        Action::Collapse,
        Action::ScrollIntoView,
        Action::ShowContextMenu,
    ] {
        n.add_action(a);
    }
    let mut r = Rig::new(full(vec![(0, parent(Role::Window, &[1])), (1, n)]));
    let all = r.named("All").clone();
    assert_eq!(all.actions, [1, 2, 3, 5, 6, 7, 9]);
    for (i, &verb) in all.actions.iter().enumerate() {
        let mut inv = ask(i as u64 + 1, all.id, verb);
        if verb == 3 {
            inv = with_value(inv, text("வணக்கம் 👋"));
        }
        assert_eq!(status(&r.invoke(inv)), pb::InvokeStatus::Done);
    }
    let asked: Vec<_> = r.app.asked.iter().map(|a| a.action).collect();
    assert_eq!(
        asked,
        [
            Action::Click,
            Action::Focus,
            Action::SetValue,
            Action::Expand,
            Action::Collapse,
            Action::ScrollIntoView,
            Action::ShowContextMenu,
        ]
    );
    assert_eq!(
        r.app.asked[2].data,
        Some(ActionData::Value("வணக்கம் 👋".into()))
    );
}

#[test]
fn a_number_field_gets_a_number() {
    let mut slider = labelled(Role::Slider, "Volume");
    slider.set_numeric_value(1.0);
    slider.add_action(Action::SetValue);
    let mut r = Rig::new(full(vec![(0, parent(Role::Window, &[1])), (1, slider)]));
    let id = r.named("Volume").id;
    // The helper sends a number as text.
    r.invoke(with_value(ask(1, id, 3), text("2.5")));
    r.invoke(with_value(
        ask(2, id, 3),
        pb::param_value::Value::Number(3.0),
    ));
    let data: Vec<_> = r.app.asked.drain(..).map(|a| a.data).collect();
    assert_eq!(
        data,
        [
            Some(ActionData::NumericValue(2.5)),
            Some(ActionData::NumericValue(3.0))
        ]
    );
    for (i, bad) in ["loud", "NaN", "inf", ""].into_iter().enumerate() {
        let got = r.invoke(with_value(ask(10 + i as u64, id, 3), text(bad)));
        assert_eq!(status(&got), pb::InvokeStatus::Refused, "{bad}");
    }
    assert!(r.app.asked.is_empty());
}

#[test]
fn unknown_and_custom_actions_are_refused() {
    let mut n = button("Row");
    n.add_action(Action::CustomAction);
    n.add_action(Action::SetTextSelection);
    n.set_custom_actions(vec![CustomAction {
        id: 1,
        description: "Archive".into(),
    }]);
    let mut r = Rig::new(full(vec![(0, parent(Role::Window, &[1])), (1, n)]));
    let row = r.named("Row").clone();
    assert_eq!(row.actions, [1, 2], "a custom action is not offered");
    let save = row.id;
    let mut id = 0;
    let mut refused = |mut inv: pb::Invoke, why: &str| {
        id += 1;
        inv.request_id = id;
        let got = r.invoke(inv);
        assert_eq!(status(&got), pb::InvokeStatus::Refused, "{why}");
        assert!(got.message.is_some_and(|m| !m.is_empty()), "{why}");
        assert_eq!((got.request_id, got.result_seq), (id, 0));
    };
    for verb in [0, 4, 8, 10, 99, 100, 101, u32::MAX] {
        refused(ask(0, save, verb), "an action it doesn't offer");
    }
    refused(ask(0, 12_345, 1), "a node that isn't there");
    refused(ask(0, 0, 1), "no node");
    refused(
        pb::Invoke {
            node: None,
            ..ask(0, save, 1)
        },
        "a press on nothing",
    );
    refused(
        with_value(ask(0, save, 1), text("x")),
        "a param it doesn't take",
    );
    refused(
        pb::Invoke {
            deadline_unix_ms: NOW - 1,
            ..ask(0, save, 1)
        },
        "late",
    );
    assert!(r.app.asked.is_empty(), "nothing reached the app");
}

#[test]
fn a_late_invoke_says_late_and_a_repeated_one_runs_once() {
    let mut r = Rig::new(two_buttons());
    let save = r.named("Save").id;
    let late = pb::Invoke {
        deadline_unix_ms: NOW - 1,
        ..ask(1, save, 1)
    };
    assert_eq!(r.invoke(late).message.as_deref(), Some("late"));
    let first = r.invoke(ask(2, save, 1));
    assert_eq!(r.invoke(ask(2, save, 1)), first);
    assert_eq!(r.app.asked.len(), 1);
}

// ---- the stream -------------------------------------------------------------

#[test]
fn nothing_is_sent_until_someone_reads_but_the_tree_is_kept() {
    let wire = Wire::default();
    let mut p = Provider::new(wire.clone());
    // The app is asked while nobody reads (see
    // a_password_shown_while_nobody_reads_stays_secret), and what it says is
    // only kept.
    let asked = Cell::new(0);
    p.update_if_active(|| {
        asked.set(asked.get() + 1);
        two_buttons()
    })
    .unwrap();
    assert_eq!(asked.get(), 1, "the app was not asked");
    assert!(wire.sent.borrow().is_empty());
    // A reader gets the tree kept when the app has none to give.
    let mut app = App::default();
    p.activate(&mut app).unwrap();
    assert_eq!(wire.sent.borrow().len(), 1);
    p.deactivate();
    p.update_if_active(|| part(vec![(1, button("Save as"))], 0))
        .unwrap();
    assert_eq!(wire.sent.borrow().len(), 1, "nobody reads any more");
}

#[test]
fn a_lost_frame_brings_the_whole_tree() {
    let mut r = Rig::new(two_buttons());
    r.wire.lose.set(true);
    r.update(part(vec![(1, button("Save as"))], 0));
    assert!(r.has("Save"), "it never came");
    r.wire.lose.set(false);
    let frames = r.update(part(vec![], 0));
    assert!(matches!(&frames[..], [f] if matches!(f.body, Body::Snapshot(_))));
    assert!(r.has("Save as") && !r.has("Save"));
    // And when the reader asks for one.
    r.p.resync().unwrap();
    let frames = r.read();
    assert!(matches!(&frames[..], [f] if matches!(f.body, Body::Snapshot(_))));
    assert_eq!(r.p.seq(), r.mirror.seq());
}

#[test]
fn a_broken_tree_goes_even_when_the_frame_that_says_so_is_lost() {
    let mut r = Rig::new(two_buttons());
    r.wire.lose.set(true);
    let bad = part(vec![(0, parent(Role::Window, &[99]))], 0);
    assert!(r.p.update_if_active(|| bad).is_err());
    r.wire.lose.set(false);
    r.read();
    assert!(r.has("Save"), "the reader still has the old tree");
    // The next thing the app does, good or not, takes it away.
    let partial = part(vec![(1, button("Save"))], 0);
    assert!(r.p.update_if_active(|| partial).is_err());
    r.read();
    assert_eq!(r.mirror.len(), 1);
    // And so does the reader asking.
    r.p.resync().unwrap();
    assert_eq!(r.read().len(), 1);
    assert_eq!(r.mirror.len(), 1);
}

#[test]
fn a_big_change_is_a_snapshot_in_parts() {
    let many = 5_000;
    let mut r = Rig::new(two_buttons());
    let kids: Vec<u64> = (1..=many).collect();
    let mut nodes = vec![(0, parent(Role::Window, &kids))];
    nodes.extend((1..=many).map(|i| (i, button(&format!("Item {i}")))));
    let frames = r.update(part(nodes, 0));
    assert!(frames.len() > 1);
    assert_eq!(r.mirror.len() as u64, many + 1);
    assert!(r.has("Item 5000"));
}

#[test]
fn the_model_reads_the_spec_line() {
    let save = |off: bool| {
        let mut n = button("Save");
        n.set_author_id("save");
        if off {
            n.set_disabled();
        }
        n
    };
    let mut r = Rig::new(full(vec![(0, parent(Role::Window, &[1])), (1, save(true))]));
    r.update(part(vec![(1, save(false))], 0));
    assert_eq!(
        outline_line(pap_tree::Change::Changed, r.named("Save"), "[save]"),
        r#"~ [save] button "Save" enabled"#
    );
}

// ---- a secret stays one -----------------------------------------------------

const SECRET: &str = "hunter2";

fn run(words: &str) -> Node {
    let mut n = Node::new(Role::TextRun);
    n.set_value(words);
    n.set_character_lengths(vec![1; words.len()]);
    n
}

/// A node that says the secret in every way AccessKit has but its label and
/// its author id. A node that was a password field keeps its author id as
/// its key (a_password_field_keeps_its_key_and_nothing_else_of_a_secret_does),
/// so here the run inside the field says it there.
fn telling(role: Role, children: &[u64]) -> Node {
    let mut n = parent(role, children);
    n.set_value(SECRET);
    n.set_description(SECRET);
    n.set_placeholder(SECRET);
    n.set_tooltip(SECRET);
    n.set_role_description(SECRET);
    n.set_class_name(SECRET);
    n
}

/// The text run inside a field, saying the secret as its value and its
/// author id.
fn secret_run() -> Node {
    let mut n = run(SECRET);
    n.set_author_id(SECRET);
    n
}

/// A window with a form (1) around a password (2) whose text is a run (3),
/// a button (4) that takes its words from both, and a place (5) for more.
fn login(field: Node, more: &[u64]) -> Vec<(u64, Node)> {
    let mut form = parent(Role::Form, &[2]);
    form.add_action(Action::Click);
    let mut nosy = Node::new(Role::Button);
    nosy.set_labelled_by(vec![NodeId(2), NodeId(3)]);
    nosy.set_described_by(vec![NodeId(3), NodeId(2)]);
    vec![
        (0, parent(Role::Window, &[1, 4, 5])),
        (1, form),
        (2, field),
        (3, secret_run()),
        (4, nosy),
        (5, parent(Role::Group, more)),
    ]
}

impl Rig {
    fn keeps_the_secret(&self, what: &str) {
        assert!(!self.leaked(SECRET), "{what}: in a frame");
        let held = format!("{:?}", self.mirror);
        assert!(!held.contains(SECRET), "{what}: in the mirror: {held}");
    }
}

#[test]
fn a_password_field_keeps_its_key_and_nothing_else_of_a_secret_does() {
    // A key is the app's name for a node (the spec's "stable meaning set by
    // the app"): a password field has one as any field does, and a reader
    // finds it by it. What is typed in it never goes.
    let mut field = parent(Role::PasswordInput, &[3]);
    field.set_label("Password");
    field.set_author_id("login.password");
    field.set_value(SECRET);
    let mut text = run(SECRET);
    text.set_author_id("login.password.text");
    let mut r = Rig::new(full(vec![
        (0, parent(Role::Window, &[2])),
        (2, field),
        (3, text),
    ]));
    let n = r.named("Password").clone();
    assert!(n.is_secure());
    assert_eq!(n.key.as_deref(), Some("login.password"));
    r.keeps_the_secret("a password field with a key");
    assert!(!r.leaked("login.password.text"), "what is inside has none");
    // Shown, it is a secret all the same, with its label and its key: the
    // reader's name for it doesn't change with the show toggle.
    let mut shown = parent(Role::TextInput, &[3]);
    shown.set_label("Password");
    shown.set_author_id("login.password");
    shown.set_value(SECRET);
    r.update(part(vec![(2, shown)], 0));
    let n = r.named("Password");
    assert!(n.is_secure());
    assert_eq!(n.key.as_deref(), Some("login.password"));
    r.keeps_the_secret("shown");
    // A node that was only inside one has none, wherever it goes.
    let mut moved = Node::new(Role::Label);
    moved.set_author_id("login.password.text");
    moved.set_label("Moved");
    r.update(part(
        vec![
            (0, parent(Role::Window, &[2, 3])),
            (2, parent(Role::TextInput, &[])),
            (3, moved),
        ],
        0,
    ));
    assert_eq!(r.named("Moved").key, None);
    assert!(!r.leaked("login.password.text"));
}

#[test]
fn a_password_shown_while_nobody_reads_stays_secret() {
    // AccessKit sends an adapter nobody reads no updates. So a field made a
    // password and then shown before anybody reads would come to the first
    // reader as a plain field, unless the provider follows the app all the
    // time.
    let wire = Wire::default();
    let mut p = Provider::new(wire.clone());
    p.update_if_active(|| full(login(telling(Role::PasswordInput, &[3]), &[])))
        .unwrap();
    p.update_if_active(|| part(vec![(2, telling(Role::TextInput, &[3]))], 0))
        .unwrap();
    assert!(wire.sent.borrow().is_empty(), "nobody reads yet");
    // The reader comes, and the app gives its whole tree as it is now.
    let mut r = Rig {
        p,
        wire,
        mirror: Mirror::new(),
        app: App {
            first: Some(full(login(telling(Role::TextInput, &[3]), &[]))),
            ..App::default()
        },
        all: Vec::new(),
    };
    r.p.activate(&mut r.app).unwrap();
    r.read();
    assert!(r.mirror.len() > 1, "the tree came");
    r.keeps_the_secret("shown before anybody read");
}

#[test]
fn a_long_document_is_counted_by_the_nodes_sent() {
    // 60,000 lines on 60 pages (one list that long would be cut to fit a
    // frame), each line a label with its text run: 120,061 of the app's
    // nodes, but 60,061 for the reader, whose limit is 100,000.
    let (pages, lines) = (60, 1_000);
    let page_ids: Vec<u64> = (1..=pages).map(|p| p * 10_000).collect();
    let mut nodes = vec![(0, parent(Role::Document, &page_ids))];
    for &page in &page_ids {
        let line_ids: Vec<u64> = (1..=lines).map(|l| page + l).collect();
        nodes.push((page, parent(Role::Group, &line_ids)));
        for &line in &line_ids {
            let n = (page / 10_000 - 1) * lines + (line - page);
            nodes.push((line, parent(Role::Label, &[1_000_000 + line])));
            nodes.push((1_000_000 + line, run(&format!("line {n}"))));
        }
    }
    let r = Rig::new(full(nodes));
    assert_eq!(r.mirror.len() as u64, 1 + pages + pages * lines);
    assert!(r.has("line 1") && r.has("line 60000"));
}

#[test]
fn a_password_stays_secret_whatever_role_it_takes() {
    for &role in ROLES {
        let what = format!("{role:?}");
        let mut r = Rig::new(full(login(telling(Role::PasswordInput, &[3]), &[])));
        r.keeps_the_secret(&what);
        r.update(full(login(telling(role, &[3]), &[])));
        r.keeps_the_secret(&what);
        // Its own label names it, and goes no further.
        let mut named = telling(role, &[3]);
        named.set_label("Code");
        r.update(part(vec![(2, named)], 2));
        r.keeps_the_secret(&what);
        assert_eq!(
            r.mirror.iter().filter(|n| n.name == "Code").count(),
            1,
            "{what}"
        );
        let field = r.named("Code");
        assert!(field.is_secure(), "{what}");
        assert_eq!((&field.value, &field.text), (&None, &None), "{what}");
        assert!(field.children.is_empty(), "{what}");
    }
}

#[test]
fn a_secret_is_named_by_a_label_that_is_not_one() {
    let mut field = telling(Role::PasswordInput, &[3]);
    field.set_labelled_by(vec![NodeId(3), NodeId(6)]);
    let mut nodes = login(field.clone(), &[6]);
    nodes.push((6, label("Code")));
    let mut r = Rig::new(full(nodes));
    let secure = |r: &Rig| {
        let n = r.mirror.iter().find(|n| n.is_secure()).unwrap();
        (n.name.clone(), n.description.clone())
    };
    assert_eq!(secure(&r), ("Code".into(), String::new()));
    field.set_role(Role::Label);
    r.update(part(vec![(2, field)], 0));
    assert_eq!(secure(&r), ("Code".into(), String::new()));
    r.keeps_the_secret("labelled by a plain label");
}

#[test]
fn a_password_that_leaves_and_comes_back_is_still_one() {
    for role in [Role::TextInput, Role::Label, Role::TextRun, Role::Button] {
        let what = format!("{role:?}");
        let mut r = Rig::new(full(login(telling(Role::PasswordInput, &[3]), &[])));
        r.update(part(vec![(1, parent(Role::Form, &[]))], 0));
        r.update(full(login(telling(role, &[3]), &[])));
        r.keeps_the_secret(&what);
        // The run alone, too.
        r.update(part(vec![(1, parent(Role::Form, &[]))], 0));
        r.update(part(
            vec![(5, parent(Role::Label, &[3])), (3, run(SECRET))],
            0,
        ));
        r.keeps_the_secret(&what);
    }
}

#[test]
fn what_was_inside_a_password_is_secret_wherever_it_goes() {
    // (the new place, what is in it: the run, or a node around the run)
    let mut pressable = parent(Role::GenericContainer, &[3]);
    pressable.add_action(Action::Click);
    let cases = [
        parent(Role::TextInput, &[3]),
        parent(Role::Label, &[3]),
        parent(Role::Document, &[3]),
        parent(Role::Paragraph, &[3]),
        parent(Role::Button, &[3]),
        pressable,
        // Its own text is the run's again.
        {
            let mut n = parent(Role::TextInput, &[3]);
            n.set_value(SECRET);
            n
        },
        {
            let mut n = parent(Role::Label, &[3]);
            n.set_value(SECRET);
            n
        },
    ];
    for place in cases {
        let what = format!("{place:?}");
        let mut r = Rig::new(full(login(telling(Role::PasswordInput, &[3]), &[])));
        let mut nodes = login(telling(Role::PasswordInput, &[]), &[6]);
        nodes.retain(|(i, _)| *i != 3);
        nodes.push((6, place));
        r.update(part(nodes, 0));
        r.keeps_the_secret(&what);
        // As it was sent again.
        r.update(part(vec![(3, run(SECRET))], 0));
        r.keeps_the_secret(&what);
    }
}

#[test]
fn what_a_shown_password_takes_in_is_secret_too() {
    // The field shows its password in a new run (6), deep inside, and the
    // run then goes elsewhere.
    let mut r = Rig::new(full(login(telling(Role::PasswordInput, &[3]), &[])));
    r.update(part(
        vec![
            (2, telling(Role::TextInput, &[7])),
            (7, parent(Role::GenericContainer, &[8])),
            (8, parent(Role::GenericContainer, &[6])),
            (6, run(SECRET)),
        ],
        0,
    ));
    r.keeps_the_secret("inside");
    r.update(part(
        vec![
            (8, parent(Role::GenericContainer, &[])),
            (5, parent(Role::TextInput, &[6])),
        ],
        0,
    ));
    r.keeps_the_secret("outside");
}

#[test]
fn a_broken_update_still_marks_its_passwords() {
    let mut r = Rig::new(two_buttons());
    let mut bad = full(login(telling(Role::PasswordInput, &[3]), &[]));
    bad.focus = NodeId(99);
    assert_eq!(
        r.p.update_if_active(|| bad),
        Err(UpdateError::MissingFocus(NodeId(99)))
    );
    r.read();
    let mut nodes = login(telling(Role::TextInput, &[]), &[6]);
    nodes.push((6, parent(Role::TextInput, &[3])));
    r.update(full(nodes));
    r.keeps_the_secret("after a broken update");
    // And one that is refused because there is no tree for it.
    let wire = Wire::default();
    r.p = Provider::new(wire.clone());
    r.wire = wire;
    r.p.activate(&mut r.app).unwrap();
    let early = part(login(telling(Role::PasswordInput, &[3]), &[]), 0);
    assert_eq!(r.p.update_if_active(|| early), Err(UpdateError::NoTree));
    r.update(full(login(telling(Role::TextInput, &[3]), &[])));
    r.keeps_the_secret("after a part without a tree");
}

#[test]
fn past_the_marks_limit_every_new_node_is_secret() {
    // The provider remembers 100,000 secret nodes. Two trees of passwords
    // are more.
    let many = 60_000;
    let first = 1_000_000;
    let vault = |from: u64, role| {
        let ids: Vec<u64> = (from..from + many).collect();
        let mut nodes = vec![
            (0, parent(Role::Window, &[1, 2])),
            (1, label("Known")),
            (2, parent(Role::Group, &ids)),
        ];
        nodes.extend(ids.iter().map(|&i| {
            let mut n = Node::new(role);
            n.set_value(SECRET);
            (i, n)
        }));
        nodes
    };
    let mut r = Rig::new(full(vault(first, Role::PasswordInput)));
    r.update(full(vault(first + many, Role::PasswordInput)));
    r.keeps_the_secret("passwords");
    // No mark was dropped, not the first and not the last.
    r.update(full(vault(first, Role::TextInput)));
    r.update(full(vault(first + many, Role::TextInput)));
    r.keeps_the_secret("after the limit");
    // What was there before is still read; what is new is not, because
    // nothing can be remembered about it.
    let mut known = label("Known still");
    known.set_description("Read");
    let mut new = label("New words");
    new.set_label("A label");
    r.update(full(vec![
        (0, parent(Role::Window, &[1, 5])),
        (1, known),
        (5, new),
    ]));
    assert_eq!(r.named("Known still").description, "Read");
    assert!(r.named("A label").is_secure());
    assert!(!r.leaked("New words"));
    // Nor can a known node that becomes a password be forgotten.
    let mut field = label(SECRET);
    field.set_role(Role::PasswordInput);
    r.update(part(vec![(1, field)], 0));
    r.update(part(vec![(1, label(SECRET))], 0));
    r.keeps_the_secret("a known node");
}

/// A small generator (xorshift), so that a failure comes again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % sides
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.roll(n) == 0
    }
}

/// An app that moves, removes, brings back and re-roles its nodes, and puts
/// the secret in every text but the label of each node that is or ever was a
/// password or inside one.
struct Shuffler {
    dice: Dice,
    /// By id: the role and children of the nodes in the tree.
    nodes: BTreeMap<u64, (Role, Vec<u64>)>,
    /// Ids that were ever a password or inside one.
    marked: BTreeSet<u64>,
    /// Ids that were ever a password field themselves: their author id is
    /// their key, which is sent.
    passwords: BTreeSet<u64>,
    last: BTreeMap<u64, Node>,
    words: usize,
}

const SHUFFLED: u64 = 16;

impl Shuffler {
    fn role(&mut self) -> Role {
        // Those that take part in text, more often than the rest.
        const OFTEN: [Role; 9] = [
            Role::PasswordInput,
            Role::TextInput,
            Role::Label,
            Role::TextRun,
            Role::TextRun,
            Role::Button,
            Role::GenericContainer,
            Role::Document,
            Role::Unknown,
        ];
        match self.dice.roll(12) {
            i if i < OFTEN.len() => OFTEN[i],
            _ => ROLES[self.dice.roll(ROLES.len())],
        }
    }

    fn inside(&self, id: u64) -> Vec<u64> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            out.extend(&self.nodes[&out[i]].1);
            i += 1;
        }
        out
    }

    fn unlist(&mut self, id: u64) {
        for (_, children) in self.nodes.values_mut() {
            children.retain(|&c| c != id);
        }
    }

    /// Puts `id` under a node of the tree that isn't inside it.
    fn list(&mut self, id: u64) {
        let own = self.inside(id);
        let places: Vec<u64> = (self.nodes.keys().copied())
            .filter(|i| !own.contains(i))
            .collect();
        let to = places[self.dice.roll(places.len())];
        let children = self.nodes[&to].1.len();
        let at = self.dice.roll(children + 1);
        self.nodes.get_mut(&to).unwrap().1.insert(at, id);
    }

    fn shuffle(&mut self) {
        for _ in 0..=self.dice.roll(3) {
            let id = 1 + self.dice.roll(SHUFFLED as usize - 1) as u64;
            if !self.nodes.contains_key(&id) {
                let role = self.role();
                self.nodes.insert(id, (role, vec![]));
                self.list(id);
                continue;
            }
            match self.dice.roll(4) {
                0 => {
                    let gone = self.inside(id);
                    self.unlist(id);
                    self.nodes.retain(|i, _| !gone.contains(i));
                }
                1 => {
                    self.unlist(id);
                    self.list(id);
                }
                _ => {
                    let role = self.role();
                    self.nodes.get_mut(&id).unwrap().0 = role;
                }
            }
        }
        let roots: Vec<u64> = (self.nodes.iter())
            .filter(|(id, (role, _))| *role == Role::PasswordInput || self.marked.contains(id))
            .map(|(&id, _)| id)
            .collect();
        for id in roots {
            let inside = self.inside(id);
            self.marked.extend(inside);
        }
    }

    /// The node as the app makes it now.
    fn node(&mut self, id: u64) -> Node {
        let (role, children) = self.nodes[&id].clone();
        if role == Role::PasswordInput {
            self.passwords.insert(id);
        }
        let was_password = self.passwords.contains(&id);
        let shows = |c: &u64| self.marked.contains(c) && self.nodes[c].0 == Role::TextRun;
        // A field's value says its runs again.
        let repeats = children.iter().any(shows)
            && matches!(role, Role::TextInput | Role::Label | Role::Document);
        self.words += 1;
        let words = if self.marked.contains(&id) {
            format!("{SECRET} {}", self.words)
        } else {
            format!("plain {}", self.words)
        };
        let mut n = parent(role, &children);
        if self.dice.one_in(4) {
            n.set_label(format!("label {id}"));
        }
        if self.dice.one_in(4) {
            n.add_action(Action::Click);
        }
        if repeats {
            n.set_value(format!("{SECRET} again"));
        } else if !self.dice.one_in(4) {
            n.set_value(words.as_str());
        }
        n.set_character_lengths(vec![1; words.len()]);
        let mut sometimes = |set: fn(&mut Node, String)| {
            if self.dice.one_in(3) {
                set(&mut n, words.clone());
            }
        };
        sometimes(|n, w| n.set_description(w));
        sometimes(|n, w| n.set_tooltip(w));
        sometimes(|n, w| n.set_placeholder(w));
        sometimes(|n, w| n.set_role_description(w));
        sometimes(|n, w| n.set_class_name(w));
        if !was_password {
            sometimes(|n, w| n.set_author_id(w));
        }
        sometimes(|n, w| n.set_state_description(w));
        sometimes(|n, w| n.set_html_tag(w));
        let mut other = || NodeId(self.dice.roll(SHUFFLED as usize) as u64);
        n.set_labelled_by(vec![other(), other()]);
        n.set_described_by(vec![other()]);
        n.set_error_message(other());
        let at = |node| TextPosition {
            node,
            character_index: 1,
        };
        n.set_text_selection(TextSelection {
            anchor: at(other()),
            focus: at(other()),
        });
        n
    }

    /// What changed, or all of it.
    fn update(&mut self, whole: bool) -> TreeUpdate {
        let ids: Vec<u64> = self.nodes.keys().copied().collect();
        self.last.retain(|id, _| self.nodes.contains_key(id));
        let mut nodes = Vec::new();
        for id in ids {
            let (role, children) = &self.nodes[&id];
            let same = self.last.get(&id).is_some_and(|n| {
                n.role() == *role
                    && n.children()
                        .iter()
                        .map(|c| c.0)
                        .eq(children.iter().copied())
            });
            // What a node's runs say is in its own value: both go together.
            let runs = children.iter().any(|c| self.nodes[c].0 == Role::TextRun);
            let was = self.last.get(&id).is_some_and(|n| {
                n.value().is_some_and(|v| v.contains(SECRET)) && !self.marked.contains(&id)
            });
            if whole || !same || runs || was || self.dice.one_in(6) {
                let n = self.node(id);
                self.last.insert(id, n.clone());
                nodes.push((id, n));
            }
        }
        let in_tree: Vec<u64> = self.nodes.keys().copied().collect();
        let focus = in_tree[self.dice.roll(in_tree.len())];
        if whole {
            TreeUpdate {
                focus: NodeId(focus),
                ..full(nodes)
            }
        } else {
            part(nodes, focus)
        }
    }
}

#[test]
fn no_shuffle_of_the_tree_lets_a_secret_out() {
    let (mut plain, mut secure, mut errors) = (0, 0, 0);
    for seed in 1..=60 {
        let mut s = Shuffler {
            dice: Dice(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed)),
            nodes: BTreeMap::from([(0, (Role::Window, vec![]))]),
            marked: BTreeSet::new(),
            passwords: BTreeSet::new(),
            last: BTreeMap::new(),
            words: 0,
        };
        let mut r = Rig::new(s.update(true));
        for step in 0..150 {
            let what = format!("seed {seed}, step {step}");
            s.shuffle();
            let whole = s.dice.one_in(10);
            let mut u = s.update(whole);
            match s.dice.roll(20) {
                // The update is broken, and the app starts over.
                0 => {
                    u.focus = NodeId(99);
                    let e = r.p.update_if_active(|| u).unwrap_err();
                    assert!(!format!("{e:?} {e}").contains(SECRET), "{what}: {e}");
                    errors += 1;
                    r.read();
                    r.update(s.update(true));
                }
                // Another reader.
                1 => {
                    r.p.deactivate();
                    r.app.first = Some(s.update(true));
                    r.p.activate(&mut r.app).unwrap();
                    r.read();
                }
                _ => {
                    r.update(u);
                }
            }
            let id = 1 + s.dice.roll(40) as u64;
            let verb = [1, 2, 3][s.dice.roll(3)];
            let result = r.invoke(ask(1_000 * seed + step, id, verb));
            assert!(!format!("{result:?}").contains(SECRET), "{what}");
            let held = format!("{:?}", r.mirror);
            assert!(!held.contains(SECRET), "{what}: {held}");
            assert!(!r.leaked(SECRET), "{what}: in a frame");
            r.all.clear();
            plain += r.mirror.iter().filter(|n| n.name.contains("plain")).count();
            secure += r.mirror.iter().filter(|n| n.is_secure()).count();
            // The whole tree says the same as the changes did.
            if s.dice.one_in(10) {
                let before: Vec<_> = r.mirror.iter().cloned().collect();
                r.p.resync().unwrap();
                r.read();
                assert!(before.iter().eq(r.mirror.iter()), "{what}");
            }
        }
    }
    // The test is worth something only if both kinds were there.
    assert!(
        plain > 1_000 && secure > 1_000 && errors > 100,
        "{plain} {secure} {errors}"
    );
}

// ---- cost -------------------------------------------------------------------

/// Far more than a linear pass needs in a debug build, far less than a
/// quadratic one.
const SOON: Duration = Duration::from_secs(10);

#[test]
fn naming_nested_buttons_is_linear() {
    let deep = 20_000;
    let mut nodes: Vec<(u64, Node)> = (0..deep)
        .map(|i| (i, parent(Role::Button, &[i + 1])))
        .collect();
    nodes.push((deep, Node::new(Role::Image)));
    let start = Instant::now();
    let r = Rig::new(full(nodes));
    let took = start.elapsed();
    assert_eq!(r.mirror.len() as u64, deep + 1);
    assert!(took < SOON, "{took:?}");
}

#[test]
fn naming_cells_by_their_group_is_linear() {
    let many = 20_000;
    let cells: Vec<u64> = (2..many).collect();
    let mut nodes = vec![
        (0, parent(Role::Window, &[1])),
        (1, parent(Role::Group, &cells)),
    ];
    nodes.extend(cells.iter().map(|&i| {
        let mut n = Node::new(Role::Cell);
        n.set_labelled_by(vec![NodeId(1)]);
        (i, n)
    }));
    let start = Instant::now();
    let r = Rig::new(full(nodes));
    let took = start.elapsed();
    assert!(r.mirror.len() > 1_000);
    assert!(took < SOON, "{took:?}");
}

#[test]
fn naming_many_nodes_by_one_long_text_is_linear() {
    // n cells and then 4n, all named by one very long label, timed in the
    // same run: linear work takes about 4 times as long, quadratic about 16.
    // A ratio, not a bound, so it holds on any machine and in a debug build.
    let named = |many: u64| {
        let cells: Vec<u64> = (3..3 + many).collect();
        let mut nodes = vec![
            (0, parent(Role::Window, &[1, 2])),
            (1, label(&"word ".repeat(800_000))),
            (2, parent(Role::Group, &cells)),
        ];
        nodes.extend(cells.iter().map(|&i| {
            let mut n = Node::new(Role::Cell);
            n.set_labelled_by(vec![NodeId(1); 10]);
            (i, n)
        }));
        let start = Instant::now();
        let r = Rig::new(full(nodes));
        let took = start.elapsed();
        let cell = r.mirror.iter().last().unwrap();
        assert_eq!(cell.name.len(), pap_schema::MAX_STRING_BYTES);
        took
    };
    let n = 3_000;
    let small = named(n);
    let big = named(4 * n);
    let ratio = big.as_secs_f64() / small.as_secs_f64().max(1e-3);
    assert!(
        ratio < 6.0,
        "{n} cells {small:?}, {} cells {big:?}: {ratio:.1}x",
        4 * n
    );
}

#[test]
fn nodes_are_counted_before_anything_is_built() {
    // None of these would be sent, so only a count of the app's own nodes
    // can stop them: four for each node the reader takes.
    let many = 4 * 100_000;
    let ids: Vec<u64> = (2..2 + many).collect();
    let mut hidden = parent(Role::Group, &ids);
    hidden.set_hidden();
    let mut nodes = vec![(0, parent(Role::Window, &[1])), (1, hidden)];
    nodes.extend(ids.iter().map(|&i| (i, Node::new(Role::Cell))));
    let mut r = Rig::new(two_buttons());
    let got = r.p.update_if_active(|| part(nodes, 0));
    assert!(matches!(got, Err(UpdateError::TooBig(_))), "{got:?}");
    r.read();
    assert_eq!(r.mirror.len(), 1);
}

#[test]
fn words_are_gathered_in_reading_order_by_whoever_needs_them() {
    let press = |role, children: &[u64]| {
        let mut n = parent(role, children);
        n.add_action(Action::Click);
        n
    };
    let mut aside = Node::new(Role::Cell);
    aside.set_labelled_by(vec![NodeId(3), NodeId(5)]);
    let mut group = parent(Role::Group, &[8]);
    group.set_label("group");
    let r = Rig::new(full(vec![
        (0, parent(Role::Window, &[1, 10])),
        (1, press(Role::ListItem, &[2, 3, 5, 7, 9])),
        (2, label(" one ")),
        (3, parent(Role::Paragraph, &[4])),
        (4, run("two")),
        (5, press(Role::Link, &[6])),
        (6, label("link")),
        (7, group),
        (8, label("in the group")),
        (9, label("last")),
        (10, aside),
    ]));
    let names: Vec<&str> = r.mirror.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"one two group last"), "{names:?}");
    assert!(names.contains(&"link"), "{names:?}");
    assert!(names.contains(&"two link"), "{names:?}");
}
