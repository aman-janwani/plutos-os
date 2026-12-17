//! The calls between the bar's page and the app (`calls.rs`): their JSON
//! shapes, that the mirrored types read `pikko-ipc`'s JSON and the other way
//! round, and that the TypeScript in `desktop/ui/src/gen/mac` is current.
//! `cargo test -p plutos-mac` regenerates it; commit what changes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use plutos_mac::calls::{
    AppProblem, AskRow, Folder, ListFile, ListGroup, MacCall, MacEvent, Page, PageChange, PageFile,
    PageJob, PageReply, PageState, PageTrouble, Where,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use ts_rs::{Config, TS};
use uuid::Uuid;

fn call(v: serde_json::Value) -> MacCall {
    serde_json::from_value(v).unwrap()
}

#[test]
fn calls_have_the_agreed_shapes() {
    assert_eq!(call(json!({"call": "ready"})), MacCall::Ready);
    assert_eq!(call(json!({"call": "close"})), MacCall::Close);
    assert_eq!(
        call(json!({"call": "resize", "height": 212})),
        MacCall::Resize { height: 212 }
    );
    assert_eq!(
        call(json!({"call": "keys_ready", "opening": 3})),
        MacCall::KeysReady { opening: 3 }
    );
    assert_eq!(
        call(json!({"call": "search", "seq": 7, "query": "rental"})),
        MacCall::Search {
            seq: 7,
            query: "rental".into()
        }
    );
    assert_eq!(
        call(json!({"call": "open", "token": "t1", "in_finder": true})),
        MacCall::Open {
            token: "t1".into(),
            in_finder: true
        }
    );
    assert_eq!(
        call(json!({"call": "start", "job": {"job": "tidy", "folder": "downloads"}})),
        MacCall::Start {
            job: PageJob::Tidy {
                folder: Folder::Downloads
            }
        }
    );
    assert_eq!(
        call(json!({"call": "start", "job": {"job": "question", "text": "hi", "place": "cloud"}})),
        MacCall::Start {
            job: PageJob::Question {
                text: "hi".into(),
                place: Where::Cloud
            }
        }
    );
    assert_eq!(
        call(json!({"call": "show", "page": "history"})),
        MacCall::Show {
            page: Page::History
        }
    );
    assert_eq!(
        call(json!({"call": "set_folders", "folders": ["downloads", "desktop"]})),
        MacCall::SetFolders {
            folders: vec![Folder::Downloads, Folder::Desktop]
        }
    );
    assert_eq!(
        call(json!({"call": "set_cap", "usd": 5.5})),
        MacCall::SetCap { usd: 5.5 }
    );
    for (name, want) in [
        ("try_again", MacCall::TryAgain),
        ("stop_homebrew", MacCall::StopHomebrew),
        ("save_report", MacCall::SaveReport),
        ("open_privacy", MacCall::OpenPrivacy),
        ("check_updates", MacCall::CheckUpdates),
        ("remove_data", MacCall::RemoveData),
        ("finish_welcome", MacCall::FinishWelcome),
        ("history", MacCall::History),
    ] {
        assert_eq!(call(json!({ "call": name })), want, "{name}");
    }
}

/// A page can't make up a call or add a field the app doesn't know.
#[test]
fn unknown_calls_and_fields_are_refused() {
    for bad in [
        json!({"call": "run_command", "cmd": "ls"}),
        json!({"call": "open", "token": "t", "in_finder": false, "path": "/etc"}),
        json!({"call": "search", "seq": 1}),
        json!({"call": "resize", "height": -1}),
    ] {
        assert!(
            serde_json::from_value::<MacCall>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn events_have_the_agreed_shapes() {
    let found = MacEvent::Found {
        seq: 2,
        files: vec![PageFile {
            token: "t1".into(),
            name: "Rental contract 2026.docx".into(),
            folder: "Documents".into(),
        }],
        ready: true,
        refused: vec![Folder::Documents],
        ask: Some(AskRow::Question {
            place: Some(Where::Device),
        }),
    };
    assert_eq!(
        serde_json::to_value(&found).unwrap(),
        json!({
            "event": "found", "seq": 2,
            "files": [{"token": "t1", "name": "Rental contract 2026.docx", "folder": "Documents"}],
            "ready": true, "refused": ["documents"],
            "ask": {"kind": "question", "place": "device"},
        })
    );
    assert_eq!(
        serde_json::to_value(MacEvent::Opened { opening: 4 }).unwrap(),
        json!({"event": "opened", "opening": 4})
    );
    assert_eq!(
        serde_json::to_value(MacEvent::Trouble {
            trouble: PageTrouble::WontStart
        })
        .unwrap(),
        json!({"event": "trouble", "trouble": "wont_start"})
    );
    assert_eq!(
        serde_json::to_value(MacEvent::Note { text: "x".into() }).unwrap(),
        json!({"event": "note", "text": "x"})
    );
}

/// A file reaches the page as a token, a name and a folder: never a path.
#[test]
fn a_page_file_has_no_path() {
    let v = serde_json::to_value(PageFile {
        token: "t".into(),
        name: "n".into(),
        folder: "Documents/House".into(),
    })
    .unwrap();
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["folder", "name", "token"]);
}

/// `value`'s JSON read as `B` and written again is the same JSON.
fn same_shape<A: Serialize, B: Serialize + DeserializeOwned>(value: &A) {
    let a = serde_json::to_value(value).unwrap();
    let b: B = serde_json::from_value(a.clone()).unwrap();
    assert_eq!(serde_json::to_value(&b).unwrap(), a);
}

/// Both ways, so the app can convert with serde_json.
fn mirrors<A: Serialize + DeserializeOwned, B: Serialize + DeserializeOwned>(a: &A, b: &B) {
    same_shape::<A, B>(a);
    same_shape::<B, A>(b);
}

#[test]
fn mirrored_types_read_pikko_ipcs_json() {
    use pikko_ipc as ipc;
    for f in ipc::Folder::ALL {
        same_shape::<_, Folder>(&f);
    }
    for w in [pikko_ipc::Where::Device, pikko_ipc::Where::Cloud] {
        same_shape::<_, Where>(&w);
    }
    for row in [
        ipc::AskRow::Tidy {
            folder: ipc::Folder::Desktop,
        },
        ipc::AskRow::Write { place: None },
        ipc::AskRow::Question {
            place: Some(pikko_ipc::Where::Cloud),
        },
    ] {
        same_shape::<_, AskRow>(&row);
    }
    for job in [
        ipc::AppJob::Tidy {
            folder: ipc::Folder::Downloads,
        },
        ipc::AppJob::Write {
            text: "street party".into(),
            place: pikko_ipc::Where::Cloud,
        },
        ipc::AppJob::Question {
            text: "why".into(),
            place: pikko_ipc::Where::Device,
        },
    ] {
        same_shape::<_, PageJob>(&job);
    }
    let problems: Vec<ipc::AppProblem> = serde_json::from_value(json!([
        "no_key",
        "key_refused",
        "monthly_limit",
        "offline",
        "this_mac_only",
        "keychain",
        "out_of_credit",
        "cloud_busy",
        "bad_answer",
        "no_local_model",
        "place_changed",
        "folder_refused",
        "disk_full",
        "busy",
        "list_expired",
        "save_failed",
        "not_here"
    ]))
    .unwrap();
    assert!(!problems.contains(&ipc::AppProblem::Other));
    for p in &problems {
        same_shape::<_, AppProblem>(p);
    }
    // One a newer agentd knows is Other here too.
    assert_eq!(
        serde_json::from_value::<AppProblem>(json!("new_thing")).unwrap(),
        AppProblem::Other
    );
    mirrors(
        &ipc::ListGroup {
            folder: "Downloads/PDFs".into(),
            words: "23 PDFs".into(),
            count: 23,
        },
        &ListGroup {
            folder: "Downloads/PDFs".into(),
            words: "23 PDFs".into(),
            count: 23,
        },
    );
    mirrors(
        &ipc::ListFile {
            name: "bill.pdf".into(),
            group: 0,
        },
        &ListFile {
            name: "bill.pdf".into(),
            group: 0,
        },
    );
}

/// Every reply but `Done` (whose files become tokens) and the two that have
/// their own events reads the same as agentd's.
#[test]
fn page_replies_mirror_app_replies() {
    use pikko_ipc as ipc;
    let id = Uuid::from_u128(1);
    let approval = Uuid::from_u128(2);
    for r in [
        ipc::AppReply::Step {
            id,
            steps: vec!["Asked your cloud model".into()],
            now: 0,
            place: pikko_ipc::Where::Cloud,
        },
        ipc::AppReply::Asking {
            id,
            approval,
            summary: "I'll move 41 files.".into(),
            button: "Move 41 files".into(),
            groups: vec![ipc::ListGroup {
                folder: "Downloads/PDFs".into(),
                words: "23 PDFs".into(),
                count: 23,
            }],
            note: String::new(),
        },
        ipc::AppReply::List {
            approval,
            files: vec![ipc::ListFile {
                name: "a.pdf".into(),
                group: 0,
            }],
        },
        ipc::AppReply::Answer {
            id,
            text: "Yes.".into(),
            place: pikko_ipc::Where::Device,
        },
        ipc::AppReply::Stopped {
            id,
            message: "Stopped.".into(),
            change_id: Some(approval),
        },
        ipc::AppReply::Problem {
            id: None,
            problem: ipc::AppProblem::FolderRefused,
            message: "No.".into(),
            folder: Some(ipc::Folder::Documents),
        },
        ipc::AppReply::Ok,
    ] {
        same_shape::<_, PageReply>(&r);
    }
    // Done: the same, with files as tokens, names and folders.
    let done = PageReply::Done {
        id,
        message: "Done. 41 files moved.".into(),
        detail: "Your Downloads folder is sorted into 3 folders".into(),
        change_id: Some(approval),
        files: vec![PageFile {
            token: "t".into(),
            name: "Letter.docx".into(),
            folder: "Documents".into(),
        }],
        place: Where::Device,
    };
    let v = serde_json::to_value(&done).unwrap();
    assert_eq!(v["reply"], "done");
    assert_eq!(v["files"][0]["token"], "t");
}

#[test]
fn page_state_is_app_state_and_the_apps_own() {
    let s: PageState = serde_json::from_value(json!({
        "folders": null, "question": "device", "write": null, "write_problem": "no_key",
        "device_only": false, "cloud_key": false, "cap_usd_per_month": 5.0, "running": null,
        "hotkey": "alt+space", "login": false, "features": ["app"], "updates": true,
    }))
    .unwrap();
    assert_eq!(s.folders, None);
    assert_eq!(s.question, Some(Where::Device));
    assert_eq!(s.write_problem, Some(AppProblem::NoKey));
    assert_eq!(s.features, ["app"]);
    let c: PageChange = serde_json::from_value(json!({
        "at_unix": 1_797_500_000u64, "summary": "Tidied Downloads", "undoable": true,
        "change_id": null, "by": null,
    }))
    .unwrap();
    assert!(c.undoable);
}

/// `PageState` is agentd's `AppState` with the app's own four fields: read
/// from a real `AppState`, it says the same, and it has no other field.
#[test]
fn page_state_mirrors_app_state() {
    let app = pikko_ipc::AppState {
        folders: Some(vec![
            pikko_ipc::Folder::Downloads,
            pikko_ipc::Folder::Desktop,
        ]),
        question: Some(pikko_ipc::Where::Device),
        write: None,
        write_problem: Some(pikko_ipc::AppProblem::NoKey),
        device_only: true,
        cloud_key: false,
        cap_usd_per_month: 7.5,
        running: Some(Uuid::from_u128(3)),
    };
    let mut v = serde_json::to_value(&app).unwrap();
    let ours = json!({"hotkey": "alt+space", "login": true, "features": ["app"], "updates": false});
    for (k, x) in ours.as_object().unwrap() {
        assert!(v.get(k).is_none(), "AppState now has {k}");
        v[k] = x.clone();
    }
    let page: PageState = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(serde_json::to_value(&page).unwrap(), v);
    assert_eq!(page.running, Some(Uuid::from_u128(3)));
}

// ------------------------------------------------------ generated types

fn committed_gen_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop/ui/src/gen/mac")
}

fn read_dir_files(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_file() {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            out.insert(name, std::fs::read_to_string(&p).unwrap());
        }
    }
    out
}

/// `text` with its `import` lines in order: ts-rs writes them in a different
/// order from run to run.
fn imports_sorted(text: &str) -> String {
    let (mut imports, rest): (Vec<&str>, Vec<&str>) =
        text.lines().partition(|l| l.starts_with("import "));
    imports.sort_unstable();
    imports.extend(rest);
    imports.join("\n")
}

/// The committed TypeScript is exactly what the Rust types make now: no
/// stale, missing or changed file.
#[test]
fn bindings_are_current() {
    // `export_to` is "../../../desktop/ui/src/gen/mac/" from the export
    // base, so a base three levels below `<tmp>` puts them in
    // `<tmp>/desktop/ui/src/gen/mac`.
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mac_bindings_are_current");
    let _ = std::fs::remove_dir_all(&tmp);
    let cfg = Config::new().with_out_dir(tmp.join("a/b/bindings"));
    MacCall::export_all(&cfg).unwrap();
    MacEvent::export_all(&cfg).unwrap();

    let fresh = read_dir_files(&tmp.join("desktop/ui/src/gen/mac"));
    let committed = read_dir_files(&committed_gen_dir());
    assert!(!fresh.is_empty());
    assert_eq!(
        fresh.keys().collect::<Vec<_>>(),
        committed.keys().collect::<Vec<_>>(),
        "desktop/ui/src/gen/mac is out of date: run `cargo test -p plutos-mac` and commit it"
    );
    for (name, text) in &fresh {
        assert_eq!(
            imports_sorted(text),
            imports_sorted(&committed[name]),
            "desktop/ui/src/gen/mac/{name} is out of date: run `cargo test -p plutos-mac` and commit it"
        );
    }
}

/// JSON.parse makes numbers, never bigints: no type the page reads may use
/// one (ts-rs writes u64 as bigint unless told otherwise).
#[test]
fn no_page_type_uses_bigint() {
    let committed = read_dir_files(&committed_gen_dir());
    assert!(!committed.is_empty());
    for (name, text) in committed {
        assert!(!text.contains("bigint"), "gen/mac/{name}: {text}");
    }
    assert!(!MacCall::inline(&Config::new()).contains("bigint"));
    assert!(!MacEvent::inline(&Config::new()).contains("bigint"));
}
