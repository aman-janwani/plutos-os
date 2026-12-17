//! Sheets reloads, asks or refuses to save when its file changes underneath it (agent mode
//! design 3.3), and tells agentd the file is open.
use std::path::{Path, PathBuf};

use pikko_app_bridge::roots::Roots;
use pikko_apps_core::drafts::DraftStore;
use pikko_doc::editing::{EditorLocks, LockState};
use pikko_office::SheetsModule;

struct Home(PathBuf);
impl Home {
    fn new(tag: &str) -> Home {
        let p = std::fs::canonicalize(std::env::temp_dir())
            .expect("temp dir")
            .join(format!(
                "pikko-office-reload-sheets-{tag}-{}",
                std::process::id()
            ));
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
    fn sheets(&self, agent_mode: bool) -> std::sync::Arc<SheetsModule> {
        SheetsModule::new_with_agent_mode(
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
    /// A workbook file whose A1 holds `value`, written by a module of its own (the
    /// "something else").
    fn book(&self, name: &str, value: &str) -> PathBuf {
        let f = self.0.join(name);
        let other = SheetsModule::new_with_agent_mode(
            self.0.join("other/drafts"),
            std::process::id(),
            0,
            PathBuf::from("/nonexistent"),
            false,
        );
        let book = id_of(&other.new_book(9).unwrap());
        other.set_cell(9, book, 0, 0, 0, value).unwrap();
        other.choose_target(9, book, f.clone()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        other.save(9, book, &self.roots()).unwrap();
        f
    }
}

/// What an open's reply calls the workbook.
fn id_of(reply: &serde_json::Value) -> u32 {
    reply["book"].as_u64().unwrap() as u32
}

fn alive(_: u32, _: u64) -> bool {
    true
}

/// The cells the window draws, as text.
fn cells(m: &SheetsModule) -> String {
    m.window(1, 0, 0, 5, 0, 5).unwrap().to_string()
}

#[test]
fn an_open_workbook_is_announced_to_agentd() {
    let h = Home::new("announce");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    m.open(1, &f, &h.roots()).unwrap();
    assert!(matches!(
        h.locks().status(&f, &alive),
        LockState::Open { unsaved: false, .. }
    ));
}

#[test]
fn a_change_from_outside_with_nothing_unsaved_reloads() {
    let h = Home::new("reload");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    m.open(1, &f, &h.roots()).unwrap();
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "same");
    h.book("a.pikkosheet", "four hundred and two");
    let r = m.look(1, &h.roots()).unwrap();
    assert_eq!(r["state"], "reloaded");
    assert!(cells(&m).contains("four hundred and two"), "{r}");
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "same");
}

#[test]
fn a_change_from_outside_with_unsaved_edits_asks_and_blocks_saving() {
    let h = Home::new("ask");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    let book = id_of(&m.open(1, &f, &h.roots()).unwrap());
    m.set_cell(1, book, 0, 1, 0, "mine").unwrap();
    h.book("a.pikkosheet", "theirs");
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "ask");
    assert!(matches!(
        h.locks().status(&f, &alive),
        LockState::Open { unsaved: true, .. }
    ));
    let before = std::fs::read(&f).unwrap();
    let e = m.save(1, book, &h.roots()).unwrap_err();
    assert!(e.starts_with("changed_outside"), "{e}");
    assert_eq!(std::fs::read(&f).unwrap(), before);
}

#[test]
fn keeping_mine_lets_the_save_through_and_taking_theirs_loads_the_file() {
    let h = Home::new("choose");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    let book = id_of(&m.open(1, &f, &h.roots()).unwrap());
    m.set_cell(1, book, 0, 1, 0, "mine").unwrap();
    h.book("a.pikkosheet", "theirs");
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "ask");
    m.keep_mine(1, book).unwrap();
    m.save(1, book, &h.roots()).unwrap();
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "same");

    m.set_cell(1, book, 0, 1, 0, "mine again").unwrap();
    h.book("a.pikkosheet", "theirs again");
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "ask");
    let r = m.take_theirs(1, &h.roots()).unwrap();
    assert!(cells(&m).contains("theirs again"), "{r}");
    assert!(!cells(&m).contains("mine again"));
    let _ = r;
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "same");
}

#[test]
fn our_own_save_is_not_an_outside_change() {
    let h = Home::new("own");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    let book = id_of(&m.open(1, &f, &h.roots()).unwrap());
    m.set_cell(1, book, 0, 1, 0, "mine").unwrap();
    m.save(1, book, &h.roots()).unwrap();
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "same");
}

#[test]
fn a_file_that_goes_away_is_reported() {
    let h = Home::new("gone");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    m.open(1, &f, &h.roots()).unwrap();
    std::fs::remove_file(&f).unwrap();
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "gone");
}

#[test]
fn with_agent_mode_off_nothing_is_watched_or_recorded() {
    let h = Home::new("off");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(false);
    let book = id_of(&m.open(1, &f, &h.roots()).unwrap());
    assert_eq!(h.locks().status(&f, &alive), LockState::Free);
    h.book("a.pikkosheet", "theirs");
    assert_eq!(m.look(1, &h.roots()).unwrap()["state"], "off");
    m.save(1, book, &h.roots()).unwrap();
}

#[test]
fn opening_another_workbook_in_the_window_lets_go_of_the_first() {
    let h = Home::new("release");
    let a = h.book("a.pikkosheet", "1");
    let b = h.book("b.pikkosheet", "2");
    let m = h.sheets(true);
    m.open(1, &a, &h.roots()).unwrap();
    m.open(1, &b, &h.roots()).unwrap();
    assert_eq!(h.locks().status(&a, &alive), LockState::Free);
    assert!(matches!(
        h.locks().status(&b, &alive),
        LockState::Open { .. }
    ));
    let _ = Path::new("");
}

#[test]
fn opening_a_recovered_workbook_lets_go_of_the_file_before_it() {
    let h = Home::new("recovered");
    let f = h.book("a.pikkosheet", "1");
    let m = h.sheets(true);
    // Text a program that is gone kept.
    let book = id_of(&m.new_book(2).unwrap());
    m.set_cell(2, book, 0, 0, 0, "kept").unwrap();
    m.autosave(2, book).unwrap();
    let drafts = h.0.join("state/drafts");
    let (pid, gone) = (std::process::id(), u32::MAX - 1);
    let kept = DraftStore::new(&drafts, "sheets", pid, 0)
        .read(&format!("w{pid}-2"))
        .unwrap();
    DraftStore::new(&drafts, "sheets", gone, 1)
        .write("w0-1", &kept.text, 1)
        .unwrap();

    m.open(1, &f, &h.roots()).unwrap();
    assert_eq!(m.recover_take(1).unwrap()["name"], "Recovered workbook");
    assert!(cells(&m).contains("kept"));
    assert_eq!(h.locks().status(&f, &alive), LockState::Free);
}
