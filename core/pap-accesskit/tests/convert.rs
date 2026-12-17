//! AccessKit tree updates in, PAP frames out, and invokes back.
//!
//! Every frame the provider sends is decoded and applied to a mirror, as the
//! helper does, so each test reads what a consumer would hold.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, Affine, CustomAction,
    Invalid, Node, NodeId, Rect, Role, TextPosition, TextSelection, Toggled, TreeId, TreeInfo,
    TreeUpdate, Uuid,
};
use pap_accesskit::{Delivery, Provider, ROLES, Transport, UpdateError, role};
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
    fn send(&mut self, frame: Vec<u8>) -> Delivery {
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

    fn invoke(&mut self, inv: pb::Invoke) -> pb::InvokeResult {
        self.p.invoke(&inv, NOW, &mut self.app);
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
fn nothing_is_built_or_sent_until_someone_reads() {
    let wire = Wire::default();
    let mut p = Provider::new(wire.clone());
    p.update_if_active(|| panic!("the app was asked for a tree nobody reads"))
        .unwrap();
    // An app that has no tree yet sends it when it has.
    let mut app = App::default();
    p.activate(&mut app).unwrap();
    assert!(wire.sent.borrow().is_empty());
    p.update_if_active(two_buttons).unwrap();
    assert_eq!(wire.sent.borrow().len(), 1);
    p.deactivate();
    p.update_if_active(|| panic!("nobody reads any more"))
        .unwrap();
    assert_eq!(wire.sent.borrow().len(), 1);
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
