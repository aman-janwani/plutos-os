//! Notes' calls on the host's path, without a window: routed, decoded only
//! in their exact shape, then answered by the app.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use pikko_notes::{IDLE_COMMIT, Notes, NotesCall, NotesCore, NotesSummary};
use pikko_shell_core::agent::AgentClient;
use plutos_app::from_value_exact;
use plutos_app::testing::{Harness, call_rule_problems};
use serde_json::{Value, json};
use ts_rs::TS;

const OWNS: &[&str] = &["notes"];
const NOTE_ID: &str = "00000000-0000-0000-0000-0000000000a1";

/// What waits to run later (the 2 s commit), run when a test says.
type Waiting = Rc<RefCell<Vec<(Duration, Box<dyn FnOnce()>)>>>;

/// Notes on folders under `dir`, with no agentd, at Unix second 1000.
fn notes(dir: &Path, waiting: &Waiting) -> Harness {
    let now = Rc::new(Cell::new(1_000));
    let core = NotesCore::open(
        &dir.join("notes"),
        &dir.join("drafts"),
        1,
        7,
        &|p, _| p == 1,
        Box::new(move || now.get()),
    )
    .map_err(|e| e.to_string());
    let waiting = Rc::clone(waiting);
    let app = Notes::with(
        core,
        AgentClient::new(dir.join("no-agentd.sock")),
        move |after, then| waiting.borrow_mut().push((after, then)),
    );
    Harness::new(app, OWNS)
}

fn call(name: &str, args: &str) -> String {
    format!(r#"{{"id":7,"body":{{"call":"{name}","args":{args}}}}}"#)
}

fn ok(h: &Harness, raw: &str) -> Value {
    let r = h.call(raw);
    assert_eq!(r["err"], Value::Null, "{raw}: {r}");
    r["ok"].clone()
}

#[test]
fn notes_answers_its_own_calls() {
    let t = tempfile::tempdir().unwrap();
    let waiting = Waiting::default();
    let h = notes(t.path(), &waiting);

    let list = ok(&h, r#"{"id":1,"body":{"call":"notes_list"}}"#);
    assert_eq!(list, json!({ "notes": [], "recovered": [] }));
    let note = ok(&h, r#"{"id":2,"body":{"call":"notes_new"}}"#);
    let id = note["id"].as_str().unwrap().to_owned();
    assert_eq!(note["body"], "");

    // A draft is kept, and committed 2 s later, which the page hears.
    let draft = call(
        "notes_draft",
        &format!(r#"{{"id":"{id}","body":"milk\n- [ ] eggs"}}"#),
    );
    assert_eq!(ok(&h, &draft), Value::Null);
    let later: Vec<_> = waiting.borrow_mut().drain(..).collect();
    assert_eq!(later.len(), 1);
    assert!(h.events().is_empty());
    for (after, then) in later {
        assert_eq!(after, IDLE_COMMIT);
        then();
    }
    assert_eq!(
        h.events(),
        [("saved".to_owned(), json!({ "id": id, "at": 1_000 }))]
    );
    let got = ok(&h, &call("notes_get", &format!(r#"{{"id":"{id}"}}"#)));
    assert_eq!(got["body"], "milk\n- [ ] eggs");

    let toggled = ok(
        &h,
        &call("notes_toggle_item", &format!(r#"{{"id":"{id}","line":1}}"#)),
    );
    assert_eq!(toggled["body"], "milk\n- [x] eggs");
    let saved = ok(
        &h,
        &call(
            "notes_save",
            &format!(r#"{{"id":"{id}","body":"milk","pinned":true}}"#),
        ),
    );
    assert_eq!((&saved["body"], &saved["pinned"]), (&json!("milk"), &json!(true)));

    ok(&h, &call("notes_delete", &format!(r#"{{"id":"{id}"}}"#)));
    let list = ok(&h, r#"{"id":3,"body":{"call":"notes_list"}}"#);
    assert_eq!(list["notes"], json!([]));
    ok(&h, &call("notes_restore", &format!(r#"{{"id":"{id}"}}"#)));
    let list = ok(&h, r#"{"id":4,"body":{"call":"notes_list"}}"#);
    assert_eq!(list["notes"][0]["title"], "milk");

    // No agentd here: Summarise says so in words, and nothing else happens.
    let summary = ok(&h, &call("notes_summarise", &format!(r#"{{"id":"{id}"}}"#)));
    assert_eq!(summary["kind"], "down", "{summary}");
}

#[test]
fn what_was_typed_is_kept_when_the_window_closes() {
    let t = tempfile::tempdir().unwrap();
    let waiting = Waiting::default();
    let h = notes(t.path(), &waiting);
    let id = ok(&h, r#"{"id":1,"body":{"call":"notes_new"}}"#)["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let blank = ok(&h, r#"{"id":2,"body":{"call":"notes_new"}}"#)["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &h,
        &call("notes_draft", &format!(r#"{{"id":"{id}","body":"call mum"}}"#)),
    );
    // Hidden: committed, and the blank note stays.
    h.flush(false);
    let list = ok(&h, r#"{"id":3,"body":{"call":"notes_list"}}"#);
    let titles: Vec<_> = list["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap().to_owned())
        .collect();
    assert!(titles.contains(&"call mum".to_owned()), "{list}");
    assert_eq!(titles.len(), 2, "{list}");
    // The last window closes: the note nobody typed into goes.
    h.flush(true);
    let list = ok(&h, r#"{"id":4,"body":{"call":"notes_list"}}"#);
    assert_eq!(list["notes"].as_array().unwrap().len(), 1, "{list}");
    let gone = h.call(&call("notes_get", &format!(r#"{{"id":"{blank}"}}"#)));
    assert_eq!(gone["err"], "That note isn't there any more.");
    // The timer that comes after finds nothing left to commit.
    for (_, then) in waiting.borrow_mut().drain(..) {
        then();
    }
    assert!(h.events().is_empty());
}

#[test]
fn a_folder_that_cant_be_opened_answers_every_call_with_why() {
    let t = tempfile::tempdir().unwrap();
    let app = Notes::with(
        Err("Notes can't open its folder: no".to_owned()),
        AgentClient::new(t.path().join("no-agentd.sock")),
        |_, _| {},
    );
    let h = Harness::new(app, OWNS);
    let r = h.call(r#"{"id":1,"body":{"call":"notes_list"}}"#);
    assert_eq!(r["err"], "Notes can't open its folder: no");
    h.flush(true);
}

#[test]
fn notes_calls_decode_in_their_exact_shape_and_are_the_notes_namespace() {
    let ok = [
        json!({"call": "notes_list"}),
        json!({"call": "notes_get", "args": {"id": NOTE_ID}}),
        json!({"call": "notes_new"}),
        json!({"call": "notes_draft", "args": {"id": NOTE_ID, "body": "milk\n- [ ] eggs"}}),
        json!({"call": "notes_save", "args": {"id": NOTE_ID, "body": "milk", "pinned": true}}),
        json!({"call": "notes_delete", "args": {"id": NOTE_ID}}),
        json!({"call": "notes_restore", "args": {"id": NOTE_ID}}),
        json!({"call": "notes_summarise", "args": {"id": NOTE_ID}}),
        json!({"call": "notes_cloud_choice", "args": {"choice": "never"}}),
        json!({"call": "notes_toggle_item", "args": {"id": NOTE_ID, "line": 2}}),
    ];
    for body in &ok {
        let c: NotesCall = from_value_exact(body).unwrap_or_else(|e| panic!("{body}: {e:?}"));
        assert_eq!(plutos_app::Call::namespace(&c), "notes", "{body}");
    }
}

#[test]
fn notes_calls_refuse_extras_paths_and_bad_ids() {
    let t = tempfile::tempdir().unwrap();
    let h = notes(t.path(), &Waiting::default());
    let bad = [
        // a path where an id goes, an unknown field, a negative line, a float line
        call("notes_get", r#"{"id":"../../etc/passwd"}"#),
        call(
            "notes_get",
            &format!(r#"{{"id":"{NOTE_ID}","path":"/etc"}}"#),
        ),
        call(
            "notes_toggle_item",
            &format!(r#"{{"id":"{NOTE_ID}","line":-1}}"#),
        ),
        call(
            "notes_toggle_item",
            &format!(r#"{{"id":"{NOTE_ID}","line":1.5}}"#),
        ),
        call("notes_draft", &format!(r#"{{"id":"{NOTE_ID}","body":5}}"#)),
        call(
            "notes_save",
            &format!(r#"{{"id":"{NOTE_ID}","body":"x","pinned":"yes"}}"#),
        ),
        call("notes_cloud_choice", r#"{"choice":"maybe"}"#),
        r#"{"id":7,"body":{"call":"notes_list","args":{}}}"#.to_owned(),
        r#"{"id":7,"body":{"call":"notes_shred"}}"#.to_owned(),
    ];
    for raw in &bad {
        assert_eq!(h.call(raw)["err"], "I didn't understand that request.", "{raw}");
    }
    // Only Office names a tab.
    let tab = format!(r#"{{"id":7,"body":{{"call":"notes_get","args":{{"id":"{NOTE_ID}"}}}},"tab":0}}"#);
    assert_eq!(h.call(&tab)["err"], "I didn't understand that request.");
}

#[test]
fn notes_may_not_call_the_agent_or_files() {
    let t = tempfile::tempdir().unwrap();
    let h = notes(t.path(), &Waiting::default());
    for raw in [
        call("agent_ask", r#"{"text":"summarise"}"#),
        r#"{"id":7,"body":{"call":"files_places"}}"#.to_owned(),
        r#"{"id":7,"body":{"call":"calc_grouping"}}"#.to_owned(),
        r#"{"id":7,"body":{"call":"monitor_view"}}"#.to_owned(),
    ] {
        assert_eq!(h.call(&raw)["err"], "This app can't do that.", "{raw}");
    }
}

#[test]
fn its_calls_keep_the_call_rules() {
    assert_eq!(call_rule_problems::<NotesCall>(), Vec::<String>::new());
}

/// The summary's `place` is `pikko_ipc::Where`, written out for TypeScript:
/// the strings there are serde's.
#[test]
fn the_summarys_place_is_where_as_serde_writes_it() {
    let decl = NotesSummary::decl(&ts_rs::Config::new());
    assert!(
        decl.contains(r#"place: "device" | "cloud" | null"#),
        "{decl}"
    );
    use pikko_ipc::Where;
    // A new kind of place fails here first.
    for place in [Where::Device, Where::Cloud] {
        let word = match place {
            Where::Device => "device",
            Where::Cloud => "cloud",
        };
        assert_eq!(json!(place), json!(word));
    }
}
