//! Teaching marks pinned to nodes (Task 32): a mark agentd sends names a
//! desktop node id, and the helper places it where the node is now on every
//! frame, sending the shell (`TeachMarks`) only what changed. It follows its
//! node when the window moves or the app scrolls, goes with it, and is never
//! drawn over an app without the `teach` right. The helper is a binary
//! crate, so the modules are included from `src/`.
#![allow(dead_code, unused_imports)]

#[path = "../src/logic.rs"]
mod logic;
#[path = "../src/pap/mod.rs"]
mod pap;
#[path = "support/pikko_mods.rs"]
mod pikko;
#[path = "../src/walk.rs"]
mod walk;

use std::sync::Mutex;

use pap::desktop::{Desktop, View};
use pap::invoke::Decided;
use pap::serve::serve;
use pap::sources::{NativeSource, SharedSources, Taken};
use pap::teach::{Drawn, Pinned, Scene, marks_json, resolve};
use pap_schema::{Body, Frame, StringTable, decode_frame, encode_frame, encode_parts};
use pap_tree::{Mirror, Node, RectI, Role, Shape, States, diff};
use pikko::atspi::{AtspiTree, FixtureAtspi};
use pikko::config::RingLimits;
use pikko::windows::CompWindow;
use pikko_agent::computer::pap::{Mark, PapRead, PapScope};
use pikko_agent::computer::{NeverShow, Rect};
use tokio::sync::mpsc;

const SCREENS: &[Rect] = &[Rect {
    x: 0.0,
    y: 0.0,
    width: 1440.0,
    height: 900.0,
}];
const NOTES: &str = "org.pikkoos.Notes";
const MAIL: &str = "org.pikkoos.CcPractice";
/// see, see text, act and teach.
const ALL: u32 = 1 | 2 | 4 | 16;
const SEE: u8 = 1;
const TEACH: u8 = 16;

fn rect(x: i32, y: i32, w: i32, h: i32) -> RectI {
    RectI { x, y, w, h }
}

/// Notes at the front, focused, at (100, 50).
fn notes_window(x: f64, y: f64) -> CompWindow {
    CompWindow {
        id: 1,
        pid: 41,
        app_id: NOTES.into(),
        title: "Notes".into(),
        rect: Rect {
            x,
            y,
            width: 400.0,
            height: 300.0,
        },
        output: "HEADLESS-1".into(),
        stacking: 0,
        state: 1,
    }
}

/// The practice mail window (the bridge's fixture), behind Notes.
fn mail_window(x: f64, y: f64) -> CompWindow {
    CompWindow {
        id: 2,
        pid: 46,
        app_id: MAIL.into(),
        title: "Practice Mail".into(),
        rect: Rect {
            x,
            y,
            width: 480.0,
            height: 360.0,
        },
        output: "HEADLESS-1".into(),
        stacking: 1,
        state: 0,
    }
}

/// The unit each test process runs in: a window in no unit is never read
/// (the founder's ruling on Task 41).
fn no_scope(pid: i32) -> Option<String> {
    match pid {
        41 => Some(NOTES.into()),
        46 => Some(MAIL.into()),
        _ => None,
    }
}

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/atspi/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Notes' own tree: a window (1) holding Save (2, key `save`) at
/// (10, 20 + `scroll`) and a canvas (3, key `drawing`) at (0, 100).
fn notes_nodes(scroll: i32, with_save: bool) -> Vec<Node> {
    let mut nodes = vec![
        Node {
            name: "Notes".into(),
            bounds: Some(rect(0, 0, 400, 300)),
            children: if with_save { vec![2, 3] } else { vec![3] },
            ..Node::new(1, Role::Window)
        },
        Node {
            key: Some("drawing".into()),
            name: "Drawing".into(),
            states: States::ENABLED,
            bounds: Some(rect(0, 100, 400, 150)),
            ..Node::new(3, Role::Canvas)
        },
    ];
    if with_save {
        nodes.push(Node {
            key: Some("save".into()),
            name: "Save".into(),
            states: States::ENABLED,
            bounds: Some(rect(10, 20 - scroll, 80, 24)),
            actions: vec![1],
            ..Node::new(2, Role::Button)
        });
    }
    nodes
}

/// One surface's provider: its frames, numbered as a real one numbers them.
struct Provider {
    tree: Mirror,
    strings: StringTable,
    seq: u64,
}

impl Provider {
    fn snapshot(&mut self, nodes: Vec<Node>) -> Vec<Frame> {
        self.tree = Mirror::from_tree(0, 1, nodes, None);
        let parts = self.tree.to_snapshot(&mut self.strings);
        let first = self.seq + 1;
        self.seq += parts.len() as u64;
        encode_parts(first, &parts)
            .iter()
            .map(|f| decode_frame(f, usize::MAX).unwrap())
            .collect()
    }

    fn change(&mut self, nodes: Vec<Node>) -> Frame {
        let new = Mirror::from_tree(0, 1, nodes, None);
        let d = diff(&self.tree, &new, &mut self.strings);
        self.tree = new;
        let f = encode_frame(self.seq + 1, self.seq, &Body::Diff(d));
        self.seq += 1;
        decode_frame(&f, usize::MAX).unwrap()
    }
}

struct World {
    desktop: Mutex<Desktop>,
    native: SharedSources,
    notes: Mutex<Provider>,
    windows: Vec<CompWindow>,
    /// agentd's copy of the read.
    seen: Mirror,
    decided: Option<Decided>,
    protected: Vec<Rect>,
}

/// Notes from its own provider (scene rights `rights`) and the practice
/// mail from the bridge, read once (All scope) as a session does.
fn world_with(rights: u32) -> World {
    let native = SharedSources::default();
    let (tx, _rx) = mpsc::channel(8);
    let mut s = NativeSource::window(1, NOTES.into(), rights, tx);
    let mut notes = Provider {
        tree: Mirror::new(),
        strings: StringTable::default(),
        seq: 0,
    };
    for f in notes.snapshot(notes_nodes(0, true)) {
        assert!(matches!(s.take(&f), Taken::Applied(_)));
    }
    assert!(
        native
            .lock()
            .unwrap()
            .add_ring(1, s, &RingLimits::default())
            .is_ok()
    );
    let windows = vec![notes_window(100.0, 50.0), mail_window(600.0, 50.0)];
    let desktop = Mutex::new(Desktop::new());
    let reader = FixtureAtspi::from_json(&fixture("practice-mail.json")).expect("fixture");
    let mut tree = AtspiTree::new(reader, windows.clone());
    let never_show = NeverShow::default();
    let view = View {
        windows: &windows,
        screens: SCREENS,
        never_show: &never_show,
        scope_of: &no_scope,
        system_prompt: false,
        protected: &[],
        native: Some(&native),
    };
    let req = PapRead {
        keep: true,
        since: None,
        scope: PapScope::All,
        shape: Shape::default(),
    };
    let u = serve(&mut desktop.lock().unwrap(), Some(&mut tree), &view, &req).expect("a read");
    let mut seen = Mirror::new();
    for f in &u.frames {
        seen.apply(&decode_frame(f, usize::MAX).unwrap()).unwrap();
    }
    World {
        desktop,
        native,
        notes: Mutex::new(notes),
        windows,
        seen,
        decided: None,
        protected: Vec::new(),
    }
}

fn world() -> World {
    world_with(ALL)
}

impl World {
    /// The desktop id of the node keyed `key` (a provider's key).
    fn keyed(&self, key: &str) -> u64 {
        self.seen
            .iter()
            .find(|n| n.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no [{key}]"))
            .id
    }

    /// The desktop id of the node named `name`.
    fn named(&self, name: &str) -> u64 {
        self.seen
            .iter()
            .find(|n| n.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .id
    }

    /// Applies one of Notes' frames, as its ring's reader does.
    fn notes_change(&self, scroll: i32, with_save: bool) {
        let f = self
            .notes
            .lock()
            .unwrap()
            .change(notes_nodes(scroll, with_save));
        let mut s = self.native.lock().unwrap();
        assert!(matches!(s.get_mut(1).unwrap().take(&f), Taken::Applied(_)));
    }

    fn with_scene<T>(&self, f: impl FnOnce(&Scene) -> T) -> T {
        let d = self.desktop.lock().unwrap();
        let s = self.native.lock().unwrap();
        let scene = Scene {
            desktop: &d,
            sources: &s,
            windows: &self.windows,
            decided: self.decided.as_ref(),
            scope_of: &no_scope,
            protected: &self.protected,
        };
        f(&scene)
    }

    fn place(&self, marks: &[Mark]) -> Vec<Drawn> {
        self.with_scene(|scene| resolve(marks, scene))
    }

    fn frame(&self, p: &mut Pinned) -> Option<Vec<Drawn>> {
        self.with_scene(|scene| p.frame(scene))
    }
}

fn arrow(r: RectI) -> Drawn {
    Drawn {
        kind: "arrow",
        rect: r,
        text: String::new(),
        n: 0,
    }
}

fn rects(d: &[Drawn]) -> Vec<(&'static str, RectI, u32)> {
    d.iter().map(|d| (d.kind, d.rect, d.n)).collect()
}

#[test]
fn mark_follows_node_when_window_moves() {
    let mut w = world();
    let save = w.keyed("save");
    let mark = [Mark::Arrow { node: save }];
    // Notes at (100, 50): Save at (10, 20) in it.
    assert_eq!(w.place(&mark), vec![arrow(rect(110, 70, 80, 24))]);
    // The window moves: the mark goes with it, without a read.
    w.windows[0] = notes_window(300.0, 200.0);
    assert_eq!(w.place(&mark), vec![arrow(rect(310, 220, 80, 24))]);
    // The app scrolls: the mark follows its frame.
    w.notes_change(-40, true);
    assert_eq!(w.place(&mark), vec![arrow(rect(310, 260, 80, 24))]);
    // A window node is the window now.
    let window = w
        .seen
        .iter()
        .find(|n| n.key.as_deref() == Some(&format!("window.{NOTES}")))
        .unwrap()
        .id;
    assert_eq!(
        rects(&w.place(&[Mark::Highlight { node: window }])),
        vec![("highlight", rect(300, 200, 400, 300), 0)]
    );
}

#[test]
fn bridge_node_moves_with_its_window() {
    let mut w = world();
    let send = w.named("Send");
    let then = w.seen.node(send).unwrap().bounds.unwrap();
    let mark = [Mark::Arrow { node: send }];
    // A window with no scene is marked only in a session that decided it.
    assert!(w.place(&mark).is_empty(), "no session");
    w.decided = Some(Decided::from([(MAIL.to_string(), SEE | TEACH)]));
    assert_eq!(w.place(&mark), vec![arrow(then)]);
    w.windows[1] = mail_window(650.0, 80.0);
    assert_eq!(
        w.place(&mark),
        vec![arrow(rect(then.x + 50, then.y + 30, then.w, then.h))]
    );
    // Decided without teach: none.
    w.decided = Some(Decided::from([(MAIL.to_string(), SEE)]));
    assert!(w.place(&mark).is_empty());
}

#[test]
fn mark_vanishes_with_node() {
    let mut w = world();
    let save = w.keyed("save");
    let mark = [Mark::Arrow { node: save }, Mark::Highlight { node: save }];
    assert_eq!(w.place(&mark).len(), 2);
    // Scrolled out of its window: offscreen, not drawn.
    w.notes_change(100, true);
    assert!(w.place(&mark).is_empty(), "above the window");
    // Back in view: the same node, drawn again.
    w.notes_change(0, true);
    assert_eq!(w.place(&mark).len(), 2);
    // Covered at its middle by a window in front: not drawn.
    let mut cover = mail_window(100.0, 50.0);
    cover.stacking = 0;
    w.windows[0].stacking = 1;
    w.windows[1] = cover;
    assert!(w.place(&mark).is_empty(), "covered");
    w.windows = vec![notes_window(100.0, 50.0), mail_window(600.0, 50.0)];
    // Over a protected rectangle (an approval card): not drawn.
    w.protected = vec![Rect {
        x: 150.0,
        y: 60.0,
        width: 40.0,
        height: 20.0,
    }];
    assert!(w.place(&mark).is_empty(), "protected");
    w.protected.clear();
    // Minimised: gone from the screen.
    w.windows[0].state |= pikko::windows::STATE_MINIMISED;
    assert!(w.place(&mark).is_empty(), "minimised");
    w.windows[0] = notes_window(100.0, 50.0);
    // The node goes: so does its mark.
    w.notes_change(0, false);
    assert!(w.place(&mark).is_empty(), "the node went");
    // Its source goes: nothing of it.
    let drawing = w.keyed("drawing");
    w.native.lock().unwrap().remove(1);
    assert!(w.place(&[Mark::Arrow { node: drawing }]).is_empty());
    // An id nobody was given, and the desktop's own root.
    assert!(w.place(&[Mark::Arrow { node: 7 }]).is_empty());
    assert!(
        w.place(&[Mark::Arrow {
            node: w.seen.root_id()
        }])
        .is_empty()
    );
}

#[test]
fn no_marks_without_teach_right() {
    // The scene's rights, as the compositor says: no teach, no marks.
    let mut w = world_with(1 | 2 | 4);
    let save = w.keyed("save");
    let mark = [Mark::Arrow { node: save }];
    assert!(w.place(&mark).is_empty());
    // A session that decided teach doesn't give what the compositor didn't.
    w.decided = Some(Decided::from([(NOTES.to_string(), SEE | TEACH)]));
    assert!(w.place(&mark).is_empty());
    // With teach: only as the session decided it.
    let mut w = world();
    let save = w.keyed("save");
    let mark = [Mark::Arrow { node: save }];
    assert_eq!(w.place(&mark).len(), 1, "no session: the scene's word");
    w.decided = Some(Decided::from([(NOTES.to_string(), SEE)]));
    assert!(w.place(&mark).is_empty(), "decided without teach");
    w.decided = Some(Decided::from([(NOTES.to_string(), TEACH)]));
    assert!(w.place(&mark).is_empty(), "decided without see");
    w.decided = Some(Decided::new());
    assert!(w.place(&mark).is_empty(), "not decided");
    w.decided = Some(Decided::from([(NOTES.to_string(), SEE | TEACH)]));
    assert_eq!(w.place(&mark).len(), 1);
    // The rights change: the next frame drops it.
    w.native.lock().unwrap().get_mut(1).unwrap().rights = 1 | 2;
    assert!(w.place(&mark).is_empty());
}

#[test]
fn one_push_per_committed_frame() {
    let w = world();
    let save = w.keyed("save");
    let mut p = Pinned::default();
    p.set(vec![
        Mark::Arrow { node: save },
        Mark::Note {
            node: save,
            text: "Press Save".into(),
        },
        Mark::Steps {
            nodes: vec![save, w.keyed("drawing")],
        },
    ]);
    let first = w.frame(&mut p).expect("the first frame sends");
    assert_eq!(first.len(), 4);
    // Nothing moved: nothing sent, frame after frame.
    assert_eq!(w.frame(&mut p), None);
    assert_eq!(w.frame(&mut p), None);
    // A frame that moves Save: one push with every mark on it moved.
    w.notes_change(-10, true);
    let pushed = w.frame(&mut p).expect("one push");
    assert_eq!(
        rects(&pushed),
        vec![
            ("arrow", rect(110, 80, 80, 24), 0),
            ("note", rect(110, 80, 80, 24), 0),
            ("steps", rect(110, 80, 80, 24), 1),
            ("steps", rect(100, 150, 400, 150), 2),
        ]
    );
    assert_eq!(pushed[1].text, "Press Save");
    assert_eq!(w.frame(&mut p), None, "and only one");
    // A push that didn't reach the shell is sent again.
    p.unsent();
    assert_eq!(w.frame(&mut p), Some(pushed));
    // Cleared: one empty push, then idle.
    p.set(Vec::new());
    assert_eq!(w.frame(&mut p), Some(Vec::new()));
    assert!(p.idle());
    assert_eq!(w.frame(&mut p), None);
}

#[test]
fn canvas_point_is_drawn_as_arrow_at_point() {
    let w = world();
    let drawing = w.keyed("drawing");
    // The canvas is at (0, 100) in Notes at (100, 50): its corner (100, 150).
    let point = |x, y, text: Option<&str>| {
        w.place(&[Mark::CanvasPoint {
            node: drawing,
            x,
            y,
            text: text.map(str::to_string),
        }])
    };
    assert_eq!(point(30, 40, None), vec![arrow(rect(130, 190, 1, 1))]);
    let with_note = point(30, 40, Some("Draw the sun here"));
    assert_eq!(
        rects(&with_note),
        vec![
            ("arrow", rect(130, 190, 1, 1), 0),
            ("note", rect(130, 190, 1, 1), 0)
        ]
    );
    assert_eq!(with_note[1].text, "Draw the sun here");
    // Outside the canvas: nothing.
    assert!(point(30, 400, None).is_empty());
    // On a node that isn't a canvas: nothing.
    assert!(
        w.place(&[Mark::CanvasPoint {
            node: w.keyed("save"),
            x: 1,
            y: 1,
            text: None
        }])
        .is_empty()
    );
}

#[test]
fn marks_json_is_what_the_shell_reads() {
    let w = world();
    let save = w.keyed("save");
    let drawn = w.place(&[
        Mark::Highlight { node: save },
        Mark::Steps { nodes: vec![save] },
        Mark::Note {
            node: save,
            text: "Save <b>it</b>".into(),
        },
    ]);
    let v: serde_json::Value = serde_json::from_str(&marks_json(&drawn)).unwrap();
    let r = serde_json::json!({"x": 110, "y": 70, "w": 80, "h": 24});
    assert_eq!(
        v,
        serde_json::json!({"marks": [
            {"kind": "highlight", "rect": r.clone(), "text": "", "n": 0},
            {"kind": "steps", "rect": r.clone(), "text": "", "n": 1},
            {"kind": "note", "rect": r, "text": "Save <b>it</b>", "n": 0},
        ]})
    );
    assert_eq!(marks_json(&[]), r#"{"marks":[]}"#);
}
