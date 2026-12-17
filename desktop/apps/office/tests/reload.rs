//! Docs reloads, asks or refuses to save when its file changes underneath it (agent mode
//! design 3.3 and build order 3), and tells agentd the file is open.
use std::path::{Path, PathBuf};

use pikko_app_bridge::roots::Roots;
use pikko_doc::editing::{EditorLocks, LockState};
use pikko_doc::{Body, Container, Kind, save};
use pikko_office::DocsModule;
use pikko_office::docs::blank;
use serde_json::Value;

struct Home(PathBuf);
impl Home {
    fn new(tag: &str) -> Home {
        let p = std::fs::canonicalize(std::env::temp_dir())
            .expect("temp dir")
            .join(format!("pikko-office-reload-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("make home");
        Home(p)
    }
    fn roots(&self) -> Roots {
        Roots {
            home: self.0.clone(),
            drives: vec![],
        }
    }
    fn docs(&self, agent_mode: bool) -> std::sync::Arc<DocsModule> {
        DocsModule::new_with_agent_mode(
            self.0.join("state/drafts"),
            std::process::id(),
            0,
            PathBuf::from("/nonexistent"),
            agent_mode,
        )
    }
    fn locks(&self) -> EditorLocks {
        EditorLocks::new(&self.0.join("state"))
    }
}

fn plutos_file(path: &Path, title: &str) {
    let mut d = blank();
    d.title = title.to_owned();
    let c = Container {
        kind: Kind::Doc,
        body: Body::Doc(d),
        assets: Default::default(),
    };
    std::fs::write(path, save(&c).unwrap()).unwrap();
}

fn alive(_: u32, _: u64) -> bool {
    true
}

fn title_of(m: &DocsModule, reply: &Value) -> String {
    let key = reply["body_url"]
        .as_str()
        .unwrap()
        .strip_prefix("pikko://app/")
        .unwrap();
    let (bytes, _) = m.content(key).unwrap();
    let s = String::from_utf8(bytes).unwrap();
    // The title is somewhere in the JSON text the script carries.
    let at = s.find("title").unwrap();
    s[at..].split("\\\"").nth(2).unwrap().to_owned()
}

/// Writes a different file over `path` so its time and bytes both move.
fn outside_edit(path: &Path, title: &str) {
    std::thread::sleep(std::time::Duration::from_millis(20));
    plutos_file(path, title);
}

#[test]
fn an_open_file_is_announced_to_agentd() {
    let h = Home::new("announce");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    m.open(1, &f, &h.roots()).unwrap();
    assert!(matches!(
        h.locks().status(&f, &alive),
        LockState::Open { unsaved: false, .. }
    ));
}

#[test]
fn an_untouched_file_looks_the_same() {
    let h = Home::new("same");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    m.open(1, &f, &h.roots()).unwrap();
    assert_eq!(m.look(1, false, &h.roots()).unwrap()["state"], "same");
}

#[test]
fn a_change_from_outside_with_nothing_unsaved_reloads() {
    let h = Home::new("reload");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    m.open(1, &f, &h.roots()).unwrap();
    outside_edit(&f, "two");
    let r = m.look(1, false, &h.roots()).unwrap();
    assert_eq!(r["state"], "reloaded");
    assert_eq!(title_of(&m, &r), "two");
    assert_eq!(r["saved"], true);
    // What it holds now is what is on disk: the next look is quiet.
    assert_eq!(m.look(1, false, &h.roots()).unwrap()["state"], "same");
}

#[test]
fn a_change_from_outside_with_unsaved_edits_asks_and_blocks_saving() {
    let h = Home::new("ask");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    let doc = id_of(&m.open(1, &f, &h.roots()).unwrap());
    outside_edit(&f, "two");
    assert_eq!(m.look(1, true, &h.roots()).unwrap()["state"], "ask");
    assert!(matches!(
        h.locks().status(&f, &alive),
        LockState::Open { unsaved: true, .. }
    ));
    let before = std::fs::read(&f).unwrap();
    let e = save_text(&m, &h, doc, "mine").unwrap_err();
    assert!(e.starts_with("changed_outside"), "{e}");
    assert_eq!(std::fs::read(&f).unwrap(), before);
}

/// What an open's reply calls the document.
fn id_of(reply: &Value) -> u32 {
    reply["doc"].as_u64().unwrap() as u32
}

fn save_text(m: &DocsModule, h: &Home, doc: u32, title: &str) -> Result<Value, String> {
    let mut d = blank();
    d.title = title.to_owned();
    let text = serde_json::to_string(&d).unwrap();
    let begin = m.save_begin(1, doc, text.len() as u32)?;
    let id = begin["upload"].as_u64().unwrap() as u32;
    m.save_chunk(1, doc, id, 0, &text)?;
    m.save_end(1, doc, id, &h.roots())
}

#[test]
fn keeping_mine_lets_the_next_save_through() {
    let h = Home::new("keep");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    let doc = id_of(&m.open(1, &f, &h.roots()).unwrap());
    outside_edit(&f, "two");
    assert_eq!(m.look(1, true, &h.roots()).unwrap()["state"], "ask");
    m.keep_mine(1, doc).unwrap();
    save_text(&m, &h, doc, "mine").unwrap();
    assert_eq!(m.look(1, false, &h.roots()).unwrap()["state"], "same");
}

#[test]
fn keeping_mine_is_said_of_the_document_it_was_asked_for() {
    let h = Home::new("keep-other");
    let (a, b) = (h.0.join("a.pikkodoc"), h.0.join("b.pikkodoc"));
    plutos_file(&a, "one");
    plutos_file(&b, "one");
    let m = h.docs(true);
    let old = id_of(&m.open(1, &a, &h.roots()).unwrap());
    let now = id_of(&m.open(1, &b, &h.roots()).unwrap());
    outside_edit(&b, "two");
    assert_eq!(
        m.keep_mine(1, old).unwrap_err(),
        "Another document is open here now, so nothing was saved."
    );
    // The change to B is still to be answered.
    assert_eq!(m.look(1, true, &h.roots()).unwrap()["state"], "ask");
    save_text(&m, &h, now, "mine").unwrap_err();
}

#[test]
fn taking_theirs_loads_the_file_as_it_is() {
    let h = Home::new("theirs");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    m.open(1, &f, &h.roots()).unwrap();
    outside_edit(&f, "two");
    assert_eq!(m.look(1, true, &h.roots()).unwrap()["state"], "ask");
    let r = m.take_theirs(1, &h.roots()).unwrap();
    assert_eq!(title_of(&m, &r), "two");
    assert_eq!(m.look(1, false, &h.roots()).unwrap()["state"], "same");
    assert!(matches!(
        h.locks().status(&f, &alive),
        LockState::Open { unsaved: false, .. }
    ));
}

#[test]
fn our_own_save_is_not_an_outside_change() {
    let h = Home::new("own");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    let doc = id_of(&m.open(1, &f, &h.roots()).unwrap());
    save_text(&m, &h, doc, "mine").unwrap();
    assert_eq!(m.look(1, false, &h.roots()).unwrap()["state"], "same");
    // An outside edit after our save is one.
    outside_edit(&f, "two");
    assert_eq!(m.look(1, false, &h.roots()).unwrap()["state"], "reloaded");
}

#[test]
fn a_file_that_goes_away_is_reported_and_kept_in_the_window() {
    let h = Home::new("gone");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(true);
    m.open(1, &f, &h.roots()).unwrap();
    std::fs::remove_file(&f).unwrap();
    assert_eq!(m.look(1, true, &h.roots()).unwrap()["state"], "gone");
}

#[test]
fn with_agent_mode_off_nothing_is_watched_or_recorded() {
    let h = Home::new("off");
    let f = h.0.join("a.pikkodoc");
    plutos_file(&f, "one");
    let m = h.docs(false);
    let doc = id_of(&m.open(1, &f, &h.roots()).unwrap());
    assert_eq!(h.locks().status(&f, &alive), LockState::Free);
    outside_edit(&f, "two");
    assert_eq!(m.look(1, true, &h.roots()).unwrap()["state"], "off");
    // A save goes through exactly as before.
    save_text(&m, &h, doc, "mine").unwrap();
}

#[test]
fn opening_another_file_in_the_window_lets_go_of_the_first() {
    let h = Home::new("release");
    let (a, b) = (h.0.join("a.pikkodoc"), h.0.join("b.pikkodoc"));
    plutos_file(&a, "one");
    plutos_file(&b, "two");
    let m = h.docs(true);
    m.open(1, &a, &h.roots()).unwrap();
    m.open(1, &b, &h.roots()).unwrap();
    assert_eq!(h.locks().status(&a, &alive), LockState::Free);
    assert!(matches!(
        h.locks().status(&b, &alive),
        LockState::Open { .. }
    ));
}
