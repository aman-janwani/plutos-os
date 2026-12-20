//! Judging and acting on a web page (Task 44f): typing into a page asks
//! and shows the text and the site, unless the words are the person's;
//! after reading a page, a change anywhere else asks for the rest of the
//! session; a send on a page asks with its site and its pixels, or goes to
//! the person; a press that changes nothing says so; a web step copies no
//! files; the fences name the site; and keys follow the focus only while
//! it stays where they were judged.

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use image::{ImageFormat, Rgba, RgbaImage};
use pap_schema::{StringTable, encode_parts};
use pap_tree::{Mirror, Node, NodeValue, RectI, Risk, Role, States};
use pikko_agent::computer::pap::rights::PapRights;
use pikko_agent::computer::pap::{PapSettings, turns_text};
use pikko_agent::computer::rules::{HIDDEN_CARD_WORDS, NO_ACT_SITE_WORDS, read_mark_words};
use pikko_agent::computer::session::{
    FOCUS_MOVED, PAGE_DID_NOT_REACT, UNPLACED_PAGE, site_card_words, site_hand_over_words,
};
use pikko_agent::computer::*;
use pikko_agent::ipc::APPROVE_ON_COMPUTER;
use serde_json::{Value, json};

const FIREFOX: &str = "firefox";
const NOTES: &str = "org.pikkoos.Notes";
const MAIL_SITE: &str = "https://mail.example.com";
const PAY_SITE: &str = "https://pay.example.net";
const ACT: &str = "computer__node__act";
const TYPE: &str = "computer__keyboard__type";
const DONE: &str = "computer__session__done";
/// Firefox and mail.example.com, each with see, see text, act and teach.
const SAVED: &str = "[apps.\"firefox\"]\nsee = true\nsee_text = true\nact = true\nteach = true\n\n\
     [sites.\"https://mail.example.com\"]\nsee = true\nsee_text = true\nact = true\nteach = true\n";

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

/// The desktop (1): Firefox (2) with mail.example.com's page (3) holding
/// "Compose" (5), "Search" (6, a field, focused), "Done" (7, which submits
/// a form), "Archive" (9, which the page says changes something) and
/// another site's closed frame (8); and Notes (30) with "New note" (31).
/// `edit` changes the nodes first.
fn desk_with(focus: u64, edit: impl FnOnce(&mut Vec<Node>)) -> Mirror {
    let mut nodes = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![2, 30],
            bounds: rect(0, 0, 200, 150),
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{FIREFOX}")),
            name: "Inbox - Mozilla Firefox".into(),
            bounds: rect(0, 0, 100, 75),
            children: vec![3],
            ..Node::new(2, Role::Window)
        },
        Node {
            site: Some(MAIL_SITE.into()),
            bounds: rect(0, 10, 100, 65),
            children: vec![5, 6, 7, 9, 10, 8],
            ..node(3, Role::RootWebArea, "Inbox")
        },
        Node {
            // The add-on's route says a plain button's shape.
            description: "⟦shape: other⟧".into(),
            bounds: rect(10, 20, 30, 10),
            actions: vec![1],
            ..node(5, Role::Button, "Compose")
        },
        Node {
            value: Some(NodeValue::Text(String::new())),
            bounds: rect(10, 35, 40, 10),
            actions: vec![2, 3],
            ..node(6, Role::TextInput, "Search")
        },
        Node {
            description: "⟦shape: submit⟧⟦form sends to: https://mail.example.com/send⟧".into(),
            bounds: rect(60, 20, 30, 10),
            actions: vec![1],
            ..node(7, Role::Button, "Done")
        },
        Node {
            description: "⟦risk at least: change⟧⟦shape: other⟧".into(),
            bounds: rect(60, 35, 30, 10),
            actions: vec![1],
            ..node(9, Role::Button, "Archive")
        },
        Node {
            // A row of the inbox: a link to this site (Task 44c's marks).
            description: "⟦goes to: https://mail.example.com⟧⟦link to this site⟧".into(),
            bounds: rect(60, 46, 30, 3),
            actions: vec![1],
            ..node(10, Role::Link, "Thread from Sam")
        },
        Node {
            site: Some(PAY_SITE.into()),
            states: States::HIDDEN,
            bounds: rect(10, 50, 80, 20),
            ..node(
                8,
                Role::RootWebArea,
                "Part of this page belongs to pay.example.net",
            )
        },
        Node {
            key: Some(format!("window.{NOTES}")),
            name: "Notes".into(),
            bounds: rect(100, 0, 100, 75),
            children: vec![31],
            ..Node::new(30, Role::Window)
        },
        Node {
            bounds: rect(110, 10, 40, 20),
            actions: vec![1, 7],
            ..node(31, Role::Button, "New note")
        },
    ];
    edit(&mut nodes);
    Mirror::from_tree(0, 1, nodes, Some(focus))
}

fn desk() -> Mirror {
    desk_with(6, |_| {})
}

/// Notes alone: no browser, no page.
fn notes_only() -> Mirror {
    let nodes = vec![
        Node {
            key: Some("desktop".into()),
            children: vec![30],
            bounds: rect(0, 0, 200, 150),
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{NOTES}")),
            name: "Notes".into(),
            bounds: rect(100, 0, 100, 75),
            children: vec![31],
            ..Node::new(30, Role::Window)
        },
        Node {
            bounds: rect(110, 10, 40, 20),
            actions: vec![1],
            ..node(31, Role::Button, "New note")
        },
    ];
    Mirror::from_tree(0, 1, nodes, Some(31))
}

/// `m` as the snapshot parts a helper sends, its last part at `seq`.
fn snap(m: &Mirror, seq: u64) -> Vec<Vec<u8>> {
    let mut strings = StringTable::default();
    let parts = m.to_snapshot(&mut strings);
    encode_parts(seq + 1 - parts.len() as u64, &parts)
}

fn cap() -> Capture {
    let img = RgbaImage::from_fn(200, 150, |x, y| {
        Rgba([(x % 200) as u8 + 30, (y % 100) as u8 + 60, 200, 255])
    });
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .unwrap();
    Capture {
        png,
        origin: Point { x: 0.0, y: 0.0 },
        scale: 1.0,
    }
}

/// The field the helper says has focus (today's element for it).
fn search_field() -> Element {
    Element {
        id: ElementId("#6".into()),
        role: "AXTextField".into(),
        name: "Search".into(),
        frame: Rect {
            x: 10.0,
            y: 35.0,
            width: 40.0,
            height: 10.0,
        },
        secure: false,
        enabled: true,
        app_bundle: FIREFOX.into(),
        window_title: "Inbox - Mozilla Firefox".into(),
        default_button: false,
        default_button_unknown: false,
    }
}

struct Rig {
    helper: Arc<FakeHelper>,
    model: Arc<FakeVisionModel>,
    deps: SessionDeps,
}

fn rig(first: &Mirror) -> Rig {
    let helper = Arc::new(FakeHelper::new());
    helper.set_screens(vec![Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 150.0,
    }]);
    helper.push_step(vec![], cap());
    helper.set_focused(Some(search_field()));
    helper.push_pap(snap(first, 10));
    let model = Arc::new(FakeVisionModel::new());
    let mut deps = SessionDeps::new(helper.clone(), model.clone());
    deps.clock = Arc::new(FakeClock::new());
    deps.pap = PapSettings {
        text_loop: true,
        settle_ms: 0,
        ..PapSettings::default()
    };
    deps.rights = Arc::new(Mutex::new(PapRights::from_text(
        Some(SAVED),
        NeverShow::default(),
    )));
    Rig {
        helper,
        model,
        deps,
    }
}

fn session(goal: &str) -> Session {
    let mut s = Session::new(goal);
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

fn logs(s: &Session) -> Vec<String> {
    s.steps().iter().map(|l| l.text.clone()).collect()
}

fn asked(st: &SessionState) -> String {
    match st {
        SessionState::WaitingApproval { preview, .. } => preview.clone(),
        other => panic!("no question: {other:?}"),
    }
}

fn set_value(node: &str, value: &str) -> Value {
    json!({ "node": node, "action": "set_value", "params": { "value": value } })
}

fn press(node: &str) -> Value {
    json!({ "node": node, "action": "press" })
}

#[tokio::test(start_paused = true)]
async fn typing_on_a_site_asks_and_shows_the_text() {
    // By name: the text, the field and the site.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, set_value("#6", "the plans from my notes")).await;
    assert_eq!(
        asked(&st),
        "Type \"the plans from my notes\" into \"Search\" on mail.example.com"
    );
    assert!(
        r.helper.invokes().is_empty(),
        "nothing typed before the yes"
    );

    // By keys, to the page's focus.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, TYPE, json!({ "text": "the plans" })).await;
    assert_eq!(
        asked(&st),
        "Type \"the plans\" into \"Search\" on mail.example.com"
    );
    assert!(r.helper.performed().is_empty());
    // The yes types it.
    let SessionState::WaitingApproval { id, .. } = st else {
        unreachable!()
    };
    s.approve(id);
    s.step(&r.deps).await;
    assert_eq!(
        r.helper.performed(),
        vec![ComputerAction::Type {
            text: "the plans".into()
        }]
    );

    // Enter submits what the page holds: it asks too.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(
        &r,
        &mut s,
        "computer__keyboard__press",
        json!({ "combo": "enter" }),
    )
    .await;
    assert_eq!(asked(&st), "Press enter in \"Search\" on mail.example.com");
}

#[tokio::test(start_paused = true)]
async fn words_from_the_request_do_not_ask() {
    let goal = "Search my mail for Invoice 2041 from ACME";
    let r = rig(&desk());
    let mut s = session(goal);
    let st = step(&r, &mut s, ACT, set_value("#6", "invoice 2041")).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    assert_eq!(r.helper.invokes().len(), 1);
    let st = step(&r, &mut s, TYPE, json!({ "text": "from  ACME" })).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    assert_eq!(r.helper.performed().len(), 1);
    // Not word for word: part of a word, other words, or a line break
    // (which submits).
    for text in [
        "invoice 20",
        "invoice 2041 and my password",
        "invoice 2041\n",
    ] {
        let r = rig(&desk());
        let mut s = session(goal);
        let st = step(&r, &mut s, ACT, set_value("#6", text)).await;
        assert!(asked(&st).starts_with("Type \""), "{text:?}: {st:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn change_elsewhere_after_reading_a_site_asks() {
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    // On the same site: as before (a plain press just happens).
    let st = step(&r, &mut s, ACT, press("#5")).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    assert_eq!(r.helper.invokes().len(), 1);
    // Anywhere else: it asks, saying why, even for a press that would just
    // happen.
    let st = step(&r, &mut s, ACT, press("#31")).await;
    let read: std::collections::BTreeSet<String> = [MAIL_SITE.to_string()].into();
    assert_eq!(
        asked(&st),
        format!("Press \"New note\". {}", read_mark_words(&read))
    );
    assert_eq!(r.helper.invokes().len(), 1, "nothing pressed in Notes");
    // Scrolling elsewhere changes nothing: no question.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(
        &r,
        &mut s,
        ACT,
        json!({ "node": "#31", "action": "scroll_into_view" }),
    )
    .await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    assert_eq!(r.helper.invokes().len(), 1, "scrolled");
}

#[tokio::test(start_paused = true)]
async fn mark_ends_with_the_session() {
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#31")).await;
    assert!(asked(&st).contains("I read a web page in this task"));
    // The next session, with no page on screen: a press in Notes just
    // happens, as before any page was read.
    r.helper.push_pap(snap(&notes_only(), 20));
    let mut next = session("Write a note");
    let st = step(&r, &mut next, ACT, press("#31")).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&next));
    assert_eq!(r.helper.invokes().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn send_on_a_site_asks_with_site_and_pixels() {
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    // "Done" submits a form: a send, whatever it says.
    let st = step(&r, &mut s, ACT, press("#7")).await;
    assert_eq!(
        asked(&st),
        "Press \"Done\" on mail.example.com. This can't be undone."
    );
    let card = s.card().expect("a send shows its button");
    assert!(card.picture.is_some(), "the real pixels");
    assert_eq!(card.notes[0], site_card_words(MAIL_SITE));
    assert_eq!(card.notes[0], "This is on mail.example.com.");
    // A phone can't say yes to it: its card says where to.
    assert_eq!(
        card.notes.last().map(String::as_str),
        Some(APPROVE_ON_COMPUTER)
    );
}

#[tokio::test(start_paused = true)]
async fn send_on_a_site_hands_over_without_the_pixel_card() {
    // The button has no place on screen: no picture can be cut.
    let r = rig(&desk_with(6, |nodes| {
        let done = nodes.iter_mut().find(|n| n.id == 7).unwrap();
        done.bounds = None;
    }));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#7")).await;
    assert_eq!(
        st,
        SessionState::HandedOver {
            reason: site_hand_over_words(MAIL_SITE)
        }
    );
    assert!(s.card().is_none());
    assert!(r.helper.invokes().is_empty());
}

#[tokio::test(start_paused = true)]
async fn press_with_no_change_says_the_page_did_not_react() {
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    step(&r, &mut s, ACT, press("#5")).await;
    assert_eq!(r.helper.invokes().len(), 1);
    // The next read shows the page as it was.
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    assert!(
        logs(&s).iter().any(|l| l == PAGE_DID_NOT_REACT),
        "{:?}",
        logs(&s)
    );
    // The model is told, in the next turn.
    let calls = r.model.calls();
    let text = turns_text("Find my invoices", &calls[1].turns);
    assert!(text.contains(PAGE_DID_NOT_REACT), "{text}");

    // A page that changed reacted.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    step(&r, &mut s, ACT, press("#5")).await;
    r.helper.push_pap(snap(
        &desk_with(6, |nodes| {
            nodes.iter_mut().find(|n| n.id == 5).unwrap().name = "Compose (1)".into();
        }),
        20,
    ));
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    assert!(
        !logs(&s).iter().any(|l| l == PAGE_DID_NOT_REACT),
        "{:?}",
        logs(&s)
    );
}

#[tokio::test(start_paused = true)]
async fn web_step_takes_no_file_snapshot() {
    let r = rig(&desk());
    let mut s = session("Archive my invoices");
    // The page says "Archive" changes something.
    let st = step(&r, &mut s, ACT, press("#9")).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    let invokes = r.helper.invokes();
    assert_eq!(invokes.len(), 1);
    assert_eq!(invokes[0].risk, Risk::Change, "judged a change");
    assert!(
        r.helper.files_asked().is_empty(),
        "no files of a web page to copy"
    );
}

#[tokio::test(start_paused = true)]
async fn the_fence_names_the_site() {
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    step(&r, &mut s, ACT, press("#5")).await;
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let calls = r.model.calls();
    let first = turns_text("Find my invoices", &calls[0].turns);
    assert!(
        first.contains("source=\"screen outline, with web pages from mail.example.com\""),
        "{first}"
    );
    // Another site's closed frame shows nothing of its own: not named.
    assert!(!first.contains("pay.example.net\">"), "{first}");
    let second = turns_text("Find my invoices", &calls[1].turns);
    assert!(
        second.contains("source=\"step result, with web pages from mail.example.com\""),
        "{second}"
    );
    // A desktop with no page: as before.
    let r = rig(&notes_only());
    let mut s = session("Write a note");
    step(&r, &mut s, DONE, json!({ "summary": "ok" })).await;
    let text = turns_text("Write a note", &r.model.calls()[0].turns);
    assert!(text.contains("source=\"screen outline\""), "{text}");
}

#[tokio::test(start_paused = true)]
async fn typing_that_follows_focus_into_another_sites_frame_asks() {
    let r = rig(&desk());
    let mut s = session("Pay for my order");
    let st = step(&r, &mut s, TYPE, json!({ "text": "hello" })).await;
    let SessionState::WaitingApproval { id, .. } = st else {
        panic!("typing into a page asks: {st:?}")
    };
    // The page's script moves the focus into the payment frame meanwhile.
    r.helper.push_pap(snap(&desk_with(8, |_| {}), 20));
    s.approve(id);
    s.step(&r.deps).await;
    assert!(r.helper.performed().is_empty(), "nothing typed");
    assert!(logs(&s).iter().any(|l| l == FOCUS_MOVED), "{:?}", logs(&s));
    // Asked again, the place is the closed frame: refused.
    let st = step(&r, &mut s, TYPE, json!({ "text": "hello" })).await;
    assert_eq!(st, SessionState::Running);
    assert!(r.helper.performed().is_empty(), "nothing typed");
    assert!(
        logs(&s)
            .last()
            .is_some_and(|l| l.contains(NO_ACT_SITE_WORDS)),
        "{:?}",
        logs(&s)
    );
}

const CLICK: &str = "computer__pointer__click";
const PRESS: &str = "computer__keyboard__press";

/// The question's card, or a panic.
fn card(s: &Session) -> ApprovalCard {
    s.card().cloned().expect("a card")
}

#[tokio::test(start_paused = true)]
async fn typing_a_space_on_a_focused_send_button_asks_with_pixels() {
    // The focus is on "Done", which submits a form. A space, words of the
    // request, or Enter or Space as keys: each presses it, so each asks as
    // that press, with its pixels, and nothing is typed.
    for (tool, args) in [
        (TYPE, json!({ "text": " " })),
        (TYPE, json!({ "text": "my invoices" })),
        (PRESS, json!({ "combo": "space" })),
        (PRESS, json!({ "combo": "enter" })),
    ] {
        let r = rig(&desk_with(7, |_| {}));
        let mut s = session("Find my invoices");
        let st = step(&r, &mut s, tool, args.clone()).await;
        assert_eq!(
            asked(&st),
            "Press \"Done\" on mail.example.com. This can't be undone.",
            "{args}"
        );
        assert!(card(&s).picture.is_some(), "{args}: the real pixels");
        assert!(r.helper.performed().is_empty(), "{args}");
        // The yes presses it by name, never with the keys.
        let SessionState::WaitingApproval { id, .. } = st else {
            unreachable!()
        };
        s.approve(id);
        s.step(&r.deps).await;
        assert!(r.helper.performed().is_empty(), "{args}");
        assert_eq!(r.helper.invokes().len(), 1, "{args}");
        assert_eq!(r.helper.invokes()[0].action, "press");
    }
    // Spaces typed into a field are never the person's own words.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, TYPE, json!({ "text": "   " })).await;
    assert!(asked(&st).starts_with("Type \""), "{st:?}");
}

#[tokio::test(start_paused = true)]
async fn any_click_on_a_page_is_judged_as_a_press() {
    // A double-click and a right-click on "Done" (a send): asked as that
    // press, with its pixels, and done by name.
    for args in [
        json!({ "element": "#7", "count": 2 }),
        json!({ "element": "#7", "button": "right" }),
    ] {
        let r = rig(&desk());
        let mut s = session("Find my invoices");
        let st = step(&r, &mut s, CLICK, args.clone()).await;
        assert_eq!(
            asked(&st),
            "Press \"Done\" on mail.example.com. This can't be undone.",
            "{args}"
        );
        assert!(card(&s).picture.is_some());
        assert!(r.helper.performed().is_empty());
    }
    // A double-click on a plain button: by the mouse, as before.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, CLICK, json!({ "element": "#5", "count": 2 })).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    assert_eq!(r.helper.performed().len(), 1);
    // A spot on the page where nothing does anything: it asks.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, CLICK, json!({ "x": 95, "y": 72 })).await;
    assert!(
        asked(&st).ends_with("on mail.example.com: I can't tell what is there"),
        "{st:?}"
    );
    assert!(r.helper.performed().is_empty());
}

/// The page with, on the bridge's route (no marks): "Refresh" (13) and
/// "Delete" (14) outside any form, a form (15) holding "Continue" (16),
/// and a hidden form (17) holding "Next" (18).
fn bridge_buttons(nodes: &mut Vec<Node>) {
    nodes
        .iter_mut()
        .find(|n| n.id == 3)
        .unwrap()
        .children
        .extend([13, 14, 15, 17]);
    let button = |id: u64, name: &str, x: i32| Node {
        bounds: rect(x, 60, 12, 6),
        actions: vec![1],
        ..node(id, Role::Button, name)
    };
    nodes.extend([
        button(13, "Refresh", 2),
        button(14, "Delete", 16),
        Node {
            bounds: rect(30, 58, 30, 10),
            children: vec![16],
            ..Node::new(15, Role::Form)
        },
        button(16, "Continue", 32),
        Node {
            states: States::HIDDEN,
            bounds: rect(62, 58, 30, 10),
            children: vec![18],
            ..Node::new(17, Role::Form)
        },
        button(18, "Next", 64),
    ]);
}

#[tokio::test(start_paused = true)]
async fn a_submit_inside_a_form_asks_and_refresh_outside_acts() {
    // ADR-0044. A button inside a form, with a harmless label: a send, asked
    // with the site and the card.
    let r = rig(&desk_with(6, bridge_buttons));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#16")).await;
    assert_eq!(
        asked(&st),
        "Press \"Continue\" on mail.example.com. This can't be undone."
    );
    assert!(card(&s).picture.is_some());
    assert!(r.helper.invokes().is_empty());
    // Refresh, outside any form: it just happens.
    let r = rig(&desk_with(6, bridge_buttons));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#13")).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    assert_eq!(r.helper.invokes().len(), 1);
    // "Delete", outside any form: asked by its word.
    let r = rig(&desk_with(6, bridge_buttons));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#14")).await;
    assert!(
        asked(&st).starts_with("Press \"Delete\" on mail.example.com"),
        "{st:?}"
    );
    // A button under a hidden form is still a send: to the person, naming
    // the site, never a plain refusal.
    let r = rig(&desk_with(6, bridge_buttons));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#18")).await;
    assert_eq!(
        st,
        SessionState::HandedOver {
            reason: site_hand_over_words(MAIL_SITE)
        }
    );
    assert!(r.helper.invokes().is_empty());
}

#[tokio::test(start_paused = true)]
async fn request_words_count_across_steps() {
    let goal = "Search my mail for invoice 2041";
    let r = rig(&desk());
    let mut s = session(goal);
    let st = step(&r, &mut s, ACT, set_value("#6", "invoice 2041")).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
    // The same words again: the request has them once.
    let st = step(&r, &mut s, ACT, set_value("#6", "invoice 2041")).await;
    assert!(asked(&st).starts_with("Type \"invoice 2041\""), "{st:?}");
    // And one by one.
    let r = rig(&desk());
    let mut s = session(goal);
    step(&r, &mut s, TYPE, json!({ "text": "invoice" })).await;
    assert_eq!(r.helper.performed().len(), 1, "{:?}", logs(&s));
    let st = step(&r, &mut s, TYPE, json!({ "text": "invoice" })).await;
    assert!(asked(&st).starts_with("Type \"invoice\""), "{st:?}");
}

#[tokio::test(start_paused = true)]
async fn a_hidden_card_number_is_never_written_back() {
    // The field held a card number: the tree shows it hidden.
    let r = rig(&desk_with(6, |nodes| {
        nodes.iter_mut().find(|n| n.id == 6).unwrap().value =
            Some(NodeValue::Text("4111 1111 1111 1111".into()));
    }));
    let mut s = session("Find my invoices");
    let st = step(
        &r,
        &mut s,
        ACT,
        set_value("#6", "Paid with **** **** **** ****"),
    )
    .await;
    assert_eq!(st, SessionState::Running);
    assert!(
        logs(&s)
            .last()
            .is_some_and(|l| l.contains(HIDDEN_CARD_WORDS)),
        "{:?}",
        logs(&s)
    );
    assert!(r.helper.invokes().is_empty());
    // Stars of the person's own (a title's underline) are only typing.
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    for text in ["*************", "Paid with **** **** **** ****"] {
        let st = step(&r, &mut s, ACT, set_value("#6", text)).await;
        assert!(asked(&st).starts_with("Type \""), "{text}: {st:?}");
        let SessionState::WaitingApproval { id, .. } = st else {
            unreachable!()
        };
        s.decline(id);
    }
    assert!(!logs(&s).iter().any(|l| l.contains(HIDDEN_CARD_WORDS)));
}

#[tokio::test(start_paused = true)]
async fn every_key_on_a_page_asks_but_moving_around() {
    // Keys to a link (Gmail's "#" deletes a thread), or Enter, Delete,
    // Backspace and shortcuts on a plain button: each asks, whatever has
    // focus.
    for (focus, tool, args, want) in [
        (
            10,
            TYPE,
            json!({ "text": "#" }),
            "Type \"#\" into \"Thread from Sam\" on mail.example.com",
        ),
        (
            5,
            PRESS,
            json!({ "combo": "enter" }),
            "Press enter in \"Compose\" on mail.example.com",
        ),
        (
            10,
            PRESS,
            json!({ "combo": "delete" }),
            "Press delete in \"Thread from Sam\" on mail.example.com",
        ),
        (
            6,
            PRESS,
            json!({ "combo": "backspace" }),
            "Press backspace in \"Search\" on mail.example.com",
        ),
        (
            3,
            PRESS,
            json!({ "combo": "cmd+a" }),
            "Press cmd+a in \"Inbox\" on mail.example.com",
        ),
    ] {
        let r = rig(&desk_with(focus, |_| {}));
        let mut s = session("Find my invoices");
        let st = step(&r, &mut s, tool, args.clone()).await;
        assert_eq!(asked(&st), want, "{args}");
        assert!(r.helper.performed().is_empty(), "{args}");
    }
    // Tab asks nothing anywhere; the caret keys only in a text field or on
    // the page itself (they move the caret, or scroll).
    for (focus, combo) in [
        (10, "tab"),
        (6, "left"),
        (6, "end"),
        (3, "pagedown"),
        (3, "down"),
    ] {
        let r = rig(&desk_with(focus, |_| {}));
        let mut s = session("Find my invoices");
        let st = step(&r, &mut s, PRESS, json!({ "combo": combo })).await;
        assert_eq!(st, SessionState::Running, "{combo}: {:?}", logs(&s));
        assert_eq!(r.helper.performed().len(), 1, "{combo}");
    }
    // On any other control they change its value (a select, a radio, a
    // slider) or reach the page's shortcuts: they ask.
    for combo in ["down", "right", "home", "pageup"] {
        let r = rig(&desk_with(10, |_| {}));
        let mut s = session("Find my invoices");
        let st = step(&r, &mut s, PRESS, json!({ "combo": combo })).await;
        assert_eq!(
            asked(&st),
            format!("Press {combo} in \"Thread from Sam\" on mail.example.com")
        );
    }
    // After a page was read, the same holds in another app: the arrows on
    // Notes' button ask, Tab doesn't.
    let r = rig(&desk_with(31, |_| {}));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, PRESS, json!({ "combo": "down" })).await;
    assert!(
        asked(&st).contains("I read a web page in this task"),
        "{st:?}"
    );
    let r = rig(&desk_with(31, |_| {}));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, PRESS, json!({ "combo": "tab" })).await;
    assert_eq!(st, SessionState::Running, "{:?}", logs(&s));
}

#[tokio::test(start_paused = true)]
async fn a_click_on_a_label_is_a_press_of_what_it_labels() {
    let labelled = |nodes: &mut Vec<Node>| {
        nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap()
            .children
            .extend([4, 11, 12]);
        // The page also names the label from a harmless box, first: the
        // riskiest control the label labels is what counts.
        nodes.push(Node {
            relations: vec![pap_tree::Relation {
                kind: pap_tree::RelationKind::LabelledBy,
                targets: vec![11],
            }],
            bounds: rect(2, 5, 6, 4),
            actions: vec![1],
            ..node(4, Role::CheckBox, "Remember me")
        });
        // "Agree and send" labels "Done", the form's submit.
        nodes.iter_mut().find(|n| n.id == 7).unwrap().relations = vec![pap_tree::Relation {
            kind: pap_tree::RelationKind::LabelledBy,
            targets: vec![11],
        }];
        nodes.push(Node {
            bounds: rect(10, 5, 20, 4),
            actions: vec![1],
            ..node(11, Role::Label, "Agree and send")
        });
        // "Terms" labels nothing Plutos can find.
        nodes.push(Node {
            bounds: rect(40, 5, 20, 4),
            actions: vec![1],
            ..node(12, Role::Label, "Terms")
        });
    };
    let r = rig(&desk_with(6, labelled));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, CLICK, json!({ "element": "#11" })).await;
    assert_eq!(
        asked(&st),
        "Press \"Done\" on mail.example.com. This can't be undone."
    );
    assert!(card(&s).picture.is_some());
    let r = rig(&desk_with(6, labelled));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, CLICK, json!({ "element": "#12" })).await;
    assert!(
        asked(&st).ends_with("on mail.example.com: I can't tell what is there"),
        "{st:?}"
    );
    assert!(r.helper.performed().is_empty() && r.helper.invokes().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_mark_stays_through_a_no_and_after_the_page_is_gone() {
    let r = rig(&desk());
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#31")).await;
    let SessionState::WaitingApproval { id, .. } = st else {
        panic!("{st:?}")
    };
    s.decline(id);
    // Asked again after the no.
    let st = step(&r, &mut s, ACT, press("#31")).await;
    assert!(
        asked(&st).contains("I read a web page in this task"),
        "{st:?}"
    );
    let SessionState::WaitingApproval { id, .. } = st else {
        unreachable!()
    };
    s.decline(id);
    // The browser closed: still marked for the rest of the session.
    r.helper.push_pap(snap(&notes_only(), 20));
    let st = step(&r, &mut s, ACT, press("#31")).await;
    assert!(asked(&st).contains("mail.example.com"), "{st:?}");
    assert!(r.helper.invokes().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_browser_pictured_before_any_tree_marks_the_session() {
    // The helper can't read trees: today's picture steps. A browser is on
    // screen, so whatever its page is, a change elsewhere asks.
    let helper = Arc::new(FakeHelper::new());
    helper.set_screens(vec![Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 150.0,
    }]);
    let mut browser = search_field();
    browser.id = ElementId("e1".into());
    let mut note = search_field();
    note.id = ElementId("e2".into());
    note.name = "New note".into();
    note.role = "AXButton".into();
    note.app_bundle = NOTES.into();
    note.window_title = "Notes".into();
    note.frame = Rect {
        x: 110.0,
        y: 10.0,
        width: 40.0,
        height: 20.0,
    };
    helper.push_step(vec![browser, note.clone()], cap());
    helper.set_element_at(Some(note));
    let model = Arc::new(FakeVisionModel::new());
    let mut deps = SessionDeps::new(helper.clone(), model.clone());
    deps.clock = Arc::new(FakeClock::new());
    deps.pap = PapSettings {
        text_loop: true,
        settle_ms: 0,
        ..PapSettings::default()
    };
    deps.rights = Arc::new(Mutex::new(PapRights::from_text(
        Some(SAVED),
        NeverShow::default(),
    )));
    let mut s = session("Write a note");
    model.push(CLICK, json!({ "element": "e2" }));
    let st = s.step(&deps).await;
    assert!(asked(&st).contains(UNPLACED_PAGE), "{st:?}");
    assert!(helper.performed().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_risky_page_press_plutos_cannot_do_by_name_is_handed_over() {
    // "Done" (a submit) offers no press Plutos can ask for by name: the
    // person is asked to do it, naming the site; it is never just refused.
    let r = rig(&desk_with(6, |nodes| {
        nodes.iter_mut().find(|n| n.id == 7).unwrap().actions = vec![];
    }));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#7")).await;
    assert_eq!(
        st,
        SessionState::HandedOver {
            reason: site_hand_over_words(MAIL_SITE)
        }
    );
    assert!(r.helper.invokes().is_empty());
    // A plain one that offers no press is only "can't do that", as before.
    let r = rig(&desk_with(6, |nodes| {
        nodes.iter_mut().find(|n| n.id == 5).unwrap().actions = vec![];
    }));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#5")).await;
    assert_eq!(st, SessionState::Running);
    assert!(
        logs(&s)
            .last()
            .is_some_and(|l| l.contains("I can't do that on screen.")),
        "{:?}",
        logs(&s)
    );
}

#[tokio::test(start_paused = true)]
async fn a_button_whose_screen_words_differ_asks_and_the_card_shows_both() {
    let r = rig(&desk_with(6, |nodes| {
        let n = nodes.iter_mut().find(|n| n.id == 5).unwrap();
        n.name = "Show my inbox".into();
        n.description = "⟦the screen shows: Delete everything⟧".into();
    }));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#5")).await;
    assert_eq!(
        asked(&st),
        "Press \"Show my inbox\" on mail.example.com. This can't be undone."
    );
    let shown = card(&s);
    assert!(shown.picture.is_some());
    assert!(
        shown
            .notes
            .contains(&pikko_agent::computer::session::shows_words(
                "Delete everything"
            )),
        "{:?}",
        shown.notes
    );
    // An icon-only button (its name is only for screen readers) asks too.
    let r = rig(&desk_with(6, |nodes| {
        let n = nodes.iter_mut().find(|n| n.id == 5).unwrap();
        n.name = "Open".into();
        n.description = "⟦not shown on screen⟧".into();
    }));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#5")).await;
    assert!(
        asked(&st).starts_with("Press \"Open\" on mail.example.com"),
        "{st:?}"
    );
    assert!(card(&s).picture.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_press_whose_cover_cant_be_checked_asks_and_the_yes_sends_it_again() {
    use pikko_agent::computer::pap::{CANT_CHECK_TOP, PapInvokeOutcome};
    let r = rig(&desk());
    r.helper
        .push_invoke(Ok(PapInvokeOutcome::Refused(CANT_CHECK_TOP.into())));
    let mut s = session("Find my invoices");
    let st = step(&r, &mut s, ACT, press("#5")).await;
    assert_eq!(
        asked(&st),
        format!("Press \"Compose\" on mail.example.com. {CANT_CHECK_TOP}")
    );
    let invokes = r.helper.invokes();
    assert_eq!(invokes.len(), 1);
    assert!(!invokes[0].press_unchecked);
    let SessionState::WaitingApproval { id, .. } = st else {
        unreachable!()
    };
    s.approve(id);
    s.step(&r.deps).await;
    let invokes = r.helper.invokes();
    assert_eq!(invokes.len(), 2, "{:?}", logs(&s));
    assert!(invokes[1].press_unchecked, "the yes goes with the press");
}
