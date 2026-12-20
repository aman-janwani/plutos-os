//! Rights per site in the helper (Task 44a): a browser's page is read by
//! the site its browser reports, a page of another site inside it is one
//! closed node, and nothing lands on a page whose site may not be used.
//! The helper is a binary crate, so the modules are included from `src/`;
//! the bus is the recording fixture reader.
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
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use pap::bridge::{BridgeCtx, BridgeRead, Caps, bridge_windows};
use pap::bridge_act::{
    BridgeBus, BridgeJob, BridgeRate, BusDone, Call, Gate, act, page_is_still, run,
};
use pap::desktop::{Desktop, View};
use pap::ids::IdAlloc;
use pap::invoke::{Decided, NO_ACT_SITE_WORDS, SiteVerdict, UNKNOWN_SITE_WORDS, site_refusal};
use pap::serve::serve;
use pap_schema::decode_frame;
use pap_tree::{Mirror, Node, NodeValue, RectI, Risk, Role, Shape, States};
use pikko::atspi::{AtspiTree, FixtureAnswer, FixtureAtspi, NodeRef};
use pikko::windows::CompWindow;
use pikko_agent::computer::pap::{PapInvokeOutcome, PapRead, PapScope};
use pikko_agent::computer::{HelperError, NeverShow, Point, Rect};
use serde_json::{Value, json};

const SCREENS: &[Rect] = &[Rect {
    x: 0.0,
    y: 0.0,
    width: 1440.0,
    height: 900.0,
}];
const FIREFOX: &str = "firefox";
const MAIL: &str = "https://mail.example.com";
/// The page's whole address: never sent, only its site.
const ADDRESS: &str = "https://mail.example.com/inbox/42?token=SECRET";
const TITLE: &str = "Inbox - Mail";
/// The rights of a yes: see, see text, act, teach.
const YES: u8 = 23;

fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

fn firefox_window() -> CompWindow {
    CompWindow {
        id: 5,
        pid: 7,
        app_id: FIREFOX.into(),
        title: format!("{TITLE} - Mozilla Firefox"),
        rect: r(100.0, 50.0, 480.0, 360.0),
        output: "HEADLESS-1".into(),
        stacking: 0,
        state: 1,
    }
}

fn scope(pid: i32) -> Option<String> {
    (pid == 7).then(|| FIREFOX.to_string())
}

fn el(role: &str, name: &str, states: &[&str], y: i32, kids: Value) -> Value {
    json!({"role": role, "name": name, "states": states,
           "extents": {"x": 10, "y": y, "width": 400, "height": 20}, "children": kids})
}

/// A browser: its tab, its address bar, and the page (`url`, none for
/// None) with a button, a field and a frame of `frame_url`.
fn browser(url: Option<&str>, frame_url: Option<&str>) -> String {
    browser_at(url, ADDRESS.trim_start_matches("https://"), frame_url, true)
}

/// As `browser`, its address bar showing `bar`; with `shown` false the page
/// is a background tab's (not showing). Beside its own tab (selected) there
/// is a background tab of another site, "Bank - Statements".
fn browser_at(url: Option<&str>, bar: &str, frame_url: Option<&str>, shown: bool) -> String {
    let mut field = el(
        "entry",
        "Search mail",
        &["editable", "sensitive"],
        60,
        json!([]),
    );
    field["value"] = json!("invoice");
    let mut compose = el(
        "push button",
        "Compose",
        &["sensitive", "showing"],
        30,
        json!([]),
    );
    compose["actions"] = json!(["press"]);
    let mut ad_button = el(
        "push button",
        "Win a prize",
        &["sensitive", "showing"],
        110,
        json!([]),
    );
    ad_button["actions"] = json!(["press"]);
    let mut frame_doc = el(
        "document web",
        "Ad",
        &["sensitive"],
        100,
        json!([ad_button]),
    );
    if let Some(u) = frame_url {
        frame_doc["doc_url"] = json!(u);
    }
    let frame = el(
        "internal frame",
        "",
        &["sensitive"],
        100,
        json!([frame_doc]),
    );
    let page_states: &[&str] = if shown {
        &["sensitive", "showing"]
    } else {
        &["sensitive"]
    };
    let mut page = el(
        "document web",
        TITLE,
        page_states,
        20,
        json!([compose, field, frame]),
    );
    if let Some(u) = url {
        page["doc_url"] = json!(u);
    }
    let mut address = el("entry", "Address", &["editable", "sensitive"], 0, json!([]));
    address["value"] = json!(bar);
    let tab = el("page tab", TITLE, &["sensitive", "selected"], 0, json!([]));
    let other = el(
        "page tab",
        "Bank - Statements",
        &["sensitive"],
        0,
        json!([]),
    );
    let tabs = el("page tab list", "", &["sensitive"], 0, json!([tab, other]));
    json!({"apps": [{"name": "Firefox", "pid": 7, "root": {
        "role": "application", "name": "Firefox", "states": [], "extents": null,
        "children": [{
            "role": "frame", "name": format!("{TITLE} - Mozilla Firefox"),
            "states": ["sensitive", "showing"],
            "extents": {"x": 0, "y": 0, "width": 480, "height": 360},
            "children": [tabs, address, page]
        }]
    }}]})
    .to_string()
}

fn sites(list: &[(&str, u8)]) -> HashMap<String, u8> {
    list.iter().map(|(s, r)| (s.to_string(), *r)).collect()
}

/// One bridge read with the session's site rights `given` (None: none yet).
/// The page is the first document in it (reading order is breadth first).
fn read(json: &str, given: Option<&HashMap<String, u8>>) -> Vec<Node> {
    let reader = FixtureAtspi::from_json(json).expect("fixture");
    let windows = [firefox_window()];
    let mut tree = AtspiTree::new(reader, windows.to_vec());
    let never_show = NeverShow::default();
    let mut cx = BridgeCtx::new(&never_show, SCREENS).with_sites(given);
    let mut ids = IdAlloc::new();
    let out = bridge_windows(Some(&mut tree), &windows, &scope, &mut ids, &mut cx);
    match out.into_iter().next().expect("one window").1 {
        BridgeRead::Read(nodes, _) => nodes,
        other => panic!("not read: {other:?}"),
    }
}

fn page(nodes: &[Node]) -> &Node {
    nodes
        .iter()
        .find(|n| n.role == Role::RootWebArea)
        .unwrap_or_else(|| panic!("no page in {nodes:#?}"))
}

/// Every string a node carries, for "is this anywhere" checks.
fn strings(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .flat_map(|n| {
            [
                Some(n.name.clone()),
                Some(n.description.clone()),
                n.value_text().map(str::to_string),
                n.key.clone(),
            ]
        })
        .flatten()
        .filter(|s| !s.is_empty())
        .collect()
}

fn has_name(nodes: &[Node], name: &str) -> bool {
    nodes.iter().any(|n| n.name == name)
}

#[test]
fn browser_without_a_document_url_is_hidden_in_the_text_loop() {
    // No address at all: no site, closed, whatever rights there are.
    let nodes = read(&browser(None, None), Some(&sites(&[(MAIL, YES)])));
    let p = page(&nodes);
    assert!(p.states.contains(States::HIDDEN));
    assert!(p.children.is_empty() && p.site.is_none() && p.name.is_empty());
    assert!(!has_name(&nodes, "Compose"), "nothing of the page is read");
    // Its title goes from the window and its tab too.
    assert!(
        !strings(&nodes).iter().any(|s| s.contains(TITLE)),
        "{:?}",
        strings(&nodes)
    );
    // The browser's own parts stay.
    assert!(has_name(&nodes, "Address"));
    // An address that is no site (a file, the browser's own page): the same.
    for url in [
        "file:///home/me/inbox.html",
        "about:preferences",
        "http://mail.example.com/",
    ] {
        let nodes = read(&browser(Some(url), None), Some(&sites(&[(MAIL, YES)])));
        let p = page(&nodes);
        assert!(
            p.states.contains(States::HIDDEN) && p.site.is_none(),
            "{url}"
        );
        assert!(!has_name(&nodes, "Compose"), "{url}");
    }
    // And with no rights given yet (no text-loop session), no page is read.
    let nodes = read(&browser(Some(ADDRESS), None), None);
    assert!(page(&nodes).states.contains(States::HIDDEN));
    assert!(!has_name(&nodes, "Compose"));
}

#[test]
fn denied_site_is_hidden_and_its_title_too() {
    for given in [
        sites(&[]),
        sites(&[(MAIL, 16)]),
        sites(&[("https://example.com", YES)]),
    ] {
        let nodes = read(&browser(Some(ADDRESS), None), Some(&given));
        let p = page(&nodes);
        // One closed node, with its site so agentd can ask about it.
        assert!(p.states.contains(States::HIDDEN), "{given:?}");
        assert_eq!(p.site.as_deref(), Some(MAIL));
        assert!(p.children.is_empty() && p.name.is_empty() && p.actions.is_empty());
        assert!(!has_name(&nodes, "Compose") && !has_name(&nodes, "Search mail"));
        // Its title: not on the window, not on its tab; its host and
        // address not in the address bar either.
        let all = strings(&nodes);
        assert!(!all.iter().any(|s| s.contains(TITLE)), "{all:?}");
        assert!(
            !all.iter().any(|s| s.contains("mail.example.com")),
            "{all:?}"
        );
        assert!(has_name(&nodes, "Address"), "the bar itself stays");
    }
}

#[test]
fn allowed_site_is_read_with_its_site_and_never_the_address() {
    let nodes = read(&browser(Some(ADDRESS), None), Some(&sites(&[(MAIL, YES)])));
    let p = page(&nodes);
    assert!(!p.states.contains(States::HIDDEN));
    assert_eq!(p.site.as_deref(), Some(MAIL));
    assert!(has_name(&nodes, "Compose"));
    let search = nodes.iter().find(|n| n.name == "Search mail").unwrap();
    assert_eq!(search.value, Some(NodeValue::Text("invoice".into())));
    // The address bar shows the site's host, never the path or query.
    let all = strings(&nodes);
    assert!(
        !all.iter()
            .any(|s| s.contains("token=SECRET") || s.contains("/inbox/42")),
        "{all:?}"
    );
    // Without see text for the site, nothing in the page has a value.
    let nodes = read(
        &browser(Some(ADDRESS), None),
        Some(&sites(&[(MAIL, 1 | 4)])),
    );
    assert!(has_name(&nodes, "Compose"));
    let search = nodes.iter().find(|n| n.name == "Search mail").unwrap();
    assert_eq!(search.value, None);
}

#[test]
fn foreign_frame_is_one_closed_node() {
    let given = sites(&[(MAIL, YES), ("https://ads.example.net", YES)]);
    let nodes = read(
        &browser(Some(ADDRESS), Some("https://ads.example.net/slot?id=9")),
        Some(&given),
    );
    // A yes to the page (and even to the frame's site) is no yes to the frame.
    let frame = nodes
        .iter()
        .find(|n| n.name == "Part of this page belongs to ads.example.net")
        .unwrap_or_else(|| panic!("no closed frame in {nodes:#?}"));
    assert!(frame.states.contains(States::HIDDEN));
    assert!(frame.children.is_empty() && frame.actions.is_empty() && frame.site.is_none());
    assert!(!has_name(&nodes, "Win a prize") && !has_name(&nodes, "Ad"));
    assert!(!strings(&nodes).iter().any(|s| s.contains("slot?id=9")));
    // A frame with no site is closed too, and says so.
    let nodes = read(
        &browser(Some(ADDRESS), Some("data:text/html,hi")),
        Some(&given),
    );
    assert!(has_name(&nodes, "Part of this page can't be read"));
    assert!(!has_name(&nodes, "Win a prize"));
    // A frame of the page's own site is read as the page.
    let nodes = read(
        &browser(Some(ADDRESS), Some("https://mail.example.com/frame")),
        Some(&given),
    );
    assert!(has_name(&nodes, "Win a prize"));
}

#[test]
fn never_show_site_is_closed_without_its_site() {
    let url = "https://vault.bitwarden.com/#/vault";
    let nodes = read(
        &browser(Some(url), None),
        Some(&sites(&[("https://vault.bitwarden.com", YES)])),
    );
    let p = page(&nodes);
    assert!(p.states.contains(States::HIDDEN));
    assert_eq!(p.site, None, "a never-show site isn't even named");
    assert!(!has_name(&nodes, "Compose"));
}

#[test]
fn navigation_rechecks_the_site() {
    // One reader, read twice as a session does, the app saying nothing in
    // between: the page's address is read again all the same.
    let reader = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).expect("fixture");
    let windows = [firefox_window()];
    let mut tree = AtspiTree::new(reader, windows.to_vec());
    tree.reader_mut().listen();
    let never_show = NeverShow::default();
    let given = sites(&[(MAIL, YES)]);
    let mut ids = IdAlloc::new();
    let mut read_once = |tree: &mut AtspiTree<FixtureAtspi>| {
        let mut cx = BridgeCtx::new(&never_show, SCREENS).with_sites(Some(&given));
        match bridge_windows(Some(tree), &windows, &scope, &mut ids, &mut cx)
            .into_iter()
            .next()
            .unwrap()
            .1
        {
            BridgeRead::Read(nodes, _) => nodes,
            other => panic!("not read: {other:?}"),
        }
    };
    let first = read_once(&mut tree);
    assert_eq!(page(&first).site.as_deref(), Some(MAIL));
    assert!(has_name(&first, "Compose"));
    let doc = tree.reader_mut().find("document web", TITLE).unwrap();
    tree.reader_mut().edit(&doc, false, |raw| {
        raw.doc_url = Some("https://evil.example/login".into());
    });
    let second = read_once(&mut tree);
    let p = page(&second);
    assert_eq!(p.site.as_deref(), Some("https://evil.example"));
    assert!(
        p.states.contains(States::HIDDEN),
        "the new site has its own rights"
    );
    assert!(!has_name(&second, "Compose"));
}

#[test]
fn a_page_in_an_app_that_is_no_browser_is_the_app() {
    // Plutos's own apps and Electron apps draw web pages too: those are
    // the app's, not sites.
    let reader = FixtureAtspi::from_json(&browser(None, None)).expect("fixture");
    let windows = [CompWindow {
        app_id: "org.pikkoos.Notes".into(),
        ..firefox_window()
    }];
    let mut tree = AtspiTree::new(reader, windows.to_vec());
    let never_show = NeverShow::default();
    let mut cx = BridgeCtx::new(&never_show, SCREENS);
    let mut ids = IdAlloc::new();
    let notes = |_: i32| Some("org.pikkoos.Notes".to_string());
    let out = bridge_windows(Some(&mut tree), &windows, &notes, &mut ids, &mut cx);
    let BridgeRead::Read(nodes, _) = &out[0].1 else {
        panic!("not read");
    };
    assert!(has_name(nodes, "Compose"));
    assert!(
        nodes
            .iter()
            .all(|n| n.site.is_none() && !n.states.contains(States::HIDDEN))
    );
}

#[test]
fn the_whole_address_never_leaves_the_helper() {
    // The address bar keeps the host of a page that may be read, and loses
    // everything else: for a refused site, a page with no site, a page with
    // no address, and a host in another alphabet.
    let bar = |nodes: &[Node]| {
        nodes
            .iter()
            .find(|n| n.name == "Address")
            .and_then(|n| n.value_text().map(str::to_string))
    };
    let leaks = |nodes: &[Node]| {
        strings(nodes)
            .into_iter()
            .filter(|s| s.contains("token=SECRET") || s.contains("/inbox/42") || s.contains("/x?"))
            .collect::<Vec<_>>()
    };
    let allowed = read(&browser(Some(ADDRESS), None), Some(&sites(&[(MAIL, YES)])));
    assert_eq!(bar(&allowed).as_deref(), Some("mail.example.com"));
    assert!(leaks(&allowed).is_empty(), "{:?}", leaks(&allowed));
    let refused = read(&browser(Some(ADDRESS), None), Some(&sites(&[])));
    assert_eq!(bar(&refused), None);
    assert!(leaks(&refused).is_empty());
    for (url, shown) in [
        (
            Some("http://mail.example.com/inbox/42?token=SECRET"),
            "mail.example.com/inbox/42?token=SECRET",
        ),
        (
            Some("file:///home/me/inbox/42?token=SECRET"),
            "file:///home/me/inbox/42?token=SECRET",
        ),
        (
            Some("data:text/html,<b>token=SECRET</b>"),
            "data:text/html,<b>token=SECRET</b>",
        ),
        (None, "mail.example.com/inbox/42?token=SECRET"),
    ] {
        let nodes = read(
            &browser_at(url, shown, None, true),
            Some(&sites(&[(MAIL, YES)])),
        );
        assert_eq!(bar(&nodes), None, "{url:?}");
        assert!(leaks(&nodes).is_empty(), "{url:?}: {:?}", leaks(&nodes));
    }
    // A host the browser shows in its own alphabet, its address in ASCII.
    let idn = "https://xn--bcher-kva.de/x?token=SECRET";
    let given = sites(&[("https://bücher.de", YES)]);
    let nodes = read(
        &browser_at(Some(idn), "bücher.de/x?token=SECRET", None, true),
        Some(&given),
    );
    assert_eq!(page(&nodes).site.as_deref(), Some("https://bücher.de"));
    assert_eq!(bar(&nodes).as_deref(), Some("bücher.de"));
    assert!(leaks(&nodes).is_empty(), "{:?}", leaks(&nodes));
    let nodes = read(
        &browser_at(Some(idn), "bücher.de/x?token=SECRET", None, true),
        Some(&sites(&[])),
    );
    assert_eq!(bar(&nodes), None);
    assert!(leaks(&nodes).is_empty());
}

#[test]
fn a_background_tab_is_never_read() {
    // Only the page shown is read: a background tab's page is closed with no
    // site (nobody is asked about it), and no other tab keeps its title.
    let nodes = read(
        &browser_at(Some(ADDRESS), "mail.example.com", None, false),
        Some(&sites(&[(MAIL, YES)])),
    );
    assert!(
        !nodes.iter().any(|n| n.role == Role::RootWebArea),
        "a page not shown is left out whole"
    );
    assert!(!has_name(&nodes, "Compose"));
    assert!(
        !strings(&nodes).iter().any(|s| s.contains(TITLE)),
        "nor its title"
    );
    let nodes = read(&browser(Some(ADDRESS), None), Some(&sites(&[(MAIL, YES)])));
    assert!(
        !has_name(&nodes, "Bank - Statements"),
        "a background tab's title"
    );
    assert!(
        has_name(&nodes, TITLE),
        "the page shown keeps its tab's title"
    );
}

/// `json` (a browser from `browser_at`) with a second page beside the
/// first, not shown: Firefox's new-tab page, loaded out of sight.
fn with_preloaded_new_tab(json: &str) -> String {
    let mut v: Value = serde_json::from_str(json).unwrap();
    let mut hidden_button = el("push button", "Top sites", &["sensitive"], 30, json!([]));
    hidden_button["actions"] = json!(["press"]);
    let mut newtab = el(
        "document web",
        "New Tab",
        &["sensitive"],
        -1,
        json!([hidden_button]),
    );
    newtab["doc_url"] = json!("about:newtab");
    newtab["extents"] = json!({"x": -1, "y": -1, "width": -1, "height": -1});
    v["apps"][0]["root"]["children"][0]["children"]
        .as_array_mut()
        .unwrap()
        .push(newtab);
    v.to_string()
}

#[test]
fn firefoxs_hidden_new_tab_page_is_left_out() {
    // Firefox as it comes keeps a new-tab page loaded and not shown. It is
    // not on the screen: it is not in the tree, and the page shown is read
    // and may be used as if it weren't there.
    let json = with_preloaded_new_tab(&browser(Some(ADDRESS), None));
    let nodes = read(&json, Some(&sites(&[(MAIL, YES)])));
    // The pages at the top (the page shown's closed frame aside).
    let top = |n: &&Node| {
        matches!(n.role, Role::RootWebArea | Role::Document)
            && n.name != "Part of this page can't be read"
    };
    let pages: Vec<&Node> = nodes.iter().filter(top).collect();
    assert_eq!(pages.len(), 1, "only the page shown: {pages:#?}");
    assert_eq!(pages[0].site.as_deref(), Some(MAIL));
    assert!(!pages[0].states.contains(States::HIDDEN));
    assert!(has_name(&nodes, "Compose"));
    assert!(!has_name(&nodes, "Top sites") && !has_name(&nodes, "New Tab"));
    // What agentd gets, and a click on the page shown: rechecked, not
    // refused as a page nobody allowed.
    let mut d = Desktop::new();
    d.set_sites(Some(sites(&[(MAIL, YES)])));
    let (m, _) = desktop_read(&mut d, &json);
    assert_eq!(m.iter().filter(top).count(), 1);
    let window = m.root().unwrap().children[0];
    let window_of = |id: u64| (id == window).then_some(5);
    let shown = m
        .iter()
        .find(|n| n.role == Role::RootWebArea)
        .unwrap()
        .bounds
        .unwrap();
    // The tree's places are on the screen.
    let at = Point {
        x: f64::from(shown.x) + 2.0,
        y: f64::from(shown.y) + 2.0,
    };
    let given = sites(&[(MAIL, YES)]);
    // (Keys aren't tried: the page's closed frame refuses them, as it should.)
    assert!(matches!(
        site_refusal(
            &[firefox_window()],
            Some(at),
            &[&m],
            &window_of,
            Some(&given),
            &scope
        ),
        SiteVerdict::Recheck { .. }
    ));
    // A shown page with no site still closes it (fail closed).
    let json = with_preloaded_new_tab(&browser(None, None));
    let nodes = read(&json, Some(&sites(&[(MAIL, YES)])));
    let p = page(&nodes);
    assert!(p.states.contains(States::HIDDEN) && p.site.is_none());
}

#[test]
fn a_paragraphs_words_are_read_from_its_text() {
    // Firefox names a paragraph nothing: its words are in its text, with a
    // mark where a link inside it sits. They are its value, so the text
    // right covers them as it covers a field's. On a page they are read
    // only where a picture of the screen shows them (Task 44g,
    // tests/pap_outside_bridge.rs): with none, as here, nothing is.
    let mut v: Value = serde_json::from_str(&browser(Some(ADDRESS), None)).unwrap();
    let mut link = el(
        "link",
        "the old map",
        &["sensitive", "showing"],
        160,
        json!([]),
    );
    link["actions"] = json!(["jump"]);
    let mut para = el(
        "paragraph",
        "",
        &["sensitive", "showing"],
        150,
        json!([link]),
    );
    para["value"] = json!("The iron bridge opened in 1887. See \u{FFFC}.");
    let mut empty = el("section", "", &["sensitive", "showing"], 180, json!([]));
    empty["value"] = json!(" \u{FFFC} ");
    v["apps"][0]["root"]["children"][0]["children"][2]["children"]
        .as_array_mut()
        .unwrap()
        .extend([para, empty]);
    let json = v.to_string();
    let nodes = read(&json, Some(&sites(&[(MAIL, YES)])));
    let p = nodes
        .iter()
        .find(|n| n.role == Role::Paragraph)
        .expect("the paragraph");
    assert_eq!(p.value, None, "no picture of the screen: no words");
    assert!(has_name(&nodes, "the old map"));
    let section = nodes
        .iter()
        .find(|n| n.role == Role::GenericContainer && n.bounds.is_some_and(|b| b.y == 180));
    assert!(
        section.is_none_or(|n| n.value.is_none()),
        "only marks: no words"
    );
    // A site seen without its text: no words.
    let nodes = read(&json, Some(&sites(&[(MAIL, 1 | 4)])));
    let p = nodes
        .iter()
        .find(|n| n.role == Role::Paragraph)
        .expect("the paragraph");
    assert_eq!(p.value, None);
}

/// An Epiphany-like browser: its page lives in another process, on another
/// bus the read never follows, so no page is found in its window.
fn epiphany() -> (String, CompWindow) {
    let mut bar = el(
        "entry",
        "Address",
        &["editable", "sensitive", "showing"],
        0,
        json!([]),
    );
    bar["value"] = json!("mail.example.com/inbox/42?token=SECRET");
    let json = json!({"apps": [
        {"name": "Web", "pid": 8, "root": {
            "role": "application", "name": "Web", "states": [], "extents": null,
            "children": [{
                "role": "frame", "name": format!("{TITLE} - Web"),
                "states": ["sensitive", "showing"],
                "extents": {"x": 0, "y": 0, "width": 480, "height": 360},
                "children": [bar, {"ref": {"app": 1, "path": "/0/0"}}]
            }]
        }},
        {"name": "WebKitWebProcess", "pid": 9, "root": {
            "role": "application", "name": "WebKitWebProcess", "states": [], "extents": null,
            "children": [el("document web", TITLE, &["sensitive", "showing"], 40, json!([]))]
        }}
    ]})
    .to_string();
    let w = CompWindow {
        id: 6,
        pid: 8,
        app_id: "org.gnome.Epiphany".into(),
        title: format!("{TITLE} - Web"),
        ..firefox_window()
    };
    (json, w)
}

#[test]
fn a_browser_whose_page_isnt_found_shows_no_address() {
    let (json, w) = epiphany();
    let reader = FixtureAtspi::from_json(&json).expect("fixture");
    let windows = [w];
    let mut tree = AtspiTree::new(reader, windows.to_vec());
    let never_show = NeverShow::default();
    let given = sites(&[(MAIL, YES)]);
    let mut cx = BridgeCtx::new(&never_show, SCREENS).with_sites(Some(&given));
    let mut ids = IdAlloc::new();
    let web = |pid: i32| (pid == 8).then(|| "org.gnome.Epiphany".to_string());
    let out = bridge_windows(Some(&mut tree), &windows, &web, &mut ids, &mut cx);
    let BridgeRead::Read(nodes, _) = &out[0].1 else {
        panic!("not read: {out:?}");
    };
    assert!(
        nodes.iter().all(|n| n.role != Role::RootWebArea),
        "no page reached"
    );
    let all = strings(nodes);
    assert!(
        !all.iter()
            .any(|s| s.contains("token=SECRET") || s.contains("inbox")),
        "{all:?}"
    );
}

/// `json` with each document named after its address, as Firefox names an
/// untitled one.
fn named_after_address(json: &str) -> String {
    fn walk(v: &mut Value) {
        if let Some(url) = v.get("doc_url").and_then(Value::as_str).map(str::to_string) {
            v["name"] = json!(url);
        }
        if let Some(kids) = v.get_mut("children").and_then(Value::as_array_mut) {
            kids.iter_mut().for_each(walk);
        }
    }
    let mut v: Value = serde_json::from_str(json).unwrap();
    walk(&mut v["apps"][0]["root"]);
    v.to_string()
}

#[test]
fn a_document_named_after_its_address_shows_only_its_site() {
    // An untitled page, and an untitled frame of the same site in it.
    let json = named_after_address(&browser(
        Some(ADDRESS),
        Some("https://mail.example.com/frame/7?token=SECRET#x"),
    ));
    let nodes = read(&json, Some(&sites(&[(MAIL, YES)])));
    assert!(
        has_name(&nodes, "Win a prize"),
        "the same-site frame is read"
    );
    let all = strings(&nodes);
    assert!(
        !all.iter()
            .any(|s| s.contains("token=SECRET") || s.contains("/frame/") || s.contains("/inbox/")),
        "{all:?}"
    );
    assert_eq!(page(&nodes).name, "mail.example.com");
    // A name that only looks like one's own title stays.
    let titled = read(&browser(Some(ADDRESS), None), Some(&sites(&[(MAIL, YES)])));
    assert_eq!(page(&titled).name, TITLE);
}

#[test]
fn a_tab_holding_a_no_site_address_loses_it() {
    // A page with no site whose tab and window are named after its address,
    // with and without a scheme (Chromium writes none).
    for label in [
        "mail.example.com/inbox/42?token=SECRET",
        "http://mail.example.com/inbox/42?token=SECRET",
    ] {
        let mut v: Value = serde_json::from_str(&browser_at(
            Some("http://mail.example.com/inbox/42?token=SECRET"),
            label,
            None,
            true,
        ))
        .unwrap();
        let frame = &mut v["apps"][0]["root"]["children"][0];
        frame["name"] = json!(format!("{label} - Chromium"));
        frame["children"][0]["children"][0]["name"] = json!(label);
        let nodes = read(&v.to_string(), Some(&sites(&[(MAIL, YES)])));
        let all = strings(&nodes);
        assert!(
            !all.iter().any(|s| s.contains("token=SECRET")),
            "{label}: {all:?}"
        );
    }
    // Plain words with a colon or a slash are not addresses.
    let mut v: Value = serde_json::from_str(&browser(Some(ADDRESS), None)).unwrap();
    v["apps"][0]["root"]["children"][0]["children"][0]["children"][0]["name"] =
        json!("Re: Q1/Q2 plans at 10:30");
    let nodes = read(&v.to_string(), Some(&sites(&[(MAIL, YES)])));
    assert!(has_name(&nodes, "Re: Q1/Q2 plans at 10:30"));
}

#[test]
fn an_intranet_address_with_no_dot_never_leaves_the_helper() {
    // A1: an http page on a host with no dot has no site; Chromium names
    // its tab and window after the address without a scheme.
    let label = "intranet/x?token=SECRET";
    let mut v: Value = serde_json::from_str(&browser_at(
        Some("http://intranet/x?token=SECRET"),
        label,
        None,
        true,
    ))
    .unwrap();
    let frame = &mut v["apps"][0]["root"]["children"][0];
    frame["name"] = json!(format!("{label} - Chromium"));
    frame["children"][0]["children"][0]["name"] = json!(label);
    frame["children"][0]["children"][0]["description"] = json!(format!("{label} (pinned)"));
    let nodes = read(&v.to_string(), Some(&sites(&[(MAIL, YES)])));
    let all = strings(&nodes);
    assert!(!all.iter().any(|s| s.contains("token=SECRET")), "{all:?}");
    // The same with a port, and with an underscore in the host.
    for (url, label) in [
        (
            "http://nas:5000/share?token=SECRET",
            "nas:5000/share?token=SECRET",
        ),
        (
            "http://my_host.lan/x?token=SECRET",
            "my_host.lan/x?token=SECRET",
        ),
    ] {
        let mut v: Value = serde_json::from_str(&browser_at(Some(url), label, None, true)).unwrap();
        v["apps"][0]["root"]["children"][0]["children"][0]["children"][0]["name"] = json!(label);
        let nodes = read(&v.to_string(), Some(&sites(&[])));
        assert!(
            !strings(&nodes).iter().any(|s| s.contains("token=SECRET")),
            "{url}"
        );
    }
}

#[test]
fn keys_go_only_to_a_browser_control_when_no_page_is_found() {
    // An Epiphany-like window: its page is drawn in a web view whose tree is
    // elsewhere. With the focus there, keys would land on a site nobody has
    // placed.
    let windows = [firefox_window()];
    let window_of = |id: u64| (id == 2).then_some(5u32);
    let verdict = |focus: u64| {
        site_refusal(
            &windows,
            None,
            &[&sent_without_page(focus)],
            &window_of,
            Some(&sites(&[])),
            &scope,
        )
    };
    assert_eq!(verdict(7), SiteVerdict::Refuse(UNKNOWN_SITE_WORDS));
    assert_eq!(verdict(2), SiteVerdict::Refuse(UNKNOWN_SITE_WORDS));
    assert_eq!(verdict(5), SiteVerdict::Fine, "the address bar");
    // A click on the web view is refused too; on the address bar, fine.
    let click = |p: Point| {
        site_refusal(
            &windows,
            Some(p),
            &[&sent_without_page(5)],
            &window_of,
            Some(&sites(&[])),
            &scope,
        )
    };
    assert_eq!(
        click(Point { x: 300.0, y: 200.0 }),
        SiteVerdict::Refuse(UNKNOWN_SITE_WORDS)
    );
    assert_eq!(click(Point { x: 105.0, y: 55.0 }), SiteVerdict::Fine);
}

#[test]
fn a_tab_switch_is_caught_before_raw_input() {
    // The page judged still has its address, but is a background tab now:
    // the input would land on another tab's site.
    let mut reader = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).expect("fixture");
    let doc = reader.find("document web", TITLE).unwrap();
    assert_eq!(
        page_is_still(&mut reader, &doc, MAIL, Duration::from_millis(300)),
        Ok(true)
    );
    reader.edit(&doc, false, |raw| raw.states.retain(|s| s != "showing"));
    assert_eq!(
        page_is_still(&mut reader, &doc, MAIL, Duration::from_millis(300)),
        Ok(false)
    );
}

// ---- the desktop tree ---------------------------------------------------------

fn desktop_read(d: &mut Desktop, json: &str) -> (Mirror, Vec<Vec<u8>>) {
    let reader = FixtureAtspi::from_json(json).expect("fixture");
    let windows = [firefox_window()];
    let mut tree = AtspiTree::new(reader, windows.to_vec());
    let never_show = NeverShow::default();
    let view = View {
        windows: &windows,
        screens: SCREENS,
        never_show: &never_show,
        scope_of: &scope,
        system_prompt: false,
        protected: &[],
        native: None,
    };
    let req = PapRead {
        keep: true,
        since: None,
        scope: PapScope::All,
        shape: Shape::default(),
    };
    let update = serve(d, Some(&mut tree), &view, &req).expect("a read");
    let mut m = Mirror::new();
    for f in &update.frames {
        m.apply(&decode_frame(f, usize::MAX).unwrap()).unwrap();
    }
    (m, update.frames.clone())
}

#[test]
fn the_desktop_tree_keeps_a_closed_page_closed_and_sends_only_the_site() {
    let mut d = Desktop::new();
    // No rights yet: the page is closed, with its site, in what agentd gets.
    let (m, frames) = desktop_read(&mut d, &browser(Some(ADDRESS), None));
    let p = m
        .iter()
        .find(|n| n.role == Role::RootWebArea)
        .expect("the page node");
    assert!(p.states.contains(States::HIDDEN));
    assert_eq!(p.site.as_deref(), Some(MAIL));
    assert!(m.iter().all(|n| n.name != "Compose"));
    // Given its rights, the next read opens it.
    d.set_sites(Some(sites(&[(MAIL, YES)])));
    let (m, frames2) = desktop_read(&mut d, &browser(Some(ADDRESS), None));
    assert!(m.iter().any(|n| n.name == "Compose"));
    // The full address is in no frame, ever.
    for f in frames.iter().chain(&frames2) {
        assert!(!f.windows(12).any(|w| w == b"token=SECRET"));
        assert!(!f.windows(9).any(|w| w == b"/inbox/42"));
    }
}

// ---- nothing lands on a page that may not be used ---------------------------

/// The tree agentd last got: the browser window (node 2) with the page
/// (node 3, at 100,70 400x300) holding a button (node 4), and the address
/// bar (node 5).
fn sent(page_site: Option<&str>, hidden: bool, focus: u64) -> Mirror {
    let page_node = Node {
        site: page_site.map(str::to_string),
        states: if hidden {
            States::HIDDEN
        } else {
            States::empty()
        },
        bounds: Some(RectI {
            x: 110,
            y: 70,
            w: 400,
            h: 300,
        }),
        children: if hidden { vec![] } else { vec![4, 6] },
        ..Node::new(3, Role::RootWebArea)
    };
    let mut nodes = vec![
        Node {
            children: vec![2],
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{FIREFOX}")),
            children: vec![5, 3],
            bounds: Some(RectI {
                x: 100,
                y: 50,
                w: 480,
                h: 360,
            }),
            ..Node::new(2, Role::Window)
        },
        page_node,
        Node {
            name: "Address".into(),
            bounds: Some(RectI {
                x: 100,
                y: 50,
                w: 480,
                h: 20,
            }),
            ..Node::new(5, Role::TextInput)
        },
    ];
    if !hidden {
        nodes.push(Node {
            name: "Compose".into(),
            ..Node::new(4, Role::Button)
        });
        // Another site's frame inside the page (a payment form): closed.
        nodes.push(Node {
            name: "Part of this page belongs to pay.example.net".into(),
            states: States::HIDDEN,
            bounds: Some(RectI {
                x: 300,
                y: 300,
                w: 100,
                h: 50,
            }),
            ..Node::new(6, Role::RootWebArea)
        });
    }
    Mirror::from_tree(1, 1, nodes, Some(focus))
}

/// The same browser window, its read having found no page (Epiphany's).
fn sent_without_page(focus: u64) -> Mirror {
    let nodes = vec![
        Node {
            children: vec![2],
            ..Node::new(1, Role::Desktop)
        },
        Node {
            key: Some(format!("window.{FIREFOX}")),
            children: vec![5, 7],
            bounds: Some(RectI {
                x: 100,
                y: 50,
                w: 480,
                h: 360,
            }),
            ..Node::new(2, Role::Window)
        },
        Node {
            name: "Address".into(),
            bounds: Some(RectI {
                x: 100,
                y: 50,
                w: 480,
                h: 20,
            }),
            ..Node::new(5, Role::TextInput)
        },
        // The web view the page is drawn in (its tree is elsewhere).
        Node {
            bounds: Some(RectI {
                x: 100,
                y: 70,
                w: 480,
                h: 340,
            }),
            ..Node::new(7, Role::GenericContainer)
        },
    ];
    Mirror::from_tree(1, 1, nodes, Some(focus))
}

#[test]
fn site_never_has_more_than_its_browser() {
    let windows = [firefox_window()];
    let window_of = |id: u64| (id == 2).then_some(5u32);
    let on_page = Some(Point { x: 200.0, y: 200.0 });
    let on_frame = Some(Point { x: 320.0, y: 320.0 });
    let on_bar = Some(Point { x: 105.0, y: 55.0 });
    let verdict = |m: &Mirror, at: Option<Point>, given: &HashMap<String, u8>| {
        site_refusal(&windows, at, &[m], &window_of, Some(given), &scope)
    };
    let recheck = SiteVerdict::Recheck {
        page: 3,
        site: MAIL.into(),
    };
    let no = SiteVerdict::Refuse(NO_ACT_SITE_WORDS);
    let m = sent(Some(MAIL), false, 4);
    // The site may be used: a click on the page lands, once its address is
    // read again; keys to its focus too.
    assert_eq!(verdict(&m, on_page, &sites(&[(MAIL, YES)])), recheck);
    assert_eq!(verdict(&m, None, &sites(&[(MAIL, YES)])), recheck);
    // Another site's frame inside it is never the page's.
    assert_eq!(verdict(&m, on_frame, &sites(&[(MAIL, YES)])), no);
    // Seen and read but not used, or never answered: nothing lands there.
    for given in [sites(&[(MAIL, 1 | 2)]), sites(&[])] {
        assert_eq!(verdict(&m, on_page, &given), no);
        // Keys go where the focus is: on the page, refused.
        assert_eq!(verdict(&m, None, &given), no);
        // The browser's own parts are the browser's (its rights decide).
        assert_eq!(verdict(&m, on_bar, &given), SiteVerdict::Fine);
        assert_eq!(
            verdict(&sent(Some(MAIL), false, 5), None, &given),
            SiteVerdict::Fine
        );
    }
    // A closed page: refused, and keys too when the focus can't be told.
    let closed = sent(Some(MAIL), true, 2);
    assert_eq!(verdict(&closed, on_page, &sites(&[])), no);
    assert_eq!(verdict(&closed, None, &sites(&[])), no);
    // A browser window no tree read, or whose read found no page: refused,
    // but at its own controls.
    let unknown = SiteVerdict::Refuse(UNKNOWN_SITE_WORDS);
    assert_eq!(
        site_refusal(
            &windows,
            on_page,
            &[],
            &window_of,
            Some(&sites(&[(MAIL, YES)])),
            &scope
        ),
        unknown
    );
    let lost = sent_without_page(2);
    assert_eq!(verdict(&lost, on_page, &sites(&[(MAIL, YES)])), unknown);
    assert_eq!(verdict(&lost, None, &sites(&[(MAIL, YES)])), unknown);
    assert_eq!(
        verdict(&lost, on_bar, &sites(&[(MAIL, YES)])),
        SiteVerdict::Fine
    );
    assert_eq!(
        verdict(&sent_without_page(5), None, &sites(&[])),
        SiteVerdict::Fine
    );
}

#[test]
fn raw_input_rechecks_the_site_just_before() {
    // A page judged on mail.example.com that has moved on since: its
    // address is read again, and the input doesn't go.
    let mut reader = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).expect("fixture");
    let doc = reader.find("document web", TITLE).unwrap();
    assert_eq!(
        page_is_still(&mut reader, &doc, MAIL, Duration::from_millis(300)),
        Ok(true)
    );
    reader.edit(&doc, false, |raw| {
        raw.doc_url = Some("https://evil.example/".into())
    });
    assert_eq!(
        page_is_still(&mut reader, &doc, MAIL, Duration::from_millis(300)),
        Ok(false)
    );
    reader.edit(&doc, false, |raw| raw.doc_url = None);
    assert_eq!(
        page_is_still(&mut reader, &doc, MAIL, Duration::from_millis(300)),
        Ok(false)
    );
    reader.hang(&doc);
    assert!(page_is_still(&mut reader, &doc, MAIL, Duration::from_millis(300)).is_err());
}

/// A stand-in for the live side of a bridge action: the browser has `act`,
/// and the sites in `acts` do.
struct Bus {
    tree: Mutex<AtspiTree<FixtureAtspi>>,
    acts: HashSet<String>,
    rate: BridgeRate,
}

#[async_trait]
impl BridgeBus for Bus {
    async fn locked(&self) -> Result<Option<String>, HelperError> {
        Ok(None)
    }
    async fn gate(&self, _window: u32) -> Result<Gate, HelperError> {
        Ok(Gate::Go(FIREFOX.into()))
    }
    fn rate(&self) -> &BridgeRate {
        &self.rate
    }
    fn site_acts(&self, site: &str) -> bool {
        self.acts.contains(site)
    }
    async fn run(&self, job: BridgeJob, _began: Instant) -> Result<BusDone, HelperError> {
        let mut tree = self.tree.lock().unwrap();
        Ok(act(tree.reader_mut(), &job, &|| false))
    }
}

#[tokio::test]
async fn a_press_on_a_page_needs_its_site_and_the_same_site_still() {
    let reader = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).expect("fixture");
    let compose = reader.find("push button", "Compose").unwrap();
    let doc = reader.find("document web", TITLE).unwrap();
    let root = reader
        .find("frame", &format!("{TITLE} - Mozilla Firefox"))
        .unwrap();
    let job = BridgeJob {
        node: compose.clone(),
        window: 5,
        role: Role::Button,
        name: "Compose".into(),
        checked: false,
        window_root: root,
        page: Some((doc.clone(), MAIL.into())),
        call: Call::Press,
        wait: Duration::from_secs(2),
        unchecked_ok: false,
    };
    let bus = |acts: &[&str], reader: FixtureAtspi| Bus {
        tree: Mutex::new(AtspiTree::new(reader, vec![firefox_window()])),
        acts: acts.iter().map(|s| s.to_string()).collect(),
        rate: BridgeRate::default(),
    };
    // The browser may be used but the site not: nothing is asked of it.
    let no = bus(
        &[],
        FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).unwrap(),
    );
    let out = run(&no, job.clone(), Risk::Change, Instant::now())
        .await
        .unwrap();
    assert_eq!(
        out,
        Some(PapInvokeOutcome::Refused(NO_ACT_SITE_WORDS.into()))
    );
    assert!(no.tree.lock().unwrap().reader_mut().acted.is_empty());
    // Both may: it is pressed.
    let yes = bus(
        &[MAIL],
        FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).unwrap(),
    );
    let out = run(&yes, job.clone(), Risk::Change, Instant::now())
        .await
        .unwrap();
    assert!(
        matches!(out, Some(PapInvokeOutcome::Done { .. })),
        "{out:?}"
    );
    // The page moved to another site since it was judged: nothing happens.
    let mut moved = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).unwrap();
    moved.edit(&doc, false, |raw| {
        raw.doc_url = Some("https://evil.example/".into())
    });
    let gone = bus(&[MAIL], moved);
    let out = run(&gone, job, Risk::Change, Instant::now()).await.unwrap();
    assert_eq!(
        out,
        Some(PapInvokeOutcome::Refused(pap::invoke::CHANGED.into()))
    );
    assert!(gone.tree.lock().unwrap().reader_mut().acted.is_empty());
}

#[test]
fn a_pages_field_is_done_only_when_it_holds_the_text() {
    // Firefox says yes to setting a page field's text and may pass it on
    // to the page later, or never: the field is focused first, read back,
    // and only one that holds the text is done.
    let fresh = || {
        let mut reader = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).unwrap();
        let field = reader.find("entry", "Search mail").unwrap();
        reader.edit(&field, false, |raw| {
            raw.states.push("showing".into());
            raw.editable_text = true;
        });
        (reader, field)
    };
    let (mut reader, field) = fresh();
    let doc = reader.find("document web", TITLE).unwrap();
    let root = reader
        .find("frame", &format!("{TITLE} - Mozilla Firefox"))
        .unwrap();
    let job = BridgeJob {
        node: field.clone(),
        window: 5,
        role: Role::TextInput,
        name: "Search mail".into(),
        checked: false,
        window_root: root,
        page: Some((doc, MAIL.into())),
        call: Call::SetText("receipts".into()),
        wait: Duration::from_secs(1),
        unchecked_ok: false,
    };
    assert_eq!(act(&mut reader, &job, &|| false), BusDone::Done);
    let calls: Vec<&str> = reader.acted.iter().map(|(c, _, _)| *c).collect();
    assert_eq!(calls, ["GrabFocus", "SetTextContents"]);
    // It said yes and kept its old text (Firefox): the old text is taken
    // out and the new one typed in, and read back.
    let (mut reader, field) = fresh();
    reader.keeps_text(&field);
    assert_eq!(act(&mut reader, &job, &|| false), BusDone::Done);
    let calls: Vec<(&str, String)> = reader
        .acted
        .iter()
        .map(|(c, _, a)| (*c, a.clone()))
        .collect();
    assert_eq!(
        calls,
        [
            ("GrabFocus", String::new()),
            ("SetTextContents", "receipts".to_string()),
            ("DeleteText", "0..7".to_string()),
            ("InsertText", "receipts".to_string()),
        ]
    );
    // A field that takes no text at all: not done.
    let (mut reader, field) = fresh();
    reader.answer(&field, FixtureAnswer::No);
    assert_eq!(act(&mut reader, &job, &|| false), BusDone::NotDone);
}

#[test]
fn plutos_browser_is_a_browser_its_page_area_refused() {
    // Plutos Browser's page lives in WebKit's own process: its window shows
    // no page, so only its own controls may be used (KB ADR-0041).
    let windows = [CompWindow {
        app_id: "org.pikkoos.Browser".into(),
        ..firefox_window()
    }];
    let window_of = |id: u64| (id == 2).then_some(5u32);
    let own = |_: i32| Some("org.pikkoos.Browser".to_string());
    let verdict = |at: Option<Point>, focus: u64| {
        site_refusal(
            &windows,
            at,
            &[&sent_without_page(focus)],
            &window_of,
            Some(&sites(&[])),
            &own,
        )
    };
    assert_eq!(
        verdict(Some(Point { x: 300.0, y: 200.0 }), 5),
        SiteVerdict::Refuse(UNKNOWN_SITE_WORDS)
    );
    assert_eq!(verdict(None, 7), SiteVerdict::Refuse(UNKNOWN_SITE_WORDS));
    assert_eq!(
        verdict(Some(Point { x: 105.0, y: 55.0 }), 5),
        SiteVerdict::Fine
    );
    assert_eq!(verdict(None, 5), SiteVerdict::Fine);
}

/// A press on a page is hit-tested at the button's middle first (Task
/// 44f): with something else on top it is refused, never pressed through;
/// when the hit test can't be done it is refused for agentd to ask, and
/// after that yes (`unchecked_ok`) it goes.
#[tokio::test]
async fn a_page_press_is_hit_tested_first() {
    let setup = |edit: &dyn Fn(&mut FixtureAtspi)| {
        let mut reader = FixtureAtspi::from_json(&browser(Some(ADDRESS), None)).unwrap();
        edit(&mut reader);
        let compose = reader.find("push button", "Compose").unwrap();
        let doc = reader.find("document web", TITLE).unwrap();
        let root = reader
            .find("frame", &format!("{TITLE} - Mozilla Firefox"))
            .unwrap();
        let job = BridgeJob {
            node: compose,
            window: 5,
            role: Role::Button,
            name: "Compose".into(),
            checked: false,
            window_root: root,
            page: Some((doc, MAIL.into())),
            call: Call::Press,
            wait: Duration::from_secs(2),
            unchecked_ok: false,
        };
        let bus = Bus {
            tree: Mutex::new(AtspiTree::new(reader, vec![firefox_window()])),
            acts: [MAIL.to_string()].into_iter().collect(),
            rate: BridgeRate::default(),
        };
        (bus, job)
    };
    // Nothing over it: pressed.
    let (bus, job) = setup(&|_| {});
    let out = run(&bus, job, Risk::Change, Instant::now()).await.unwrap();
    assert!(
        matches!(out, Some(PapInvokeOutcome::Done { .. })),
        "{out:?}"
    );
    // The other site's frame drawn over its middle: refused, not pressed.
    let cover = |r: &mut FixtureAtspi| {
        let frame = r.find("internal frame", "").unwrap();
        r.edit(&frame, false, |raw| {
            raw.rel_extents = Some(Rect {
                x: 10.0,
                y: 25.0,
                width: 400.0,
                height: 30.0,
            });
        });
    };
    let (bus, job) = setup(&cover);
    let out = run(&bus, job, Risk::Change, Instant::now()).await.unwrap();
    assert_eq!(
        out,
        Some(PapInvokeOutcome::Refused(
            pikko_agent::computer::pap::COVERED.into()
        ))
    );
    assert!(bus.tree.lock().unwrap().reader_mut().acted.is_empty());
    // Firefox answers with the page alone at first: asked again, pressed.
    let (bus, job) = setup(&|r: &mut FixtureAtspi| r.blind_hit_test(2));
    let out = run(&bus, job, Risk::Change, Instant::now()).await.unwrap();
    assert!(
        matches!(out, Some(PapInvokeOutcome::Done { .. })),
        "{out:?}"
    );
    // ... and never anything else: it couldn't be checked.
    let (bus, job) = setup(&|r: &mut FixtureAtspi| r.blind_hit_test(u32::MAX));
    let out = run(&bus, job, Risk::Change, Instant::now()).await.unwrap();
    assert_eq!(
        out,
        Some(PapInvokeOutcome::Refused(
            pap::invoke::CANT_CHECK_TOP.into()
        ))
    );
    assert!(bus.tree.lock().unwrap().reader_mut().acted.is_empty());
    // The hit test fails: refused, for agentd to ask; after the yes, pressed.
    let (bus, job) = setup(&|r: &mut FixtureAtspi| r.fail_hit_test());
    let out = run(&bus, job.clone(), Risk::Change, Instant::now())
        .await
        .unwrap();
    assert_eq!(
        out,
        Some(PapInvokeOutcome::Refused(
            pap::invoke::CANT_CHECK_TOP.into()
        ))
    );
    assert!(bus.tree.lock().unwrap().reader_mut().acted.is_empty());
    let job = BridgeJob {
        unchecked_ok: true,
        ..job
    };
    let out = run(&bus, job, Risk::Change, Instant::now()).await.unwrap();
    assert!(
        matches!(out, Some(PapInvokeOutcome::Done { .. })),
        "{out:?}"
    );
}
