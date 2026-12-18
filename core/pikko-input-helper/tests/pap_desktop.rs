//! The merged desktop tree and `PapRead` (Task 4), on the recorded
//! practice-app trees. The helper is a binary crate, so the modules under
//! test are included from `src/` as they are; nothing here needs a bus, a
//! display or Linux.
#![allow(dead_code, unused_imports)]

#[path = "../src/logic.rs"]
mod logic;
#[path = "../src/pap/mod.rs"]
mod pap;
#[path = "support/pikko_mods.rs"]
mod pikko;
#[path = "../src/walk.rs"]
mod walk;

use std::collections::{HashMap, HashSet};

use pap::bridge::Caps;
use pap::desktop::{
    Desktop, PROTECTED_NAME, SYSTEM_PROMPT_NAME, SourceRef, VerbRoute, View, ref_element,
    strings_fit,
};
use pap::serve::serve;
use pap::sources::{NativeSource, SharedSources, Taken};
use pap_schema::{
    Body, Frame, MAX_STRING_TABLE_BYTES, MAX_STRINGS, StringTable, decode_frame, encode_frame,
    encode_parts, pb,
};
use pap_tree::{
    Action, Mirror, Node, NodeValue, RectI, Refs, Risk, Role, Shape, States, UndoKind,
    compact_outline, diff,
};
use pikko::atspi::{AtspiTree, FixtureAtspi};
use pikko::windows::CompWindow;
use pikko_agent::computer::pap::{PapRead, PapScope, PapUpdate};
use pikko_agent::computer::{Element, NeverShow, Rect};
use serde_json::{Value, json};

const SCREENS: &[Rect] = &[Rect {
    x: 0.0,
    y: 0.0,
    width: 1440.0,
    height: 900.0,
}];
const APP: &str = "org.pikkoos.CcPractice";
const KEEPASS: &str = "org.keepassxc.KeePassXC";

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/atspi/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// A compositor window with its client area at 100,50; `front` is its place
/// in the stacking order (0 is the front), and the front one has focus.
fn win(id: u32, pid: i32, app_id: &str, title: &str, front: u32) -> CompWindow {
    CompWindow {
        id,
        pid,
        app_id: app_id.into(),
        title: title.into(),
        rect: r(100.0, 50.0, 480.0, 360.0),
        output: "HEADLESS-1".into(),
        stacking: front,
        state: u32::from(front == 0),
    }
}

fn mail_window() -> CompWindow {
    win(1, 46, APP, "Practice Mail", 0)
}

fn keepass_window() -> CompWindow {
    let mut w = win(3, 99, KEEPASS, "KeePassXC", 1);
    w.rect = r(700.0, 100.0, 400.0, 300.0);
    w
}

/// The unit each test process runs in (none: unproven, never read).
fn no_scope(pid: i32) -> Option<String> {
    let app = match pid {
        46 => APP,
        47 => "org.example.Mail2",
        76 | 77 => "org.example.Other",
        99 => KEEPASS,
        10 => NOTES,
        11 => SHEETS,
        _ => return None,
    };
    Some(app.into())
}

/// What the shell's guard said, as `serve` takes it.
#[derive(Default, Clone)]
struct Guard {
    system_prompt: bool,
    protected: Vec<Rect>,
}

fn req(since: Option<u64>, scope: PapScope) -> PapRead {
    PapRead {
        keep: true,
        since,
        scope,
        shape: Shape::default(),
    }
}

/// One `PapRead` against the tree in `json` with these windows: the answer,
/// and the reader (for the calls it recorded).
fn read_with(
    d: &mut Desktop,
    json: &str,
    windows: &[CompWindow],
    guard: &Guard,
    r: &PapRead,
) -> (PapUpdate, FixtureAtspi) {
    read_full(d, json, windows, guard, None, r)
}

/// As `read_with`, with the native sources the helper holds.
fn read_full(
    d: &mut Desktop,
    json: &str,
    windows: &[CompWindow],
    guard: &Guard,
    native: Option<&SharedSources>,
    r: &PapRead,
) -> (PapUpdate, FixtureAtspi) {
    let reader = FixtureAtspi::from_json(json).expect("fixture");
    let mut tree = AtspiTree::new(reader, windows.to_vec());
    let never_show = NeverShow::default();
    let view = View {
        windows,
        screens: SCREENS,
        never_show: &never_show,
        scope_of: &no_scope,
        system_prompt: guard.system_prompt,
        protected: &guard.protected,
        native,
    };
    let update = serve(d, Some(&mut tree), &view, r).expect("a read");
    let reader = std::mem::take(tree.reader_mut());
    (update, reader)
}

fn read(d: &mut Desktop, json: &str, windows: &[CompWindow], r: &PapRead) -> PapUpdate {
    read_with(d, json, windows, &Guard::default(), r).0
}

fn frames(u: &PapUpdate) -> Vec<Frame> {
    u.frames
        .iter()
        .map(|f| decode_frame(f, usize::MAX).expect("a frame"))
        .collect()
}

/// The seq agentd's mirror is at after this answer.
fn last_seq(u: &PapUpdate) -> u64 {
    frames(u).last().unwrap().header.seq
}

/// agentd's side: a mirror that takes each answer as its own stream (F5).
fn apply(m: &mut Mirror, u: &PapUpdate) {
    m.clear_strings();
    for f in frames(u) {
        m.apply(&f).expect("the frame applies");
    }
}

fn mirror_of(u: &PapUpdate) -> Mirror {
    let mut m = Mirror::new();
    apply(&mut m, u);
    m
}

fn named<'a>(m: &'a Mirror, role: Role, name: &str) -> &'a Node {
    m.iter()
        .find(|n| n.role == role && n.name == name)
        .unwrap_or_else(|| panic!("no {role:?} {name:?}"))
}

fn root_children(m: &Mirror) -> Vec<&Node> {
    m.root()
        .unwrap()
        .children
        .iter()
        .map(|c| m.node(*c).unwrap())
        .collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn second_read_is_a_diff_of_changed_fields() {
    let mut d = Desktop::new();
    let json = fixture("practice-mail.json");
    let first = read(&mut d, &json, &[mail_window()], &req(None, PapScope::All));
    let s1 = last_seq(&first);
    let mut m = mirror_of(&first);
    let subject = named(&m, Role::TextInput, "Subject").id;

    let changed = json.replace("\"value\": \"Hello\"", "\"value\": \"Hi there\"");
    assert_ne!(changed, json);
    let second = read(
        &mut d,
        &changed,
        &[mail_window()],
        &req(Some(s1), PapScope::All),
    );
    let fs = frames(&second);
    assert_eq!(fs.len(), 1, "one frame");
    assert_eq!(fs[0].header.base_seq, s1);
    let Body::Diff(diff) = &fs[0].body else {
        panic!("not a diff: {:?}", fs[0].body);
    };
    assert_eq!(
        diff.upserts,
        vec![pb::Node {
            id: subject,
            value: Some(pb::Value {
                kind: Some(pb::value::Kind::Text("Hi there".into())),
            }),
            ..pb::Node::default()
        }],
        "one upsert with the id and the value"
    );
    assert!(diff.removed.is_empty() && diff.focus.is_none() && !diff.more);

    apply(&mut m, &second);
    assert_eq!(
        m.node(subject).unwrap().value,
        Some(NodeValue::Text("Hi there".into()))
    );
    assert_eq!(m.seq(), last_seq(&second));
}

#[test]
fn unknown_since_gets_a_snapshot() {
    let mut d = Desktop::starting_at(1_000);
    let json = fixture("practice-mail.json");
    let u = read(
        &mut d,
        &json,
        &[mail_window()],
        &req(Some(999), PapScope::All),
    );
    let fs = frames(&u);
    let Body::Snapshot(first) = &fs[0].body else {
        panic!("not a snapshot: {:?}", fs[0].body);
    };
    assert_eq!(fs[0].header.base_seq, 0, "a snapshot starts over");
    assert_eq!(fs[0].header.seq, 1_000);
    let _ = first;
    for (i, f) in fs.iter().enumerate() {
        let Body::Snapshot(s) = &f.body else {
            panic!("part {i} is not a snapshot part");
        };
        assert_eq!(
            s.more,
            i + 1 < fs.len(),
            "only the last part has more=false"
        );
    }
    // It reads back whole.
    let m = mirror_of(&u);
    assert_eq!(m.root().unwrap().key.as_deref(), Some("desktop"));
}

#[test]
fn since_any_of_last_8_gets_a_diff() {
    let mut d = Desktop::new();
    let json = fixture("practice-mail.json");
    let mut seqs = Vec::new();
    for _ in 0..10 {
        let u = read(&mut d, &json, &[mail_window()], &req(None, PapScope::All));
        seqs.push(last_seq(&u));
    }
    let from4 = read(
        &mut d,
        &json,
        &[mail_window()],
        &req(Some(seqs[3]), PapScope::All),
    );
    let fs = frames(&from4);
    assert_eq!(fs.len(), 1);
    assert!(matches!(fs[0].body, Body::Diff(_)), "{:?}", fs[0].body);
    assert_eq!(fs[0].header.base_seq, seqs[3]);

    let from1 = read(
        &mut d,
        &json,
        &[mail_window()],
        &req(Some(seqs[0]), PapScope::All),
    );
    let fs = frames(&from1);
    assert!(matches!(fs[0].body, Body::Snapshot(_)), "{:?}", fs[0].body);
    assert_eq!(fs[0].header.base_seq, 0);
}

/// The mail page with one more button, "Archive", after "Send".
fn mail_with_archive() -> String {
    let mut v: Value = serde_json::from_str(&fixture("practice-mail.json")).unwrap();
    let panel = &mut v["apps"][0]["root"]["children"][0]["children"][0]["children"];
    panel.as_array_mut().unwrap().push(json!({
        "role": "push button",
        "name": "Archive",
        "states": ["focusable", "sensitive", "showing", "visible"],
        "extents": {"x": 16, "y": 184, "width": 448, "height": 34},
        "children": [],
        "actions": ["click"]
    }));
    v.to_string()
}

#[test]
fn dump_read_between_session_reads_keeps_names_right() {
    let mut d = Desktop::new();
    let json = fixture("practice-mail.json");
    let first = read(
        &mut d,
        &json,
        &[mail_window()],
        &req(None, PapScope::Focused),
    );
    let s1 = last_seq(&first);
    let at_s1 = mirror_of(&first);

    let more = mail_with_archive();
    let a = read(
        &mut d,
        &more,
        &[mail_window()],
        &req(Some(s1), PapScope::Focused),
    );
    assert!(matches!(frames(&a)[0].body, Body::Diff(_)));
    // `pikko pap dump`: a second reader, asking for a snapshot.
    let dump = read(&mut d, &more, &[mail_window()], &req(None, PapScope::All));
    assert!(matches!(frames(&dump)[0].body, Body::Snapshot(_)));
    let b = read(
        &mut d,
        &more,
        &[mail_window()],
        &req(Some(s1), PapScope::Focused),
    );
    let fb = frames(&b);
    assert_eq!(fb.len(), 1);
    let Body::Diff(diff) = &fb[0].body else {
        panic!("not a diff");
    };
    // Its refs resolve from its own new_strings alone.
    let own = diff.new_strings.len() as u32;
    for n in &diff.upserts {
        for r in [n.name_ref, n.key_ref, n.description_ref, n.role_raw_ref]
            .into_iter()
            .flatten()
        {
            assert!(r <= own, "ref {r} is past this answer's {own} strings");
        }
    }

    let names =
        |m: &Mirror| -> Vec<(u64, String)> { m.iter().map(|n| (n.id, n.name.clone())).collect() };
    let mut ma = at_s1.clone();
    apply(&mut ma, &a);
    let mut mb = at_s1.clone();
    apply(&mut mb, &b);
    assert_eq!(names(&mb), names(&ma));
    named(&mb, Role::Button, "Archive");
    named(&mb, Role::Button, "Send");
}

#[test]
fn hidden_whole_window_has_no_children_and_says_hidden() {
    let mut d = Desktop::new();
    let json = fixture("practice-mail.json");
    let u = read(
        &mut d,
        &json,
        &[mail_window(), keepass_window()],
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let windows = root_children(&m);
    assert_eq!(windows.len(), 2, "front to back: mail, then KeePassXC");
    assert_eq!(windows[0].name, "Practice Mail");
    let kp = windows[1];
    assert_eq!(kp.role, Role::Window);
    assert!(kp.states.contains(States::HIDDEN));
    assert_eq!(kp.name, "");
    assert!(kp.children.is_empty());
    assert_eq!(kp.key, None, "not even the app id names it");
    assert_eq!(
        kp.bounds,
        Some(RectI {
            x: 700,
            y: 100,
            w: 400,
            h: 300
        })
    );
    let outline = compact_outline(&m, &Shape::default(), &Refs::new(&m));
    let line = format!("[#{}] window hidden", kp.id);
    assert!(outline.lines().any(|l| l.trim() == line), "{outline}");
    for f in &u.frames {
        assert!(!contains(f, b"KeePassXC") && !contains(f, b"keepassxc"));
    }
}

#[test]
fn system_prompt_hides_everything() {
    let mut d = Desktop::new();
    let guard = Guard {
        system_prompt: true,
        protected: vec![r(500.0, 400.0, 300.0, 200.0)],
    };
    let (u, reader) = read_with(
        &mut d,
        &fixture("practice-mail.json"),
        &[mail_window(), keepass_window()],
        &guard,
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let kids = root_children(&m);
    assert_eq!(kids.len(), 1, "exactly one child");
    assert_eq!(kids[0].role, Role::Window);
    assert_eq!(kids[0].name, SYSTEM_PROMPT_NAME);
    assert_eq!(SYSTEM_PROMPT_NAME, "A system prompt is open");
    assert!(kids[0].children.is_empty());
    assert!(kids[0].states.contains(States::HIDDEN));
    assert_eq!(m.len(), 2, "the desktop and the prompt, nothing else");
    assert!(
        reader.raw_calls.is_empty(),
        "nothing is read while a system prompt is open"
    );
    for f in &u.frames {
        assert!(!contains(f, b"Practice Mail"));
    }
}

#[test]
fn protected_rect_is_a_named_pane_without_actions() {
    let mut d = Desktop::new();
    let guard = Guard {
        system_prompt: false,
        protected: vec![r(500.0, 400.0, 300.0, 200.0)],
    };
    let (u, _) = read_with(
        &mut d,
        &fixture("practice-mail.json"),
        &[mail_window()],
        &guard,
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let kids = root_children(&m);
    assert_eq!(kids.len(), 2, "the pane, in front, then the window");
    let pane = kids[0];
    assert_eq!(pane.role, Role::Pane);
    assert_eq!(pane.name, PROTECTED_NAME);
    assert_eq!(PROTECTED_NAME, "Plutos");
    assert!(pane.actions.is_empty() && pane.children.is_empty());
    assert_eq!(
        pane.bounds,
        Some(RectI {
            x: 500,
            y: 400,
            w: 300,
            h: 200
        })
    );
    assert_eq!(kids[1].name, "Practice Mail");
}

/// The mail app and the sign-in app on one bus, two windows.
fn mail_and_login() -> String {
    let mut mail: Value = serde_json::from_str(&fixture("practice-mail.json")).unwrap();
    let login: Value = serde_json::from_str(&fixture("practice-login.json")).unwrap();
    let app = login["apps"][0].clone();
    mail["apps"].as_array_mut().unwrap().push(app);
    mail.to_string()
}

#[test]
fn focused_scope_reads_only_the_focused_window() {
    let mut d = Desktop::new();
    let other = win(2, 76, "org.example.Other", "Practice Sign in", 1);
    let (u, reader) = read_with(
        &mut d,
        &mail_and_login(),
        &[other.clone(), mail_window()],
        &Guard::default(),
        &req(None, PapScope::Focused),
    );
    let m = mirror_of(&u);
    let kids = root_children(&m);
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].name, "Practice Mail");
    assert_eq!(
        kids[0].key.as_deref(),
        Some("window.org.pikkoos.CcPractice")
    );
    let other_bus = |b: &str| b == ":fixture.1";
    assert!(
        reader.raw_calls.iter().all(|n| !other_bus(&n.bus)),
        "the other window was read: {:?}",
        reader.raw_calls
    );
    assert!(reader.detail_calls.iter().all(|(_, n)| !other_bus(&n.bus)));

    // With every window, both are there, front to back.
    let (u, _) = read_with(
        &mut d,
        &mail_and_login(),
        &[other, mail_window()],
        &Guard::default(),
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let names: Vec<&str> = root_children(&m).iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Practice Mail", "Practice Sign in"]);
}

/// What a settle compares (F28): the focused window read whole, every other
/// window as its bare node (the same id an All read gives it, nothing else),
/// and nothing asked of another app. A look: no ids aged, nothing kept.
#[test]
fn settle_scope_reads_the_focused_window_and_lists_the_others_bare() {
    let mut d = Desktop::new();
    let other = win(2, 76, "org.example.Other", "Practice Sign in", 1);
    let windows = [other, mail_window()];
    let look = PapRead {
        keep: false,
        ..req(None, PapScope::Settle)
    };
    let (u, reader) = read_with(
        &mut d,
        &mail_and_login(),
        &windows,
        &Guard::default(),
        &look,
    );
    let m = mirror_of(&u);
    let kids = root_children(&m);
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0].name, "Practice Mail");
    assert!(!kids[0].children.is_empty());
    assert_eq!(kids[1].role, Role::Window);
    assert_eq!(kids[1].name, "", "an unread window's title never leaves");
    assert_eq!(kids[1].key, None);
    assert!(kids[1].children.is_empty());
    let other_bus = |b: &str| b == ":fixture.1";
    assert!(
        reader.raw_calls.iter().all(|n| !other_bus(&n.bus)),
        "the other window was read: {:?}",
        reader.raw_calls
    );
    assert!(reader.detail_calls.iter().all(|(_, n)| !other_bus(&n.bus)));
    assert!(d.kept_seqs().is_empty(), "a look keeps nothing");

    // The ids are the ones a real read of every window gives.
    let (all, _) = read_with(
        &mut d,
        &mail_and_login(),
        &windows,
        &Guard::default(),
        &req(None, PapScope::All),
    );
    let all = mirror_of(&all);
    let ids = |m: &Mirror| root_children(m).iter().map(|n| n.id).collect::<Vec<_>>();
    assert_eq!(ids(&m), ids(&all));
    assert_eq!(
        serde_json::to_string(&PapScope::Settle).unwrap(),
        r#""settle""#
    );
}

#[test]
fn app_scope_reads_that_apps_windows() {
    let mut d = Desktop::new();
    let other = win(2, 76, "org.example.Other", "Practice Sign in", 1);
    let (u, reader) = read_with(
        &mut d,
        &mail_and_login(),
        &[mail_window(), other],
        &Guard::default(),
        &req(None, PapScope::App("org.example.Other".into())),
    );
    let m = mirror_of(&u);
    let names: Vec<&str> = root_children(&m).iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Practice Sign in"]);
    assert!(reader.raw_calls.iter().all(|n| n.bus != ":fixture.0"));
}

#[test]
fn window_and_child_bounds_are_screen_points() {
    let mut d = Desktop::new();
    let u = read(
        &mut d,
        &fixture("practice-mail.json"),
        &[mail_window()],
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let root = m.root().unwrap();
    assert_eq!(
        (root.role, root.key.as_deref()),
        (Role::Desktop, Some("desktop"))
    );
    let w = root_children(&m)[0];
    assert_eq!(
        w.bounds,
        Some(RectI {
            x: 100,
            y: 50,
            w: 480,
            h: 360
        })
    );
    // "To" is at 16,16 inside the window.
    assert_eq!(
        named(&m, Role::TextInput, "To").bounds,
        Some(RectI {
            x: 116,
            y: 66,
            w: 448,
            h: 34
        })
    );
    // The focus is the focused field.
    assert_eq!(m.focus(), Some(named(&m, Role::TextInput, "To").id));
}

#[test]
fn ref_names_a_node_by_id_or_unique_key() {
    let mut d = Desktop::new();
    let u = read(
        &mut d,
        &fixture("practice-mail.json"),
        &[mail_window(), keepass_window()],
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let send = named(&m, Role::Button, "Send");
    let by_id = ref_element(&m, &format!("#{}", send.id)).unwrap();
    let by_key = ref_element(&m, "send-btn").unwrap();
    assert_eq!(by_id.frame, by_key.frame);
    // Send is at 16,142 (448 by 34) inside the window at 100,50.
    assert_eq!(by_id.frame, r(116.0, 192.0, 448.0, 34.0));
    assert!(!by_id.secure);
    assert_eq!(by_id.app_bundle, APP);
    assert_eq!(by_id.window_title, "Practice Mail");
    // The hidden window is secure, and carries no title.
    let kp = root_children(&m)[1].id;
    let hidden = ref_element(&m, &format!("#{kp}")).unwrap();
    assert!(hidden.secure);
    assert_eq!(hidden.window_title, "");
    assert!(ref_element(&m, "#999999").is_none());
    assert!(ref_element(&m, "no-such-key").is_none());
}

#[test]
fn viewport_only_leaves_out_offscreen_nodes_and_counts_them() {
    let mut v: Value = serde_json::from_str(&fixture("practice-mail.json")).unwrap();
    // "Body" moves below the window: off screen.
    let body = &mut v["apps"][0]["root"]["children"][0]["children"][0]["children"][2];
    assert_eq!(body["name"], "Body");
    body["extents"] = json!({"x": 16, "y": 900, "width": 448, "height": 34});
    let json = v.to_string();
    let mut d = Desktop::new();
    let all = mirror_of(&read(
        &mut d,
        &json,
        &[mail_window()],
        &req(None, PapScope::All),
    ));
    assert!(
        named(&all, Role::TextInput, "Body")
            .states
            .contains(States::OFFSCREEN)
    );
    // Its centre isn't on screen: a ref to it finds nothing to click.
    let body = named(&all, Role::TextInput, "Body").id;
    assert!(ref_element(&all, &format!("#{body}")).is_none());
    let to = named(&all, Role::TextInput, "To").id;
    assert!(ref_element(&all, &format!("#{to}")).is_some());
    let mut r = req(None, PapScope::All);
    r.shape.viewport_only = true;
    let seen = mirror_of(&read(&mut d, &json, &[mail_window()], &r));
    assert!(seen.iter().all(|n| n.name != "Body"));
    let panel = seen
        .iter()
        .find(|n| {
            n.children
                .iter()
                .any(|c| seen.node(*c).unwrap().name == "To")
        })
        .unwrap();
    assert_eq!(panel.row_count, Some(4), "the cut is marked");
}

#[test]
fn seqs_start_somewhere_new_each_boot() {
    // A helper started again must not reuse the last one's seqs, or agentd
    // could take a diff against the wrong tree.
    let json = fixture("practice-mail.json");
    let a = last_seq(&read(
        &mut Desktop::new(),
        &json,
        &[mail_window()],
        &req(None, PapScope::All),
    ));
    let b = last_seq(&read(
        &mut Desktop::new(),
        &json,
        &[mail_window()],
        &req(None, PapScope::All),
    ));
    assert_ne!(a, b);
    assert!(a > 1 && b > 1);
}

/// A made-up window whose `n` nodes each carry 4 distinct strings of about
/// `len` bytes (name, description, key and raw role), in panels of 1,000
/// (one node's child list must fit a frame part).
fn many_strings(n: usize, len: usize) -> String {
    let pad = "x".repeat(len.saturating_sub(12));
    let kids: Vec<Value> = (0..n)
        .map(|i| {
            json!({
                "role": format!("odd role {i} {pad}"),
                "name": format!("name {i} {pad}"),
                "description": format!("about {i} {pad}"),
                "accessible_id": format!("key-{i}-{pad}"),
                "states": ["sensitive", "showing", "visible"],
                "extents": {"x": 1, "y": 1, "width": 10, "height": 10},
                "children": []
            })
        })
        .collect();
    let panels: Vec<Value> = kids
        .chunks(1_000)
        .map(|c| {
            json!({
                "role": "panel", "name": "",
                "states": ["sensitive", "showing", "visible"],
                "extents": {"x": 0, "y": 0, "width": 480, "height": 360},
                "children": c
            })
        })
        .collect();
    json!({"apps": [{"name": "big", "pid": 46, "root": {
        "role": "application", "name": "big", "children": [{
            "role": "frame", "name": "Practice Mail",
            "states": ["active", "sensitive", "showing", "visible"],
            "extents": {"x": 0, "y": 0, "width": 480, "height": 360},
            "children": panels
        }]
    }}]})
    .to_string()
}

/// Every name, key, description and raw role of every node arrives (F5):
/// none is lost to a full string table.
fn assert_no_string_lost(json: &str) {
    let mut d = Desktop::new();
    let windows = [mail_window(), keepass_window()];
    let never_show = NeverShow::default();
    let protected = vec![r(500.0, 400.0, 300.0, 200.0)];
    let view = View {
        windows: &windows,
        screens: SCREENS,
        never_show: &never_show,
        scope_of: &no_scope,
        system_prompt: false,
        protected: &protected,
        native: None,
    };
    let tree = || {
        AtspiTree::new(
            FixtureAtspi::from_json(json).expect("fixture"),
            windows.to_vec(),
        )
    };
    let u = serve(&mut d, Some(&mut tree()), &view, &req(None, PapScope::All)).unwrap();
    let got = mirror_of(&u);
    // The same read again: the helper's own tree, with the same ids.
    let want = d
        .build(Some(&mut tree()), &view, &PapScope::All, &Shape::default())
        .mirror;
    assert!(
        want.len() > 1_000,
        "the window was read: {} nodes",
        want.len()
    );
    assert!(
        strings_fit(&want),
        "the caps keep a response's strings in the table"
    );
    let fields = |n: &Node| {
        (
            n.id,
            n.name.clone(),
            n.description.clone(),
            n.key.clone(),
            n.role_raw.clone(),
        )
    };
    let want: Vec<_> = want.iter().map(fields).collect();
    let got: Vec<_> = got.iter().map(fields).collect();
    assert_eq!(got.len(), want.len());
    assert!(got == want, "a string was lost on the way");
}

#[test]
fn a_full_response_never_loses_a_string_by_count() {
    // 4 distinct strings a node: past MAX_STRINGS before the walker's budget.
    let n = MAX_STRINGS / 4 + 500;
    assert_no_string_lost(&many_strings(n, 16));
}

#[test]
fn a_full_response_never_loses_a_string_by_bytes() {
    // About 9 MiB of distinct strings: past the table's byte limit.
    let n = 9 * 1024 * 1024 / (4 * 160);
    assert!(n * 4 < MAX_STRINGS);
    assert_no_string_lost(&many_strings(n, 160));
}

#[test]
fn strings_fit_counts_distinct_strings_and_bytes() {
    let nodes = |count: usize, len: usize| -> Mirror {
        let pad = "y".repeat(len);
        let mut all = vec![Node {
            children: (2..count as u64 + 2).collect(),
            ..Node::new(1, Role::Desktop)
        }];
        for i in 0..count {
            all.push(Node {
                name: format!("{i} {pad}"),
                ..Node::new(i as u64 + 2, Role::Label)
            });
        }
        Mirror::from_tree(0, 1, all, None)
    };
    assert!(strings_fit(&nodes(10, 4)));
    assert!(!strings_fit(&nodes(MAX_STRINGS + 1, 0)));
    let big = MAX_STRING_TABLE_BYTES / 4000 + 1;
    assert!(!strings_fit(&nodes(big, 4000)));
}

/// The mail page in two apps: the practice app (window 1, in front) and a
/// second copy (pid 47, window 2 at 700,100, behind it). Both have a Send
/// button keyed "send-btn".
fn two_mails() -> String {
    let mut v: Value = serde_json::from_str(&fixture("practice-mail.json")).unwrap();
    let mut second = v["apps"][0].clone();
    second["pid"] = json!(47);
    v["apps"].as_array_mut().unwrap().push(second);
    v.to_string()
}

fn back_mail() -> CompWindow {
    let mut w = win(2, 47, "org.example.Mail2", "Practice Mail", 1);
    w.rect = r(700.0, 100.0, 480.0, 360.0);
    w
}

/// What `perform` asks: the element a ref names now, for a model that saw
/// the tree of seq `seen`.
fn ref_now(
    d: &mut Desktop,
    json: &str,
    windows: &[CompWindow],
    r: &str,
    seen: Option<u64>,
) -> Option<Element> {
    ref_now_with(d, json, windows, None, r, seen)
}

fn ref_now_with(
    d: &mut Desktop,
    json: &str,
    windows: &[CompWindow],
    native: Option<&SharedSources>,
    r: &str,
    seen: Option<u64>,
) -> Option<Element> {
    let mut tree = AtspiTree::new(FixtureAtspi::from_json(json).unwrap(), windows.to_vec());
    let never_show = NeverShow::default();
    let view = View {
        windows,
        screens: SCREENS,
        never_show: &never_show,
        scope_of: &no_scope,
        system_prompt: false,
        protected: &[],
        native,
    };
    d.ref_now(Some(&mut tree), &view, r, seen)
}

#[test]
fn a_key_resolves_in_the_tree_the_model_saw_and_an_id_desktop_wide() {
    let mut d = Desktop::new();
    let json = two_mails();
    let windows = [mail_window(), back_mail()];
    let front = r(116.0, 192.0, 448.0, 34.0);
    let back = r(716.0, 242.0, 448.0, 34.0);
    // No tree seen: the key is in both windows, so names nothing.
    assert!(ref_now(&mut d, &json, &windows, "[send-btn]", None).is_none());

    // The model saw the whole desktop: still in both.
    let u = read(&mut d, &json, &windows, &req(None, PapScope::All));
    let all_seq = last_seq(&u);
    let all = mirror_of(&u);
    let back_send = all
        .iter()
        .find(|n| n.name == "Send" && n.bounds.is_some_and(|b| b.x == 716))
        .expect("the back window's Send")
        .id;
    assert!(ref_now(&mut d, &json, &windows, "[send-btn]", Some(all_seq)).is_none());

    // The model saw the focused window: the key names its Send.
    let focused = last_seq(&read(
        &mut d,
        &json,
        &windows,
        &req(None, PapScope::Focused),
    ));
    for k in ["send-btn", "[send-btn]"] {
        let e = ref_now(&mut d, &json, &windows, k, Some(focused)).expect(k);
        assert_eq!(e.frame, front, "{k}");
        assert!(!e.secure);
    }
    // An id names a node anywhere on the desktop, read as it is now.
    for seen in [Some(focused), None, Some(1)] {
        let e = ref_now(&mut d, &json, &windows, &format!("#{back_send}"), seen).unwrap();
        assert_eq!(e.frame, back);
        assert_eq!(e.app_bundle, "org.example.Mail2");
    }

    // The front window is now a never-show app's: the Send the model saw
    // is gone from the tree, and the window itself is refused.
    let mut hidden = mail_window();
    hidden.app_id = KEEPASS.into();
    let now = [hidden, back_mail()];
    assert!(ref_now(&mut d, &json, &now, "[send-btn]", Some(focused)).is_none());
    let seen = d.kept(focused).unwrap();
    let win1 = root_children(seen)[0].id;
    let e = ref_now(&mut d, &json, &now, &format!("#{win1}"), Some(focused)).unwrap();
    assert!(e.secure, "a hidden window is refused");
    assert_eq!(e.window_title, "");
}

/// Two reads race: the model saw window A (Focused, front), then another
/// reader was answered with window B alone. The model's key goes to A,
/// never to B.
#[test]
fn a_key_never_resolves_in_a_tree_another_reader_was_answered() {
    let mut d = Desktop::new();
    let json = two_mails();
    let windows = [mail_window(), back_mail()];
    let a = r(116.0, 192.0, 448.0, 34.0);
    let b = r(716.0, 242.0, 448.0, 34.0);
    let model_saw = last_seq(&read(
        &mut d,
        &json,
        &windows,
        &req(None, PapScope::Focused),
    ));
    // `pikko pap dump app:org.example.Mail2`: only B, where the key is
    // unique too. It is now the newest tree answered.
    let dump = read(
        &mut d,
        &json,
        &windows,
        &req(None, PapScope::App("org.example.Mail2".into())),
    );
    let dump_seq = last_seq(&dump);
    assert_eq!(root_children(&mirror_of(&dump)).len(), 1);
    assert_eq!(d.kept_seqs().last(), Some(&dump_seq));

    let e = ref_now(&mut d, &json, &windows, "[send-btn]", Some(model_saw)).unwrap();
    assert_eq!(e.frame, a, "the Send the model saw");
    assert_ne!(e.frame, b);
    // Focus moved and the model's next read is of B: then B.
    let e = ref_now(&mut d, &json, &windows, "[send-btn]", Some(dump_seq)).unwrap();
    assert_eq!(e.frame, b);
}

#[test]
fn with_an_unknown_seq_a_key_must_be_unique_on_the_desktop() {
    let mut d = Desktop::new();
    let json = two_mails();
    let windows = [mail_window(), back_mail()];
    let seq = last_seq(&read(
        &mut d,
        &json,
        &windows,
        &req(None, PapScope::Focused),
    ));
    let unknown = Some(seq + 1_000);
    assert!(d.kept(seq + 1_000).is_none());
    // In both windows: refused, whichever the model may have meant.
    assert!(ref_now(&mut d, &json, &windows, "[send-btn]", unknown).is_none());
    assert!(ref_now(&mut d, &json, &windows, "[send-btn]", None).is_none());
    // With one window, unique: found.
    let one = [mail_window()];
    let mail = fixture("practice-mail.json");
    for seen in [unknown, None] {
        let e = ref_now(&mut d, &mail, &one, "[send-btn]", seen).unwrap();
        assert_eq!(e.frame, r(116.0, 192.0, 448.0, 34.0));
    }
}

#[test]
fn a_window_that_becomes_hidden_is_a_diff_without_its_title_or_children() {
    let mut d = Desktop::new();
    let json = fixture("practice-mail.json");
    let first = read(&mut d, &json, &[mail_window()], &req(None, PapScope::All));
    let s1 = last_seq(&first);
    let mut m = mirror_of(&first);
    let window = root_children(&m)[0].id;
    assert!(!root_children(&m)[0].children.is_empty());

    // The window's title now has a never-show word in it.
    let mut private = mail_window();
    private.title = "Practice Mail - Private".into();
    let second = read(&mut d, &json, &[private], &req(Some(s1), PapScope::All));
    let fs = frames(&second);
    assert_eq!(fs.len(), 1);
    assert!(matches!(fs[0].body, Body::Diff(_)), "{:?}", fs[0].body);
    for word in [
        &b"Private"[..],
        b"Practice Mail",
        b"CcPractice",
        b"Subject",
        b"Send",
        b"Hello",
    ] {
        assert!(
            !contains(&second.frames[0], word),
            "{:?} in the diff",
            String::from_utf8_lossy(word)
        );
    }
    apply(&mut m, &second);
    let w = m.node(window).unwrap();
    assert!(w.states.contains(States::HIDDEN));
    assert!(w.children.is_empty() && w.name.is_empty() && w.key.is_none());
    assert_eq!(m.len(), 2, "the desktop and the hidden window");
}

#[test]
fn a_system_prompt_after_a_read_is_a_diff_removing_every_window() {
    let mut d = Desktop::new();
    let json = fixture("practice-mail.json");
    let windows = [mail_window(), keepass_window()];
    let first = read(&mut d, &json, &windows, &req(None, PapScope::All));
    let s1 = last_seq(&first);
    let mut m = mirror_of(&first);
    let before: Vec<u64> = root_children(&m).iter().map(|n| n.id).collect();
    assert_eq!(before.len(), 2);

    let prompt = Guard {
        system_prompt: true,
        protected: vec![],
    };
    let (second, _) = read_with(
        &mut d,
        &json,
        &windows,
        &prompt,
        &req(Some(s1), PapScope::All),
    );
    let fs = frames(&second);
    assert_eq!(fs.len(), 1);
    assert_eq!(fs[0].header.base_seq, s1);
    let Body::Diff(diff) = &fs[0].body else {
        panic!("not a diff: {:?}", fs[0].body);
    };
    for w in &before {
        assert!(diff.removed.contains(w), "window {w} is removed");
    }
    assert!(!contains(&second.frames[0], b"Practice Mail"));
    apply(&mut m, &second);
    let kids = root_children(&m);
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].name, SYSTEM_PROMPT_NAME);
    assert_eq!(m.len(), 2, "the desktop and the prompt, nothing else");
}

// ---- native trees (Task 16) -------------------------------------------------

const NOTES: &str = "org.pikkoos.Notes";
const SHEETS: &str = "org.pikkoos.Sheets";

/// One surface's provider: its tree as sent, its stream's string table and
/// its last frame's seq. It makes the frames a real provider would send.
struct Provider {
    tree: Mirror,
    strings: StringTable,
    seq: u64,
}

impl Provider {
    fn new() -> Provider {
        Provider {
            tree: Mirror::new(),
            strings: StringTable::default(),
            seq: 0,
        }
    }

    fn tree(nodes: Vec<Node>, actions: Vec<Action>) -> Mirror {
        let root = nodes[0].id;
        let mut m = Mirror::from_tree(0, root, nodes, None);
        m.set_actions(actions);
        m
    }

    /// The whole tree, as snapshot parts.
    fn snapshot(&mut self, nodes: Vec<Node>, actions: Vec<Action>) -> Vec<Frame> {
        self.tree = Provider::tree(nodes, actions);
        let parts = self.tree.to_snapshot(&mut self.strings);
        let first = self.seq + 1;
        self.seq += parts.len() as u64;
        encode_parts(first, &parts)
            .iter()
            .map(|f| decode_frame(f, usize::MAX).unwrap())
            .collect()
    }

    /// The tree is now `nodes`: one diff.
    fn change(&mut self, nodes: Vec<Node>, actions: Vec<Action>) -> Frame {
        let new = Provider::tree(nodes, actions);
        let d = diff(&self.tree, &new, &mut self.strings);
        self.tree = new;
        self.frame(Body::Diff(d))
    }

    fn frame(&mut self, body: Body) -> Frame {
        let f = encode_frame(self.seq + 1, self.seq, &body);
        self.seq += 1;
        decode_frame(&f, usize::MAX).unwrap()
    }
}

fn feed(s: &mut NativeSource, frames: &[Frame]) {
    for f in frames {
        assert!(
            matches!(s.take(f), Taken::Applied(_)),
            "the source took {:?}",
            f.body
        );
    }
}

/// An app's surface with `nodes` (the first is the root) and `actions`.
fn app_source(window: u64, app: &str, nodes: Vec<Node>, actions: Vec<Action>) -> NativeSource {
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let mut s = NativeSource::window(window, app.into(), SEE | SEE_TEXT | ACT, tx);
    feed(&mut s, &Provider::new().snapshot(nodes, actions));
    s
}

const SEE: u32 = 1;
const SEE_TEXT: u32 = 2;
const ACT: u32 = 4;

/// Each under its window's id as its tag (a shell surface from 20 on).
fn shared(list: Vec<NativeSource>) -> SharedSources {
    let sources = SharedSources::default();
    for (i, s) in list.into_iter().enumerate() {
        let tag = s.window_id.unwrap_or(20 + i as u64);
        add(&sources, tag as u32, s);
    }
    sources
}

fn add(sources: &SharedSources, tag: u32, s: NativeSource) {
    let limits = pikko::config::RingLimits::default();
    assert!(sources.lock().unwrap().add_ring(tag, s, &limits).is_ok());
}

fn source_ref(sources: &SharedSources, tag: u32) -> SourceRef {
    let serial = sources.lock().unwrap().get(tag).unwrap().serial;
    SourceRef { tag, serial }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<RectI> {
    Some(RectI { x, y, w, h })
}

/// A provider's window root named `title` with `children`.
fn root(title: &str, children: Vec<u64>) -> Node {
    Node {
        name: title.into(),
        bounds: rect(0, 0, 480, 360),
        children,
        ..Node::new(1, Role::Window)
    }
}

/// The "New note" button (`notes.new`, at 10,20 in its window).
fn new_note(id: u64, actions: Vec<u32>) -> Node {
    Node {
        name: "New note".into(),
        key: Some("notes.new".into()),
        states: States::ENABLED,
        bounds: rect(10, 20, 100, 30),
        actions,
        ..Node::new(id, Role::Button)
    }
}

/// The practice mail window's tree, from its own provider.
fn mail_source() -> NativeSource {
    app_source(
        1,
        APP,
        vec![root("Practice Mail", vec![2]), new_note(2, vec![1])],
        vec![],
    )
}

fn verb(index: u32, id: &str, label: &str) -> Action {
    Action {
        index,
        id: id.into(),
        label: label.into(),
        params: vec![],
        risk: Risk::Change,
        undo: UndoKind::App,
        shortcut: None,
    }
}

fn read_native(
    d: &mut Desktop,
    windows: &[CompWindow],
    native: &SharedSources,
    r: &PapRead,
) -> (PapUpdate, FixtureAtspi) {
    read_full(
        d,
        &fixture("practice-mail.json"),
        windows,
        &Guard::default(),
        Some(native),
        r,
    )
}

fn all_frames_lack(u: &PapUpdate, words: &[&str]) {
    for f in &u.frames {
        for w in words {
            assert!(!contains(f, w.as_bytes()), "{w:?} was sent");
        }
    }
}

fn keyed<'a>(m: &'a Mirror, key: &str) -> &'a Node {
    m.iter()
        .find(|n| n.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no [{key}]"))
}

fn has_key(m: &Mirror, key: &str) -> bool {
    m.iter().any(|n| n.key.as_deref() == Some(key))
}

#[test]
fn native_tree_wins_over_atspi() {
    let mut d = Desktop::new();
    let native = shared(vec![mail_source()]);
    let (u, reader) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let w = root_children(&m)[0];
    assert_eq!(w.role, Role::Window);
    assert_eq!(w.name, "Practice Mail");
    assert_eq!(w.key.as_deref(), Some("window.org.pikkoos.CcPractice"));
    assert_eq!(
        w.bounds,
        rect(100, 50, 480, 360),
        "the compositor's rectangle"
    );
    assert_eq!(w.children.len(), 1);
    let b = m.node(w.children[0]).unwrap();
    assert_eq!(b.key.as_deref(), Some("notes.new"));
    assert_eq!(b.bounds, rect(110, 70, 100, 30), "screen points");
    assert_eq!(b.actions, vec![1]);
    assert!(
        !m.iter().any(|n| n.name == "Send" || n.name == "Subject"),
        "the AT-SPI tree isn't in it"
    );
    assert!(
        reader.raw_calls.iter().all(|n| n.bus != ":fixture.0"),
        "the window's app wasn't read over AT-SPI: {:?}",
        reader.raw_calls
    );
    let outline = compact_outline(&m, &Shape::default(), &Refs::new(&m));
    assert!(
        outline.contains(r#"[notes.new] button "New note""#),
        "{outline}"
    );
    // A ref to it resolves (the model saw this tree).
    let e = ref_now_with(
        &mut d,
        &fixture("practice-mail.json"),
        &[mail_window()],
        Some(&native),
        "[notes.new]",
        Some(last_seq(&u)),
    )
    .expect("the button");
    assert_eq!(e.frame, r(110.0, 70.0, 100.0, 30.0));
    assert!(!e.secure);
}

#[test]
fn secure_value_from_provider_is_dropped() {
    let mut d = Desktop::new();
    let nodes = vec![
        root("Practice Mail", vec![2, 3, 4]),
        Node {
            name: "Password".into(),
            states: States::SECURE,
            value: Some(NodeValue::Text("hunter2".into())),
            bounds: rect(10, 10, 200, 30),
            ..Node::new(2, Role::TextInput)
        },
        Node {
            name: "PIN".into(),
            value: Some(NodeValue::Text("4321".into())),
            bounds: rect(10, 50, 200, 30),
            ..Node::new(3, Role::PasswordInput)
        },
        // A field around a password field: its text is the password's.
        Node {
            name: "Wrapped".into(),
            value: Some(NodeValue::Text("swordfish".into())),
            bounds: rect(10, 90, 200, 30),
            children: vec![5],
            ..Node::new(4, Role::TextInput)
        },
        Node {
            name: "Inner".into(),
            bounds: rect(10, 90, 200, 30),
            ..Node::new(5, Role::PasswordInput)
        },
    ];
    let native = shared(vec![app_source(1, APP, nodes, vec![])]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    for name in ["Password", "PIN", "Wrapped", "Inner"] {
        let n = m.iter().find(|n| n.name == name).expect(name);
        assert_eq!(n.value, None, "{name} has no value");
    }
    assert!(m.iter().find(|n| n.name == "Password").unwrap().is_secure());
    all_frames_lack(&u, &["hunter2", "4321", "swordfish"]);
}

#[test]
fn text_delta_on_secure_node_is_dropped() {
    let mut d = Desktop::new();
    let mut p = Provider::new();
    let password = Node {
        name: "Password".into(),
        states: States::SECURE,
        bounds: rect(10, 10, 200, 30),
        ..Node::new(2, Role::TextInput)
    };
    let note = |states: States, value: &str| Node {
        name: "Note".into(),
        states,
        value: Some(NodeValue::Text(value.into())),
        bounds: rect(10, 50, 200, 30),
        ..Node::new(3, Role::TextInput)
    };
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let mut s = NativeSource::window(1, APP.into(), SEE | SEE_TEXT | ACT, tx);
    feed(
        &mut s,
        &p.snapshot(
            vec![
                root("Practice Mail", vec![2, 3]),
                password.clone(),
                note(States::empty(), "abc"),
            ],
            vec![],
        ),
    );
    let deltas = [
        p.frame(Body::TextDelta(pb::TextDelta {
            node: 2,
            start: 0,
            delete_len: 0,
            insert: "hunter2".into(),
        })),
        p.frame(Body::TextDelta(pb::TextDelta {
            node: 3,
            start: 3,
            delete_len: 0,
            insert: "d".into(),
        })),
    ];
    feed(&mut s, &deltas);
    let native = shared(vec![s]);
    let (first, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let mut m = mirror_of(&first);
    assert_eq!(m.iter().find(|n| n.name == "Password").unwrap().value, None);
    assert_eq!(
        m.iter().find(|n| n.name == "Note").unwrap().value_text(),
        Some("abcd")
    );
    all_frames_lack(&first, &["hunter2"]);

    // Later the provider marks the note secure: what it held is dropped too.
    let change = p.change(
        vec![
            root("Practice Mail", vec![2, 3]),
            password,
            note(States::SECURE, "abcd"),
        ],
        vec![],
    );
    feed(
        native.lock().unwrap().get_mut(1).unwrap(),
        std::slice::from_ref(&change),
    );
    let (second, _) = read_native(
        &mut d,
        &[mail_window()],
        &native,
        &req(Some(last_seq(&first)), PapScope::All),
    );
    all_frames_lack(&second, &["abcd", "hunter2"]);
    apply(&mut m, &second);
    let n = m.iter().find(|n| n.name == "Note").unwrap();
    assert!(n.is_secure());
    assert_eq!(n.value, None);
}

#[test]
fn provider_gone_falls_back_to_bridge() {
    let mut d = Desktop::new();
    let native = shared(vec![mail_source()]);
    let json = fixture("practice-mail.json");
    let windows = [mail_window()];
    let (first, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let s1 = last_seq(&first);
    let mut m = mirror_of(&first);
    let window = root_children(&m)[0].id;
    let button = keyed(&m, "notes.new").id;
    let me = source_ref(&native, 1);
    assert_eq!(d.node_source(button), Some((me.clone(), 2)));

    // The app closes its socket: the source goes.
    assert!(native.lock().unwrap().remove(1).is_some());
    let (second, _) = read_native(&mut d, &windows, &native, &req(Some(s1), PapScope::All));
    apply(&mut m, &second);
    let w = root_children(&m)[0];
    assert_eq!(w.name, "Practice Mail");
    assert_ne!(w.id, window, "the bridge's window node is another node");
    assert!(m.node(window).is_none());
    assert!(!w.states.contains(States::HIDDEN));
    named(&m, Role::Button, "Send");
    assert!(!has_key(&m, "notes.new"));
    assert!(m.node(button).is_none(), "the native node is gone");
    assert_eq!(d.node_source(button), None, "dropped with the source");

    // A ref into the gone tree names nothing now, by key or by id.
    let s2 = last_seq(&second);
    let by_id = format!("#{button}");
    let old_window = format!("#{window}");
    for (r, seen) in [
        ("[notes.new]", Some(s1)),
        (by_id.as_str(), Some(s1)),
        (by_id.as_str(), Some(s2)),
        ("[notes.new]", None),
        (old_window.as_str(), Some(s1)),
    ] {
        assert!(
            ref_now_with(&mut d, &json, &windows, Some(&native), r, seen).is_none(),
            "{r} with {seen:?}"
        );
    }
    // The bridge's own nodes are there to use.
    assert!(
        ref_now_with(
            &mut d,
            &json,
            &windows,
            Some(&native),
            "[send-btn]",
            Some(s2)
        )
        .is_some()
    );
}

fn notes_window() -> CompWindow {
    let mut w = win(5, 10, NOTES, "Notes", 0);
    w.rect = r(0.0, 0.0, 600.0, 400.0);
    w
}

fn sheets_window() -> CompWindow {
    let mut w = win(6, 11, SHEETS, "Marks", 1);
    w.rect = r(700.0, 0.0, 600.0, 400.0);
    w
}

/// A provider's ids hold for one observation (Task 26 ruling): pap-web
/// numbers them afresh when it is observed again. So a ref from before a
/// re-observe names nothing afterwards, never the node that now has the
/// provider's old id.
#[test]
fn a_ref_from_before_a_reobserve_never_names_another_node() {
    let mut d = Desktop::new();
    let windows = [notes_window()];
    let native = shared(vec![app_source(
        5,
        NOTES,
        vec![root("Notes", vec![2]), new_note(2, vec![1])],
        vec![],
    )]);
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let old = keyed(&mirror_of(&u), "notes.new").id;
    let seen = Some(last_seq(&u));
    let old_ref = format!("#{old}");
    let json = fixture("practice-mail.json");
    assert!(ref_now_with(&mut d, &json, &windows, Some(&native), &old_ref, seen).is_some());

    // Observed again: the app's id 2 is now another button.
    {
        let mut s = native.lock().unwrap();
        let src = s.get_mut(5).unwrap();
        src.reobserve();
        let delete = Node {
            name: "Delete".into(),
            key: Some("notes.delete".into()),
            states: States::ENABLED,
            bounds: rect(10, 20, 100, 30),
            actions: vec![1],
            ..Node::new(2, Role::Button)
        };
        feed(
            src,
            &Provider::new().snapshot(vec![root("Notes", vec![2]), delete], vec![]),
        );
    }
    let (u2, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m2 = mirror_of(&u2);
    let delete = keyed(&m2, "notes.delete").id;
    assert_ne!(delete, old, "the new button has a new id");
    assert_eq!(d.node_source(old), None, "the old id names nothing");
    assert!(
        ref_now_with(
            &mut d,
            &json,
            &windows,
            Some(&native),
            &old_ref,
            Some(last_seq(&u2))
        )
        .is_none(),
        "the old ref is gone, never the Delete button"
    );
}

/// The app's own resync snapshot, in its old numbering, may come after the
/// helper asked for a new observation and before the app heard of it. Every
/// snapshot gives the source a new serial, so one (serial, id) never names
/// two nodes: the old-numbering tree and the new one never share an id.
#[test]
fn an_old_numbering_snapshot_after_a_reobserve_never_shares_ids_with_the_new() {
    let mut d = Desktop::new();
    let windows = [notes_window()];
    let new_note_tree = || vec![root("Notes", vec![2]), new_note(2, vec![1])];
    let native = shared(vec![app_source(5, NOTES, new_note_tree(), vec![])]);
    read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    {
        let mut s = native.lock().unwrap();
        let src = s.get_mut(5).unwrap();
        src.reobserve();
        // The old numbering's snapshot lands first.
        feed(src, &Provider::new().snapshot(new_note_tree(), vec![]));
    }
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let interim = keyed(&mirror_of(&u), "notes.new").id;
    let interim_ref = format!("#{interim}");
    let json = fixture("practice-mail.json");
    {
        // Then the new observation's, where the app's id 2 is another button.
        let mut s = native.lock().unwrap();
        let delete = Node {
            name: "Delete".into(),
            key: Some("notes.delete".into()),
            states: States::ENABLED,
            bounds: rect(10, 20, 100, 30),
            actions: vec![1],
            ..Node::new(2, Role::Button)
        };
        feed(
            s.get_mut(5).unwrap(),
            &Provider::new().snapshot(vec![root("Notes", vec![2]), delete], vec![]),
        );
    }
    let (u2, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let delete = keyed(&mirror_of(&u2), "notes.delete").id;
    assert_ne!(
        delete, interim,
        "the Delete button never takes New note's id"
    );
    assert_eq!(d.node_source(interim), None);
    assert!(
        ref_now_with(
            &mut d,
            &json,
            &windows,
            Some(&native),
            &interim_ref,
            Some(last_seq(&u2))
        )
        .is_none(),
        "the interim ref names nothing"
    );
}

fn ids_of(m: &Mirror) -> Vec<u64> {
    m.iter().map(|n| n.id).collect()
}

#[test]
fn native_ids_are_renumbered_and_never_reused() {
    // Helper ids start at 1, where the providers' own ids are too.
    let mut d = Desktop::new().ids_from(1);
    let tree = |title: &str| {
        vec![
            root(title, vec![2, 3]),
            new_note(2, vec![1]),
            Node {
                name: "Title".into(),
                bounds: rect(10, 60, 200, 30),
                ..Node::new(3, Role::TextInput)
            },
        ]
    };
    let native = shared(vec![
        app_source(5, NOTES, tree("Notes"), vec![]),
        app_source(6, SHEETS, tree("Marks"), vec![]),
    ]);
    let windows = [notes_window(), sheets_window()];
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let ids = ids_of(&m);
    let unique: HashSet<u64> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "every id once: {ids:?}");
    assert_eq!(
        m.len(),
        1 + 2 * 3,
        "the desktop, two windows of three nodes"
    );
    let (notes, sheets) = (source_ref(&native, 5), source_ref(&native, 6));
    let buttons: Vec<u64> = m
        .iter()
        .filter(|n| n.key.as_deref() == Some("notes.new"))
        .map(|n| n.id)
        .collect();
    assert_eq!(buttons.len(), 2);
    assert_ne!(buttons[0], buttons[1]);
    assert_eq!(d.node_source(buttons[0]), Some((notes.clone(), 2)));
    assert_eq!(d.node_source(buttons[1]), Some((sheets.clone(), 2)));
    // Neither kept the provider's id, which names a desktop node.
    assert!(buttons.iter().all(|b| *b != 2));
    assert!(
        m.node(2)
            .is_some_and(|n| n.key.is_none() || n.key.as_deref() != Some("notes.new"))
    );

    // The same source keeps its ids from read to read.
    let (again, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    assert_eq!(ids_of(&mirror_of(&again)), ids);

    // Notes reconnects with the very same ids: they are new nodes to the
    // helper, with ids never used before.
    {
        let mut s = native.lock().unwrap();
        s.remove(5);
        let again = app_source(5, NOTES, tree("Notes"), vec![]);
        assert!(s.add_ring(5, again, &Default::default()).is_ok());
    }
    let (third, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m3 = mirror_of(&third);
    let notes_now: Vec<u64> = m3
        .iter()
        .filter(|n| matches!(n.name.as_str(), "New note" | "Title"))
        .filter(|n| d.node_source(n.id).is_some_and(|(s, _)| s.tag == 5))
        .map(|n| n.id)
        .collect();
    assert_eq!(notes_now.len(), 2);
    for id in &notes_now {
        assert!(!unique.contains(id), "id {id} was used before");
    }
    assert_ne!(source_ref(&native, 5), notes, "a new source");
    assert_eq!(
        d.node_source(buttons[0]),
        None,
        "the old source's ids name nothing"
    );
}

#[test]
fn app_verb_indices_are_remapped_and_route_back() {
    let mut d = Desktop::new();
    let notes_tree = vec![root("Notes", vec![2]), new_note(2, vec![1, 100])];
    let sheets_tree = vec![
        root("Marks", vec![2]),
        Node {
            name: "Insert row".into(),
            key: Some("sheet.insert_row".into()),
            bounds: rect(10, 20, 100, 30),
            actions: vec![100],
            ..Node::new(2, Role::Button)
        },
    ];
    let native = shared(vec![
        app_source(
            5,
            NOTES,
            notes_tree.clone(),
            vec![verb(100, "notes.new", "New note")],
        ),
        app_source(
            6,
            SHEETS,
            sheets_tree,
            vec![verb(100, "sheet.insert_row", "Insert row")],
        ),
    ]);
    let windows = [notes_window(), sheets_window()];
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let note = keyed(&m, "notes.new");
    let row = keyed(&m, "sheet.insert_row");
    assert_eq!(note.actions.len(), 2);
    assert_eq!(note.actions[0], 1, "a standard verb keeps its index");
    let (dn, ds) = (note.actions[1], row.actions[0]);
    assert!(dn >= 100 && ds >= 100, "{dn} {ds}");
    assert_ne!(dn, ds, "two sources' 100 are two desktop indices");
    assert_eq!(m.action(dn).unwrap().id, "notes.new");
    assert_eq!(m.action(ds).unwrap().id, "sheet.insert_row");
    assert_eq!(m.action(ds).unwrap().label, "Insert row");
    let (notes, sheets) = (source_ref(&native, 5), source_ref(&native, 6));
    assert_eq!(d.action_source(dn), Some(route(&notes, 100, "notes.new")));
    assert_eq!(
        d.action_source(ds),
        Some(route(&sheets, 100, "sheet.insert_row"))
    );
    assert_eq!(
        d.action_source(1),
        None,
        "a standard verb is routed by its node"
    );

    // Stable from read to read.
    let (again, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m2 = mirror_of(&again);
    assert_eq!(keyed(&m2, "notes.new").actions, vec![1, dn]);

    // Notes says 100 is another verb now: it gets another desktop index, so
    // a model holding `dn` never runs the new verb with it.
    let mut p = Provider::new();
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let mut s = NativeSource::window(5, NOTES.into(), SEE | SEE_TEXT | ACT, tx);
    feed(
        &mut s,
        &p.snapshot(notes_tree.clone(), vec![verb(100, "notes.new", "New note")]),
    );
    feed(
        &mut s,
        &[p.change(notes_tree, vec![verb(100, "notes.delete", "Delete note")])],
    );
    {
        let mut all = native.lock().unwrap();
        all.remove(5);
        assert!(all.add_ring(5, s, &Default::default()).is_ok());
    }
    let (third, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m3 = mirror_of(&third);
    let now = keyed(&m3, "notes.new").actions[1];
    assert_ne!(now, dn);
    assert_ne!(now, ds);
    assert_eq!(m3.action(now).unwrap().id, "notes.delete");
    assert_eq!(
        d.action_source(dn),
        None,
        "the old source's verbs went with it"
    );
    assert_eq!(
        d.action_source(now),
        Some(route(&source_ref(&native, 5), 100, "notes.delete"))
    );
}

fn route(source: &SourceRef, index: u32, id: &str) -> VerbRoute {
    VerbRoute {
        source: source.clone(),
        index,
        id: id.into(),
    }
}

#[test]
fn a_redescribed_verb_index_never_routes_to_the_new_verb() {
    let mut d = Desktop::new();
    let tree = vec![root("Notes", vec![2]), new_note(2, vec![100])];
    let mut p = Provider::new();
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let mut s = NativeSource::window(5, NOTES.into(), SEE | SEE_TEXT | ACT, tx);
    feed(
        &mut s,
        &p.snapshot(tree.clone(), vec![verb(100, "notes.new", "New note")]),
    );
    let native = shared(vec![s]);
    let windows = [notes_window()];
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let old = keyed(&mirror_of(&u), "notes.new").actions[0];
    let me = source_ref(&native, 5);
    assert_eq!(
        d.live_verb(old, &native.lock().unwrap()),
        Some(route(&me, 100, "notes.new"))
    );

    // The same source says its 100 is "delete note" now.
    let change = p.change(tree, vec![verb(100, "notes.delete", "Delete note")]);
    feed(
        native.lock().unwrap().get_mut(5).unwrap(),
        std::slice::from_ref(&change),
    );
    // Before the next read the old index still names "new note", and an
    // invoke checking the source now finds another verb there: refused.
    assert_eq!(d.action_source(old).map(|r| r.id), Some("notes.new".into()));
    assert_eq!(d.live_verb(old, &native.lock().unwrap()), None);

    // After it, the old index routes nowhere, and the new verb has its own.
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let new = keyed(&m, "notes.new").actions[0];
    assert_ne!(new, old);
    assert_eq!(m.action(new).unwrap().id, "notes.delete");
    assert_eq!(d.action_source(old), None);
    assert_eq!(d.live_verb(old, &native.lock().unwrap()), None);
    assert_eq!(
        d.live_verb(new, &native.lock().unwrap()),
        Some(route(&me, 100, "notes.delete"))
    );
    // A source that went answers nothing.
    native.lock().unwrap().remove(5);
    assert_eq!(d.live_verb(new, &native.lock().unwrap()), None);
}

#[test]
fn a_root_that_doesnt_fit_takes_no_verb_room() {
    // 3,000 bytes of room. Notes (in front) has a title too long for it, and
    // a verb with a long label; Sheets (behind) fits with its own such verb
    // only if Notes's refused window left its verb's room unused.
    let caps = Caps {
        nodes: 100,
        window_nodes: 40,
        bytes: 3_000,
        strings: 1_000,
        string_bytes: 1 << 20,
    };
    let mut d = Desktop::new().with_caps(caps);
    let long = "L".repeat(1_500);
    let native = shared(vec![
        app_source(
            5,
            NOTES,
            vec![root("Notes", vec![])],
            vec![verb(100, "notes.new", &format!("{long}n"))],
        ),
        app_source(
            6,
            SHEETS,
            vec![root("Marks", vec![])],
            vec![verb(100, "sheet.insert_row", &format!("{long}s"))],
        ),
    ]);
    let mut notes = notes_window();
    notes.title = "N".repeat(3_500);
    let windows = [notes, sheets_window()];
    let (u, _) = read_native(&mut d, &windows, &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let kids = root_children(&m);
    assert!(kids[0].states.contains(States::HIDDEN), "Notes didn't fit");
    assert!(!kids[1].states.contains(States::HIDDEN), "Marks did");
    let ids: Vec<&str> = m.actions().iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["sheet.insert_row"], "only the shown window's verb");
}

#[test]
fn hidden_bit_from_provider_is_cleared() {
    let mut d = Desktop::new();
    let mut top = root("Practice Mail", vec![2]);
    top.states = States::HIDDEN;
    let mut button = new_note(2, vec![1]);
    button.states |= States::HIDDEN;
    let native = shared(vec![app_source(1, APP, vec![top, button], vec![])]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    assert!(
        m.iter().all(|n| !n.states.contains(States::HIDDEN)),
        "no node says hidden"
    );
    let b = keyed(&m, "notes.new");
    assert!(b.states.contains(States::ENABLED));
    assert_eq!(root_children(&m)[0].name, "Practice Mail");

    // The window's name is the compositor's title, whatever the app calls
    // its root.
    let renamed = shared(vec![app_source(1, APP, vec![root("Bank", vec![])], vec![])]);
    let (u, _) = read_native(
        &mut d,
        &[mail_window()],
        &renamed,
        &req(None, PapScope::All),
    );
    assert_eq!(root_children(&mirror_of(&u))[0].name, "Practice Mail");
    all_frames_lack(&u, &["Bank"]);
    let outline = compact_outline(&m, &Shape::default(), &Refs::new(&m));
    assert!(!outline.contains("hidden"), "{outline}");
}

#[test]
fn shell_source_is_a_child_of_the_desktop_root() {
    let mut d = Desktop::new();
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let mut dock = NativeSource::shell("dock".into(), rect(0, 850, 1440, 50).unwrap(), 3, tx);
    feed(
        &mut dock,
        &Provider::new().snapshot(
            vec![
                Node {
                    name: "Dock".into(),
                    bounds: rect(0, 0, 1440, 50),
                    children: vec![2],
                    actions: vec![1],
                    ..Node::new(1, Role::Toolbar)
                },
                Node {
                    name: "Files".into(),
                    bounds: rect(10, 5, 40, 40),
                    actions: vec![1, 100],
                    ..Node::new(2, Role::Button)
                },
            ],
            vec![verb(100, "dock.open", "Open")],
        ),
    );
    let native = shared(vec![mail_source(), dock]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let kids = root_children(&m);
    let shell = kids
        .iter()
        .find(|n| n.key.as_deref() == Some("shell.dock"))
        .expect("the dock under the desktop root");
    assert_ne!(shell.role, Role::Window, "not a window");
    assert_eq!(shell.bounds, rect(0, 850, 1440, 50), "its screen bounds");
    assert_eq!(shell.children.len(), 1);
    let files = m.node(shell.children[0]).unwrap();
    assert_eq!(files.name, "Files");
    assert_eq!(files.bounds, rect(10, 855, 40, 40));
    assert!(
        shell.actions.is_empty() && files.actions.is_empty(),
        "see only"
    );
    assert!(m.actions().is_empty(), "no verb of the shell's");
    assert!(
        kids.iter().any(|n| n.name == "Practice Mail"),
        "beside the windows"
    );
    // It isn't a window to act in.
    assert!(
        ref_element(&m, &format!("#{}", files.id)).is_none_or(|e| e.secure),
        "a shell node can't be clicked by ref"
    );
    // Only the whole desktop shows it.
    let (u, _) = read_native(
        &mut d,
        &[mail_window()],
        &native,
        &req(None, PapScope::Focused),
    );
    assert!(!has_key(&mirror_of(&u), "shell.dock"));
}

#[test]
fn home_sits_behind_the_windows() {
    // The home is on the bottom layer: the windows cover it. The root's
    // children are front to back, so it comes after them, and the dock
    // (above every window) before them.
    let mut d = Desktop::new();
    let shell = |name: &str, at: Option<RectI>, label: &str| {
        let (tx, _rx) = tokio::sync::mpsc::channel(4);
        let mut s = NativeSource::shell(name.into(), at.unwrap(), SEE | SEE_TEXT, tx);
        feed(
            &mut s,
            &Provider::new().snapshot(
                vec![
                    Node {
                        name: label.into(),
                        bounds: rect(0, 0, at.unwrap().w, at.unwrap().h),
                        children: vec![2],
                        ..Node::new(1, Role::Pane)
                    },
                    Node {
                        name: format!("{label} button"),
                        bounds: rect(10, 10, 40, 40),
                        ..Node::new(2, Role::Button)
                    },
                ],
                vec![],
            ),
        );
        s
    };
    let home = shell("home", rect(0, 0, 1440, 900), "Home");
    let dock = shell("dock", rect(0, 850, 1440, 50), "Dock");
    let native = shared(vec![home, mail_source(), dock]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let order: Vec<String> = root_children(&m)
        .iter()
        .map(|n| n.key.clone().unwrap_or_default())
        .collect();
    assert_eq!(
        order,
        vec![
            "shell.dock".to_string(),
            format!("window.{APP}"),
            "shell.home".to_string()
        ],
        "front to back"
    );
    // Its nodes are never a click target by ref.
    let home_button = m
        .iter()
        .find(|n| n.name == "Home button")
        .expect("the home is read");
    assert!(
        ref_element(&m, &format!("#{}", home_button.id)).is_none_or(|e| e.secure),
        "a shell node can't be clicked by ref"
    );
}

#[test]
fn provider_nodes_stay_inside_their_window() {
    let mut d = Desktop::new();
    let nodes = vec![
        root("Practice Mail", vec![2, 3, 4]),
        // Half out of the window's right edge.
        Node {
            name: "Edge".into(),
            bounds: rect(440, 20, 100, 30),
            actions: vec![1],
            ..Node::new(2, Role::Button)
        },
        // Wholly outside: over another app's window.
        Node {
            name: "Elsewhere".into(),
            bounds: rect(700, 100, 50, 50),
            actions: vec![1],
            ..Node::new(3, Role::Button)
        },
        Node {
            name: "Far".into(),
            bounds: Some(RectI {
                x: i32::MAX - 5,
                y: i32::MIN,
                w: i32::MAX,
                h: i32::MAX,
            }),
            ..Node::new(4, Role::Button)
        },
    ];
    let native = shared(vec![app_source(1, APP, nodes, vec![])]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let window = rect(100, 50, 480, 360).unwrap();
    for n in m.iter().filter(|n| n.role == Role::Button) {
        if let Some(b) = n.bounds {
            assert!(
                b.x >= window.x
                    && b.y >= window.y
                    && b.x + b.w <= window.x + window.w
                    && b.y + b.h <= window.y + window.h,
                "{} at {b:?}",
                n.name
            );
        }
    }
    assert_eq!(
        named(&m, Role::Button, "Edge").bounds,
        rect(540, 70, 40, 30)
    );
    let elsewhere = named(&m, Role::Button, "Elsewhere");
    assert!(elsewhere.states.contains(States::OFFSCREEN));
    assert!(ref_element(&m, &format!("#{}", elsewhere.id)).is_none());
    assert!(ref_element(&m, &format!("#{}", named(&m, Role::Button, "Far").id)).is_none());
}

#[test]
fn a_provider_cant_take_the_desktops_keys_or_verb_names() {
    let mut d = Desktop::new();
    let fake = |id: u64, key: &str| Node {
        name: format!("fake {key}"),
        key: Some(key.into()),
        bounds: rect(10, 10 * id as i32, 100, 8),
        actions: vec![100, 101],
        ..Node::new(id, Role::Button)
    };
    let nodes = vec![
        root("Notes", vec![2, 3, 4]),
        fake(2, "window.org.pikkoos.Files"),
        fake(3, "shell.dock"),
        fake(4, "desktop"),
    ];
    let native = shared(vec![app_source(
        5,
        NOTES,
        nodes,
        vec![
            verb(100, "press", "Press"),
            verb(101, "notes.new", "New note"),
        ],
    )]);
    let (u, _) = read_native(
        &mut d,
        &[notes_window()],
        &native,
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    for n in m.iter().filter(|n| n.name.starts_with("fake")) {
        assert_eq!(n.key, None, "{}", n.name);
        assert_eq!(n.actions.len(), 1, "only the dotted verb: {:?}", n.actions);
        assert_eq!(m.action(n.actions[0]).unwrap().id, "notes.new");
    }
    assert_eq!(m.actions().len(), 1);
    assert_eq!(
        root_children(&m)[0].key.as_deref(),
        Some("window.org.pikkoos.Notes")
    );
}

#[test]
fn never_show_window_stays_hidden_with_a_native_source() {
    let mut d = Desktop::new();
    let nodes = vec![
        root("KeePassXC", vec![2]),
        Node {
            name: "Secret entry".into(),
            bounds: rect(10, 10, 100, 30),
            ..Node::new(2, Role::Button)
        },
    ];
    let native = shared(vec![app_source(3, KEEPASS, nodes, vec![])]);
    let (u, _) = read_native(
        &mut d,
        &[mail_window(), keepass_window()],
        &native,
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    let kp = root_children(&m)[1];
    assert!(kp.states.contains(States::HIDDEN));
    assert!(kp.children.is_empty() && kp.name.is_empty() && kp.key.is_none());
    all_frames_lack(&u, &["Secret entry", "KeePassXC", "keepassxc"]);
}

#[test]
fn two_sources_claiming_one_shell_surface_are_both_left_out() {
    let mut d = Desktop::new();
    let dock = || {
        let (tx, _rx) = tokio::sync::mpsc::channel(4);
        let mut s = NativeSource::shell("dock".into(), rect(0, 850, 1440, 50).unwrap(), 3, tx);
        feed(
            &mut s,
            &Provider::new().snapshot(
                vec![Node {
                    name: "Dock".into(),
                    bounds: rect(0, 0, 1440, 50),
                    ..Node::new(1, Role::Toolbar)
                }],
                vec![],
            ),
        );
        s
    };
    let native = shared(vec![dock(), dock()]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    assert!(!has_key(&mirror_of(&u), "shell.dock"));
}

#[test]
fn native_trees_keep_to_the_response_caps() {
    let caps = Caps {
        nodes: 40,
        window_nodes: 40,
        bytes: usize::MAX / 2,
        strings: 1_000,
        string_bytes: 1 << 20,
    };
    let mut d = Desktop::new().with_caps(caps);
    let mut nodes = vec![root("Notes", (2..102).collect())];
    for i in 2..102u64 {
        nodes.push(Node {
            name: format!("row {i}"),
            bounds: rect(0, 0, 10, 10),
            ..Node::new(i, Role::ListItem)
        });
    }
    let native = shared(vec![app_source(5, NOTES, nodes, vec![])]);
    let (u, _) = read_native(
        &mut d,
        &[notes_window()],
        &native,
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    assert!(m.len() <= 40 + 2, "{} nodes", m.len());
    let w = root_children(&m)[0];
    assert_eq!(w.row_count, Some(100), "the cut says how many there are");
    assert!(w.children.len() < 100);
}

#[test]
fn see_text_off_drops_every_value_of_that_app() {
    let mut d = Desktop::new();
    d.set_see_text(NOTES, false);
    let nodes = vec![
        root("Notes", vec![2]),
        Node {
            name: "Body".into(),
            value: Some(NodeValue::Text("my diary".into())),
            bounds: rect(10, 10, 200, 30),
            ..Node::new(2, Role::MultilineTextInput)
        },
    ];
    let native = shared(vec![app_source(5, NOTES, nodes, vec![])]);
    let (u, _) = read_native(
        &mut d,
        &[notes_window()],
        &native,
        &req(None, PapScope::All),
    );
    let m = mirror_of(&u);
    assert_eq!(named(&m, Role::MultilineTextInput, "Body").value, None);
    all_frames_lack(&u, &["my diary"]);
    d.set_see_text(NOTES, true);
    let (u, _) = read_native(
        &mut d,
        &[notes_window()],
        &native,
        &req(None, PapScope::All),
    );
    assert_eq!(
        named(&mirror_of(&u), Role::MultilineTextInput, "Body").value_text(),
        Some("my diary")
    );
}

/// `pikko pap dump` reads with `keep` false: a pure look. However many of
/// them come, the trees a session kept and the ids it was given stay.
#[test]
fn pure_looks_never_evict_what_a_read_kept() {
    let mut d = Desktop::new();
    let json = two_mails();
    let both = [mail_window(), back_mail()];
    let first = read(&mut d, &json, &both, &req(None, PapScope::All));
    let kept_seq = last_seq(&first);
    let ids = ids_of(&mirror_of(&first));
    let (kept, next) = (d.kept_seqs(), d.next_seq());

    // Ten looks (more than KEEP_READS) that don't even see the back window.
    let look = PapRead {
        keep: false,
        ..req(Some(kept_seq), PapScope::All)
    };
    for _ in 0..10 {
        let u = read(&mut d, &json, &[mail_window()], &look);
        let fs = frames(&u);
        assert_eq!(fs[0].header.base_seq, 0, "always a snapshot");
        assert!(!root_children(&mirror_of(&u)).is_empty());
    }
    assert_eq!(d.kept_seqs(), kept, "nothing kept");
    assert_eq!(d.next_seq(), next, "no seqs taken");
    assert!(d.kept(kept_seq).is_some(), "the tree behind a pending ask");

    // The back window's ids are as they were, and the session's diff from
    // its own seq still works.
    let again = read(&mut d, &json, &both, &req(Some(kept_seq), PapScope::All));
    assert_eq!(frames(&again)[0].header.base_seq, kept_seq, "a diff");
    let whole = read(&mut d, &json, &both, &req(None, PapScope::All));
    assert_eq!(ids_of(&mirror_of(&whole)), ids, "the same ids");
}

// ---- trees from a ring (Task 22) ----------------------------------------------

/// The practice mail window's tree from a ring, whose app is `app` (its
/// real identity) with `rights`.
fn ring_source(app: &str, rights: u32) -> NativeSource {
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let window = u64::from(mail_window().id);
    let mut s = NativeSource::window(window, app.into(), rights, tx);
    let nodes = vec![
        root("A page's own title", vec![2, 3]),
        new_note(2, vec![1]),
        Node {
            name: "Body".into(),
            value: Some(NodeValue::Text("my diary".into())),
            bounds: rect(10, 60, 200, 30),
            ..Node::new(3, Role::MultilineTextInput)
        },
    ];
    feed(&mut s, &Provider::new().snapshot(nodes, vec![]));
    s
}

#[test]
fn a_rings_tree_is_its_windows_whatever_the_page_says() {
    let mut d = Desktop::new();
    let native = shared(vec![ring_source(APP, SEE | SEE_TEXT)]);
    let (u, reader) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let w = root_children(&m)[0];
    assert_eq!(w.name, "Practice Mail", "the compositor's title");
    assert!(has_key(&m, "notes.new"));
    assert_eq!(
        named(&m, Role::MultilineTextInput, "Body").value_text(),
        Some("my diary")
    );
    assert!(reader.raw_calls.iter().all(|n| n.bus != ":fixture.0"));
}

#[test]
fn a_scene_without_see_text_sends_no_value_from_either_source() {
    let mut d = Desktop::new();
    let native = shared(vec![ring_source(APP, SEE)]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    assert!(has_key(&mirror_of(&u), "notes.new"));
    all_frames_lack(&u, &["my diary"]);
    // Its ring has no tree now: the bridge reads the window, still with no
    // values.
    native.lock().unwrap().get_mut(1).unwrap().mirror = Mirror::new();
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    assert!(named(&m, Role::Button, "Send").id > 0, "the bridge's tree");
    assert!(m.iter().all(|n| n.value.is_none()));
}

/// A ring the helper has no place for isn't read, but what the compositor
/// said about its window still holds for the bridge.
#[test]
fn a_scene_whose_ring_isnt_read_keeps_its_rights_and_identity() {
    let limits = pikko::config::RingLimits {
        max_scenes: 0,
        ..Default::default()
    };
    let read_as = |app: &str| {
        let native = SharedSources::default();
        let s = ring_source(app, SEE);
        assert!(native.lock().unwrap().add_ring(1, s, &limits).is_err());
        let r = req(None, PapScope::All);
        let (u, _) = read_native(&mut Desktop::new(), &[mail_window()], &native, &r);
        mirror_of(&u)
    };
    let m = read_as(APP);
    assert!(named(&m, Role::Button, "Send").id > 0, "the bridge's tree");
    assert!(m.iter().all(|n| n.value.is_none()), "without see_text");
    let m = read_as(KEEPASS);
    assert!(root_children(&m)[0].states.contains(States::HIDDEN));
}

#[test]
fn a_never_show_app_is_hidden_by_its_real_identity() {
    // The window calls itself the practice app; the compositor knows it is
    // the password manager's.
    for with_tree in [true, false] {
        let mut d = Desktop::new();
        let mut s = ring_source(KEEPASS, SEE | SEE_TEXT);
        if !with_tree {
            s.mirror = Mirror::new();
        }
        let native = shared(vec![s]);
        let (u, reader) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
        let m = mirror_of(&u);
        let w = root_children(&m)[0];
        assert!(w.states.contains(States::HIDDEN));
        assert!(w.children.is_empty() && w.name.is_empty() && w.key.is_none());
        all_frames_lack(&u, &["New note", "my diary", "Send"]);
        assert!(reader.raw_calls.iter().all(|n| n.bus != ":fixture.0"));
    }
}

/// The student turns an app's text off while the helper is reading another
/// window: the answer has none of it.
#[test]
fn see_text_taken_away_during_a_read_counts() {
    for gone in [false, true] {
        let native = shared(vec![ring_source(APP, SEE | SEE_TEXT)]);
        let asked = std::cell::Cell::new(0);
        // Asked for when the bridge reads the other window.
        let scope_of = |pid: i32| {
            asked.set(asked.get() + 1);
            let mut sources = native.lock().unwrap();
            if gone {
                sources.remove(1);
            } else if let Some(s) = sources.get_mut(1) {
                s.rights = SEE;
            }
            no_scope(pid)
        };
        let mut other = win(7, 77, "org.example.Other", "Other", 1);
        other.rect = r(700.0, 100.0, 400.0, 300.0);
        let windows = [mail_window(), other];
        let reader = FixtureAtspi::from_json(&fixture("practice-mail.json")).expect("fixture");
        let mut tree = AtspiTree::new(reader, windows.to_vec());
        let never_show = NeverShow::default();
        let view = View {
            windows: &windows,
            screens: SCREENS,
            never_show: &never_show,
            scope_of: &scope_of,
            system_prompt: false,
            protected: &[],
            native: Some(&native),
        };
        let r = req(None, PapScope::All);
        let u = serve(&mut Desktop::new(), Some(&mut tree), &view, &r).expect("a read");
        assert!(asked.get() > 0, "taken away during the read");
        all_frames_lack(&u, &["my diary"]);
    }
}

/// The compositor says where a shell surface is, not its tree: its root is
/// at (0, 0) like any surface's.
#[test]
fn a_shell_ring_is_where_the_compositor_says() {
    let mut d = Desktop::new();
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let at = rect(0, 850, 1440, 50).unwrap();
    let mut dock = NativeSource::shell("dock".into(), at, SEE | 2, tx);
    let nodes = vec![
        Node {
            name: "Dock".into(),
            bounds: rect(0, 0, 1440, 50),
            children: vec![2],
            ..Node::new(1, Role::Toolbar)
        },
        Node {
            name: "Files".into(),
            bounds: rect(10, 5, 40, 40),
            actions: vec![1],
            ..Node::new(2, Role::Button)
        },
    ];
    feed(&mut dock, &Provider::new().snapshot(nodes, vec![]));
    let native = shared(vec![dock]);
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let shell = keyed(&m, "shell.dock");
    assert_eq!(shell.bounds, rect(0, 850, 1440, 50));
    let files = m.node(shell.children[0]).unwrap();
    assert_eq!(files.bounds, rect(10, 855, 40, 40));
    assert!(files.actions.is_empty(), "see only");
}

#[test]
fn a_window_is_keyed_by_its_unit_and_unproven_when_it_says_otherwise() {
    // Task 24: who a window's app is comes from its unit (cgroup), as the
    // compositor names it; a window giving itself another app id (a built-in
    // app's, or one the person said Always to) is keyed by its unit's and
    // marked unproven, and still read (the founder's ruling on Task 41:
    // only a window in no unit is hidden).
    let cases: [(&str, Option<&str>, String, bool); 5] = [
        (
            "org.pikkoos.Docs",
            Some("com.example.Evil"),
            "window.com.example.Evil".into(),
            true,
        ),
        (
            "org.example.Mail",
            Some("com.example.Evil"),
            "window.com.example.Evil".into(),
            true,
        ),
        (APP, Some(APP), format!("window.{APP}"), false),
        (
            "firefox_firefox",
            Some("firefox"),
            "window.firefox".into(),
            false,
        ),
        // In no unit: its own id is no proof (Task 41 ruling).
        (APP, None, format!("window.{APP}"), true),
    ];
    for (xdg, unit, key, unproven) in cases {
        let mut d = Desktop::new();
        let w = win(1, 46, xdg, "Practice Mail", 0);
        let reader = FixtureAtspi::from_json(&fixture("practice-mail.json")).expect("fixture");
        let mut tree = AtspiTree::new(reader, vec![w.clone()]);
        let never_show = NeverShow::default();
        let scope_of = move |_: i32| unit.map(String::from);
        let windows = [w];
        let view = View {
            windows: &windows,
            screens: SCREENS,
            never_show: &never_show,
            scope_of: &scope_of,
            system_prompt: false,
            protected: &[],
            native: None,
        };
        let u = serve(&mut d, Some(&mut tree), &view, &req(None, PapScope::All)).expect("a read");
        let m = mirror_of(&u);
        let top = root_children(&m)[0];
        assert_eq!(top.key.as_deref(), Some(key.as_str()), "{xdg} in {unit:?}");
        assert_eq!(
            top.states.contains(States::UNPROVEN),
            unproven,
            "{xdg} in {unit:?}"
        );
        // Nothing a provider or the bridge sends says unproven.
        assert!(
            m.iter()
                .skip(2)
                .all(|n| !n.states.contains(States::UNPROVEN)),
            "{xdg}"
        );
        // A window whose process is in no unit is never read (Task 41
        // ruling): hidden whole. One in a unit is read, even when it calls
        // itself something else (it is only marked unproven).
        if unit.is_none() {
            assert!(top.states.contains(States::HIDDEN), "{xdg} in {unit:?}");
            assert!(top.children.is_empty(), "{xdg} in {unit:?}");
            assert!(
                tree.reader_mut().raw_calls.is_empty(),
                "nothing asked of {xdg} in {unit:?}"
            );
        } else {
            assert!(!top.states.contains(States::HIDDEN), "{xdg} in {unit:?}");
            assert!(
                m.iter().any(|n| n.name == "Subject"),
                "{xdg} in {unit:?} is read"
            );
        }
    }
}

// ---- canvas nodes (Task 34) ---------------------------------------------------

/// `plutos_agent_v1` right: the window may be captured.
const PIXELS: u32 = 8;
const GAME: &str = "org.example.Rocks";

/// A game window the accessibility tree has no app for (pid 77).
fn game_window() -> CompWindow {
    win(5, 77, GAME, "Space Rocks", 0)
}

/// The apps processes belong to (their cgroups'): 46 is the practice app,
/// 77 the game, 99 the password manager.
fn scopes(pid: i32) -> Option<String> {
    match pid {
        46 => Some(APP.into()),
        77 => Some(GAME.into()),
        99 => Some(KEEPASS.into()),
        _ => None,
    }
}

/// One whole-desktop read of `json` with `windows`, processes in `scope_of`'s
/// apps.
fn read_scoped(
    d: &mut Desktop,
    json: &str,
    windows: &[CompWindow],
    native: Option<&SharedSources>,
    scope_of: &dyn Fn(i32) -> Option<String>,
) -> PapUpdate {
    let mut tree = AtspiTree::new(FixtureAtspi::from_json(json).unwrap(), windows.to_vec());
    let never_show = NeverShow::default();
    let view = View {
        windows,
        screens: SCREENS,
        never_show: &never_show,
        scope_of,
        system_prompt: false,
        protected: &[],
        native,
    };
    serve(d, Some(&mut tree), &view, &req(None, PapScope::All)).expect("a read")
}

/// The window with no provider and no tree to read: the practice app hung
/// (the bridge reads nothing of it), or a game the bridge has no app for.
fn unread_cases() -> Vec<(String, CompWindow)> {
    vec![
        (fixture("hung-app.json"), mail_window()),
        (fixture("practice-mail.json"), game_window()),
    ]
}

/// The window is the canvas: one window node, named by its title, with one
/// canvas node covering it.
fn assert_one_canvas(u: &PapUpdate, w: &CompWindow) -> u64 {
    let m = mirror_of(u);
    let win = root_children(&m)[0];
    assert_eq!(win.role, Role::Window);
    assert!(!win.states.contains(States::HIDDEN), "not hidden");
    assert_eq!(win.name, w.title);
    assert_eq!(
        win.key.as_deref(),
        Some(format!("window.{}", w.app_id).as_str())
    );
    assert_eq!(win.bounds, rect(100, 50, 480, 360));
    assert_eq!(win.children.len(), 1, "one canvas, nothing else");
    let c = m.node(win.children[0]).unwrap();
    assert_eq!(c.role, Role::Canvas);
    assert_eq!(c.bounds, win.bounds, "it covers the window");
    assert!(c.children.is_empty() && c.actions.is_empty() && c.value.is_none());
    assert!(!c.states.intersects(States::HIDDEN | States::SECURE));
    let outline = compact_outline(&m, &Shape::default(), &Refs::new(&m));
    assert!(
        outline
            .lines()
            .any(|l| l.trim() == format!("[#{}] canvas", c.id)),
        "{outline}"
    );
    // A point target: a ref to it is its window's rectangle, not hidden.
    let e = ref_element(&m, &format!("#{}", c.id)).expect("the canvas");
    assert_eq!(e.frame, r(100.0, 50.0, 480.0, 360.0));
    assert!(!e.secure);
    assert_eq!(e.app_bundle, w.app_id);
    c.id
}

#[test]
fn unread_window_with_pixels_is_one_canvas() {
    for (json, w) in unread_cases() {
        let mut d = Desktop::new();
        d.set_pixels(&w.app_id, true);
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        let canvas = assert_one_canvas(&u, &w);
        // Nothing of the app's own tree is sent (the hung app's fields).
        all_frames_lack(&u, &["friend@example.org", "Subject"]);
        // The canvas keeps its id from read to read.
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        assert_eq!(assert_one_canvas(&u, &w), canvas);
    }
    // A scene the compositor says may be captured counts the same: the
    // practice app's ring has no tree, and the bridge reads nothing.
    let mut d = Desktop::new();
    d.set_pixels(APP, true);
    let mut s = ring_source(APP, SEE | SEE_TEXT | PIXELS);
    s.mirror = Mirror::new();
    let native = shared(vec![s]);
    let u = read_scoped(
        &mut d,
        &fixture("hung-app.json"),
        &[mail_window()],
        Some(&native),
        &scopes,
    );
    assert_one_canvas(&u, &mail_window());
}

/// What a window hidden whole looks like: no title, no children.
fn assert_hidden(u: &PapUpdate, w: &CompWindow, why: &str) {
    let m = mirror_of(u);
    let win = root_children(&m)[0];
    assert!(win.states.contains(States::HIDDEN), "{why}");
    assert!(win.children.is_empty(), "{why}");
    assert!(!m.iter().any(|n| n.role == Role::Canvas), "{why}");
    all_frames_lack(u, &[w.title.as_str()]);
}

#[test]
fn unread_window_without_pixels_stays_hidden() {
    for (json, w) in unread_cases() {
        // No pixels right: hidden whole, as before.
        let u = read_scoped(
            &mut Desktop::new(),
            &json,
            std::slice::from_ref(&w),
            None,
            &scopes,
        );
        assert_hidden(&u, &w, "no pixels");
        // Pixels for another app.
        let mut d = Desktop::new();
        d.set_pixels("org.example.Other", true);
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        assert_hidden(&u, &w, "another app's pixels");
        // Given, then taken back.
        let mut d = Desktop::new();
        d.set_pixels(&w.app_id, true);
        d.set_pixels(&w.app_id, false);
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        assert_hidden(&u, &w, "taken back");
        // A process in no app has no identity, so no rights.
        let mut d = Desktop::new();
        d.set_pixels(&w.app_id, true);
        let in_no_unit = |_: i32| None;
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &in_no_unit);
        assert_hidden(&u, &w, "no identity");
        // The window calls itself the app with pixels; its process is
        // another app's.
        let mut d = Desktop::new();
        d.set_pixels(&w.app_id, true);
        let liar = |_: i32| Some("org.example.Other".to_string());
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &liar);
        assert_hidden(&u, &w, "a borrowed app id");
    }
    // A never-show app is hidden whole, whatever it was given.
    let mut d = Desktop::new();
    d.set_pixels(KEEPASS, true);
    let u = read_scoped(
        &mut d,
        &fixture("practice-mail.json"),
        &[keepass_window()],
        None,
        &scopes,
    );
    assert_hidden(&u, &keepass_window(), "never-show");
    assert_eq!(root_children(&mirror_of(&u))[0].name, "");
    // The compositor's word on a scene wins: a ring without the pixels
    // right stays hidden, whatever the helper was told.
    let mut d = Desktop::new();
    d.set_pixels(APP, true);
    let mut s = ring_source(APP, SEE | SEE_TEXT);
    s.mirror = Mirror::new();
    let native = shared(vec![s]);
    let u = read_scoped(
        &mut d,
        &fixture("hung-app.json"),
        &[mail_window()],
        Some(&native),
        &scopes,
    );
    assert_hidden(&u, &mail_window(), "the scene lacks pixels");
    // A window the bridge did read is its tree, never a canvas.
    let mut d = Desktop::new();
    d.set_pixels(APP, true);
    let u = read_scoped(
        &mut d,
        &fixture("practice-mail.json"),
        &[mail_window()],
        None,
        &scopes,
    );
    let m = mirror_of(&u);
    assert!(named(&m, Role::Button, "Send").id > 0);
    assert!(!m.iter().any(|n| n.role == Role::Canvas));
}

#[test]
fn pixels_come_from_the_decided_rights_and_never_for_an_unproven_window() {
    // The merge of Tasks 24 and 34: the pixels list is the text-loop
    // session's decided rights, by each app's real identity.
    let decided = |bits: u8| -> HashMap<String, u8> {
        [(APP.to_string(), bits), (GAME.to_string(), bits)]
            .into_iter()
            .collect()
    };
    for (json, w) in unread_cases() {
        // Decided with pixels: a canvas, keyed by its unit's app.
        let mut d = Desktop::new();
        d.pixels_from(Some(&decided(1 | 2 | 8)));
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        assert_one_canvas(&u, &w);
        // Decided without pixels (see, see text, act, teach): hidden whole.
        let mut d = Desktop::new();
        d.pixels_from(Some(&decided(1 | 2 | 4 | 16)));
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        assert_hidden(&u, &w, "decided without pixels");
        // The session ended: nothing decided, hidden whole.
        let mut d = Desktop::new();
        d.pixels_from(Some(&decided(1 | 2 | 8)));
        d.pixels_from(None);
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &scopes);
        assert_hidden(&u, &w, "no session");
        // Unproven (its unit is another app's, which has pixels too): never
        // a canvas, and keyed by its unit's app.
        let mut d = Desktop::new();
        let mut both = decided(1 | 2 | 8);
        both.insert("org.example.Other".into(), 1 | 2 | 8);
        d.pixels_from(Some(&both));
        let other = |_: i32| Some("org.example.Other".to_string());
        let u = read_scoped(&mut d, &json, std::slice::from_ref(&w), None, &other);
        assert_hidden(&u, &w, "unproven");
        let m = mirror_of(&u);
        let top = root_children(&m)[0];
        assert!(top.states.contains(States::UNPROVEN));
        assert_eq!(top.key.as_deref(), Some("window.org.example.Other"));
    }
}

#[test]
fn slide_editor_toolbar_is_tree_and_slide_is_canvas() {
    // A slide editor's own tree: a toolbar of buttons, and the slide it
    // draws itself, which it marks as a canvas. No pixels right is needed:
    // the canvas is the app's word on where its pixels are.
    let nodes = vec![
        root("Slides", vec![2, 5]),
        Node {
            name: "Format".into(),
            bounds: rect(0, 0, 480, 40),
            children: vec![3, 4],
            ..Node::new(2, Role::Toolbar)
        },
        Node {
            name: "Bold".into(),
            key: Some("bold".into()),
            states: States::ENABLED,
            bounds: rect(4, 4, 32, 32),
            actions: vec![1],
            ..Node::new(3, Role::Button)
        },
        Node {
            name: "New slide".into(),
            states: States::ENABLED,
            bounds: rect(40, 4, 80, 32),
            actions: vec![1],
            ..Node::new(4, Role::Button)
        },
        Node {
            name: "Slide 1".into(),
            states: States::ENABLED,
            bounds: rect(20, 50, 440, 300),
            ..Node::new(5, Role::Canvas)
        },
    ];
    let native = shared(vec![app_source(1, APP, nodes, vec![])]);
    let mut d = Desktop::new();
    let (u, _) = read_native(&mut d, &[mail_window()], &native, &req(None, PapScope::All));
    let m = mirror_of(&u);
    let w = root_children(&m)[0];
    assert!(!w.states.contains(States::HIDDEN));
    let bar = named(&m, Role::Toolbar, "Format");
    assert_eq!(bar.children.len(), 2, "the toolbar is a tree");
    assert_eq!(keyed(&m, "bold").actions, vec![1]);
    assert_eq!(named(&m, Role::Button, "New slide").actions, vec![1]);
    let slide = named(&m, Role::Canvas, "Slide 1");
    assert_eq!(slide.bounds, rect(120, 100, 440, 300), "screen points");
    assert!(!slide.states.contains(States::HIDDEN));
    assert_eq!(w.children, vec![bar.id, slide.id], "siblings, in order");
    let outline = compact_outline(&m, &Shape::default(), &Refs::new(&m));
    assert!(outline.contains(r#"[bold] button "Bold""#), "{outline}");
    assert!(outline.contains(r#"canvas "Slide 1""#), "{outline}");
    // The slide covers most of the window: agentd sends a picture too.
    assert!(pikko_agent::computer::pap::is_thin(&m, w.id, 2));
}

/// Asking which app a process is in may take time (it reads `/proc`), so
/// the helper never asks while it holds the apps' trees.
#[test]
fn a_canvas_windows_app_is_asked_before_the_sources_are_held() {
    let native = shared(vec![]);
    let free = std::cell::Cell::new(true);
    let scope_of = |pid: i32| {
        free.set(free.get() && native.try_lock().is_ok());
        scopes(pid)
    };
    let mut d = Desktop::new();
    d.set_pixels(GAME, true);
    let u = read_scoped(
        &mut d,
        &fixture("practice-mail.json"),
        &[game_window()],
        Some(&native),
        &scope_of,
    );
    assert!(free.get(), "asked while the sources were held");
    assert_one_canvas(&u, &game_window());
}
