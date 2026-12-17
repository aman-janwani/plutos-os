//! Wire compatibility with the released 0.3.0 protocol, in both directions.

use pikko_ipc::*;
use uuid::Uuid;

/// Verbatim copies of the 0.3.0 types.
mod v030 {
    use serde::{Deserialize, Serialize};
    use uuid::Uuid;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Tier {
        JustDoesIt,
        AsksFirst,
        Off,
        UserOnly,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum Request {
        Ask { text: String },
        Approve { id: Uuid },
        Decline { id: Uuid },
        Undo,
        History,
        Tiers,
        SetTier { action: String, tier: Tier },
        ClearSafeMode,
        EmptyStaging,
        SetDeviceOnly { on: bool },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    pub struct HistoryItem {
        pub at_unix: u64,
        pub summary: String,
        pub undoable: bool,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    pub struct TierItem {
        pub action: String,
        pub tier: Tier,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", content = "data", rename_all = "snake_case")]
    pub enum Response {
        Done {
            message: String,
        },
        NeedsApproval {
            id: Uuid,
            summary: String,
            details: Vec<String>,
            #[serde(default)]
            not_run: Vec<String>,
        },
        Refused {
            message: String,
        },
        History(Vec<HistoryItem>),
        Tiers(Vec<TierItem>),
        Error {
            message: String,
        },
    }
}

/// The request names of the released 0.4.0 (protocol 4). Only the names
/// matter here: an agentd refuses an unknown `type` before reading the rest,
/// so the fields are left out (and ignored).
mod v040 {
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum Request {
        Ask {},
        Approve {},
        Decline {},
        Undo {},
        History {},
        Tiers {},
        SetTier {},
        ClearSafeMode {},
        EmptyStaging {},
        SetDeviceOnly {},
        Status {},
        Subscribe {},
        SetCloudKey {},
        Invoke {},
        SetJobModel {},
        MadeApps {},
        SummarisePage {},
        SuggestCommand {},
        SetCloudCap {},
        GetPrefs {},
        SetPref {},
        Spend {},
        GroupWindows {},
        Look {},
        Do {},
        Stop {},
        Pending {},
        JobCreate {},
        JobList {},
        JobPause {},
        JobResume {},
        JobDelete {},
        JobRunNow {},
        Snapshot {},
        QuestionDetails {},
        OnBehalf {},
        ReviewOpen {},
        ReviewUndo {},
        ReviewAccept {},
        StopAll {},
    }
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap()
}

#[test]
fn old_client_lines_still_parse() {
    let r: Request = serde_json::from_str(r#"{"type":"undo"}"#).unwrap();
    assert_eq!(r, Request::Undo { change_id: None });
    let r: Request = serde_json::from_str(r#"{"type":"ask","text":"hi"}"#).unwrap();
    assert_eq!(
        r,
        Request::Ask {
            text: "hi".into(),
            stream: false,
            accept: vec![]
        }
    );
}

#[test]
fn new_defaults_serialise_byte_identical_to_v030() {
    let id = Uuid::new_v4();
    let reqs: Vec<(Request, v030::Request)> = vec![
        (
            Request::Ask {
                text: "x".into(),
                stream: false,
                accept: vec![],
            },
            v030::Request::Ask { text: "x".into() },
        ),
        (Request::Approve { id }, v030::Request::Approve { id }),
        (Request::Decline { id }, v030::Request::Decline { id }),
        (Request::Undo { change_id: None }, v030::Request::Undo),
        (Request::History, v030::Request::History),
        (Request::Tiers, v030::Request::Tiers),
        (
            Request::SetTier {
                action: "a.b".into(),
                tier: Tier::AsksFirst,
            },
            v030::Request::SetTier {
                action: "a.b".into(),
                tier: v030::Tier::AsksFirst,
            },
        ),
        (Request::ClearSafeMode, v030::Request::ClearSafeMode),
        (Request::EmptyStaging, v030::Request::EmptyStaging),
        (
            Request::SetDeviceOnly { on: true },
            v030::Request::SetDeviceOnly { on: true },
        ),
    ];
    for (new, old) in &reqs {
        assert_eq!(json(new), json(old));
    }
    let resps: Vec<(Response, v030::Response)> = vec![
        (
            Response::Done {
                message: "m".into(),
                place: None,
                change_id: None,
                result: None,
            },
            v030::Response::Done {
                message: "m".into(),
            },
        ),
        (
            Response::NeedsApproval {
                id,
                summary: "s".into(),
                details: vec!["d".into()],
                not_run: vec!["n".into()],
                approve_label: None,
                place: None,
            },
            v030::Response::NeedsApproval {
                id,
                summary: "s".into(),
                details: vec!["d".into()],
                not_run: vec!["n".into()],
            },
        ),
        (
            Response::Refused {
                message: "r".into(),
                place: None,
            },
            v030::Response::Refused {
                message: "r".into(),
            },
        ),
        (
            Response::History(vec![HistoryItem {
                at_unix: 5,
                summary: "s".into(),
                undoable: true,
                change_id: None,
                kind: None,
                by: None,
            }]),
            v030::Response::History(vec![v030::HistoryItem {
                at_unix: 5,
                summary: "s".into(),
                undoable: true,
            }]),
        ),
        (
            Response::Tiers(vec![TierItem {
                action: "a".into(),
                tier: Tier::Off,
            }]),
            v030::Response::Tiers(vec![v030::TierItem {
                action: "a".into(),
                tier: v030::Tier::Off,
            }]),
        ),
        (
            Response::Error {
                message: "e".into(),
            },
            v030::Response::Error {
                message: "e".into(),
            },
        ),
    ];
    for (new, old) in &resps {
        assert_eq!(json(new), json(old));
    }
}

#[test]
fn v030_client_reads_new_replies() {
    let id = Uuid::new_v4();
    let done = Response::Done {
        message: "ok".into(),
        place: Some(Where::Cloud),
        change_id: Some(Uuid::new_v4()),
        result: None,
    };
    match serde_json::from_str::<v030::Response>(&json(&done)).unwrap() {
        v030::Response::Done { message } => assert_eq!(message, "ok"),
        other => panic!("{other:?}"),
    }
    let ask = Response::NeedsApproval {
        id,
        summary: "s".into(),
        details: vec!["a".into(), "b".into()],
        not_run: vec![],
        approve_label: Some("Send".into()),
        place: Some(Where::Device),
    };
    match serde_json::from_str::<v030::Response>(&json(&ask)).unwrap() {
        v030::Response::NeedsApproval { id: i, details, .. } => {
            assert_eq!(i, id);
            assert_eq!(details, vec!["a".to_string(), "b".to_string()]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn v030_history_decodes_new_history_fields() {
    let h = Response::History(vec![HistoryItem {
        at_unix: 1,
        summary: "s".into(),
        undoable: false,
        change_id: Some(Uuid::new_v4()),
        kind: Some(ChangeKind::Files),
        by: None,
    }]);
    assert!(serde_json::from_str::<v030::Response>(&json(&h)).is_ok());
    let old = json(&v030::Response::History(vec![v030::HistoryItem {
        at_unix: 1,
        summary: "s".into(),
        undoable: true,
    }]));
    match serde_json::from_str::<Response>(&old).unwrap() {
        Response::History(v) => assert_eq!((v[0].change_id, v[0].kind), (None, None)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn where_is_spelled_where_on_the_wire() {
    let done = Response::Done {
        message: "m".into(),
        place: Some(Where::Cloud),
        change_id: None,
        result: None,
    };
    assert!(
        json(&done).contains(r#""where":"cloud""#),
        "{}",
        json(&done)
    );
    let back: Response = serde_json::from_str(&json(&done)).unwrap();
    assert_eq!(back, done);
}

#[test]
fn status_round_trips() {
    let s = Response::Status(StatusInfo {
        protocol: PROTOCOL_VERSION,
        version: "0.4.0".into(),
        device_only: true,
        cloud_configured: false,
        safe_mode: Some("settings damaged".into()),
        locked: false,
        cloud_in_use: true,
        features: vec!["suggest".into(), "file_results".into()],
        cap_usd_per_month: None,
    });
    let back: Response = serde_json::from_str(&json(&s)).unwrap();
    assert_eq!(back, s);
    // Added after the first protocol 2 build: left out when false, and
    // missing means false.
    let without = r#"{"type":"status","data":{"protocol":2,"version":"0.4.0","device_only":false,"cloud_configured":false,"safe_mode":null,"locked":false}}"#;
    match serde_json::from_str::<Response>(without).unwrap() {
        Response::Status(info) => {
            assert!(!info.cloud_in_use);
            assert_eq!(json(&Response::Status(info)), without);
        }
        other => panic!("{other:?}"),
    }
    for r in [
        Request::Status,
        Request::Subscribe,
        Request::SetCloudKey {
            key: SecretString::new("k"),
        },
    ] {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    }
    for r in [
        Response::Working {
            place: Some(Where::Device),
        },
        Response::CloudUse { active: true },
        Response::DeviceOnly { on: false },
        Response::Changed {
            change_id: None,
            summary: "x".into(),
        },
    ] {
        assert_eq!(serde_json::from_str::<Response>(&json(&r)).unwrap(), r);
    }
}

#[test]
fn cloud_key_never_appears_in_debug() {
    let r = Request::SetCloudKey {
        key: SecretString::new("sk-very-secret"),
    };
    assert!(!format!("{r:?}").contains("sk-very-secret"));
    assert!(!format!("{r:#?}").contains("sk-very-secret"));
    // Plain JSON string on the wire, both ways.
    assert_eq!(
        json(&r),
        r#"{"type":"set_cloud_key","key":"sk-very-secret"}"#
    );
    match serde_json::from_str::<Request>(&json(&r)).unwrap() {
        Request::SetCloudKey { key } => assert_eq!(key.expose(), "sk-very-secret"),
        other => panic!("{other:?}"),
    }
}

/// What a 0.3.0 daemon does with new request lines: `ask` with `stream` and `undo`
/// with `change_id` still parse (unknown fields are ignored), so `stream` is silently
/// dropped and a targeted undo becomes a plain undo-latest on an old daemon.
#[test]
fn old_daemon_ignores_new_fields_on_old_requests() {
    let id = Uuid::new_v4();
    let a = json(&Request::Ask {
        text: "hi".into(),
        stream: true,
        accept: vec![],
    });
    assert_eq!(
        serde_json::from_str::<v030::Request>(&a).unwrap(),
        v030::Request::Ask { text: "hi".into() }
    );
    let u = json(&Request::Undo {
        change_id: Some(id),
    });
    assert_eq!(
        serde_json::from_str::<v030::Request>(&u).unwrap(),
        v030::Request::Undo
    );
}

/// A 0.3.0 daemon cannot parse the new request types, so the shell can detect it.
#[test]
fn old_daemon_rejects_new_request_types() {
    for r in [
        Request::Status,
        Request::Subscribe,
        Request::SetCloudKey {
            key: SecretString::new("k"),
        },
    ] {
        assert!(
            serde_json::from_str::<v030::Request>(&json(&r)).is_err(),
            "{r:?}"
        );
    }
}

#[test]
fn new_prefs_requests_round_trip() {
    let reqs = vec![
        Request::GetPrefs,
        Request::Spend,
        Request::SetPref {
            pref: AiPref::CloudModel("openrouter/auto".into()),
        },
        Request::SetPref {
            pref: AiPref::SpendCapUsd(7.5),
        },
        Request::SetPref {
            pref: AiPref::Tone(Tone::Chatty),
        },
        Request::SetPref {
            pref: AiPref::Formality(Formality::Formal),
        },
        Request::SetPref {
            pref: AiPref::AssistantName("Plutos".into()),
        },
        Request::SetPref {
            pref: AiPref::WindowSort(false),
        },
        Request::SetPref {
            pref: AiPref::ShowMeHow(true),
        },
        Request::SetPref {
            pref: AiPref::CloudFolderAdd("/home/a/Docs".into()),
        },
        Request::SetPref {
            pref: AiPref::CloudFolderRemove("/home/a/Docs".into()),
        },
        Request::GroupWindows {
            windows: vec![WindowBrief {
                id: 3,
                app: "firefox".into(),
                title: "News".into(),
            }],
        },
    ];
    for r in reqs {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    }
    assert_eq!(json(&Request::GetPrefs), r#"{"type":"get_prefs"}"#);
    let resps = vec![
        Response::Prefs(PrefsView {
            cloud_model: "m".into(),
            spend_cap_usd: 5.0,
            tone: Tone::Brief,
            formality: Formality::Friendly,
            assistant_name: "Plutos".into(),
            window_sort: true,
            show_me_how: false,
            notes_cloud: Default::default(),
            cloud_folders: vec!["/a".into()],
        }),
        Response::Spend(SpendView {
            month_usd: 0.25,
            cap_usd: 5.0,
            recent: vec![CloudLogItem {
                at_unix: 9,
                model: "m".into(),
                cost_usd: 0.01,
            }],
        }),
        Response::WindowGroups(vec![WindowGroup {
            name: "Work".into(),
            ids: vec![1, 2],
        }]),
    ];
    for r in resps {
        assert_eq!(serde_json::from_str::<Response>(&json(&r)).unwrap(), r);
    }
}

#[test]
fn old_status_without_features_still_parses() {
    let old = r#"{"type":"status","data":{"protocol":2,"version":"0.4.0","device_only":false,"cloud_configured":false,"safe_mode":null,"locked":false}}"#;
    match serde_json::from_str::<Response>(old).unwrap() {
        Response::Status(info) => {
            assert!(info.features.is_empty());
            // Left out when empty, so the bytes are unchanged.
            assert_eq!(json(&Response::Status(info)), old);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn v030_client_reads_unchanged_replies() {
    // A reply that uses none of the new types is byte-identical to 0.3.0.
    let new = Response::Done {
        message: "ok".into(),
        place: None,
        change_id: None,
        result: None,
    };
    let old = v030::Response::Done {
        message: "ok".into(),
    };
    assert_eq!(json(&new), json(&old));
    assert!(serde_json::from_str::<v030::Response>(&json(&new)).is_ok());
}

#[test]
fn new_requests_round_trip() {
    let reqs = [
        Request::Invoke {
            tool: "docs.create".into(),
            args: serde_json::json!({"kind": "document", "title": "Notes"}),
        },
        Request::SetJobModel {
            job: Job::Slides,
            model: "vendor/model-1:free".into(),
        },
        Request::MadeApps,
        Request::SummarisePage {
            title: "A page".into(),
            text: "Some text".into(),
        },
    ];
    for r in reqs {
        let line = json(&r);
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), r);
    }
    assert_eq!(
        json(&Request::SetJobModel {
            job: Job::Rewrite,
            model: "m".into()
        }),
        r#"{"type":"set_job_model","job":"rewrite","model":"m"}"#
    );
    assert_eq!(json(&Request::MadeApps), r#"{"type":"made_apps"}"#);
    let apps = Response::MadeApps(vec![MadeApp {
        id: "a1".into(),
        name: "Budget".into(),
        version: 3,
        updated_unix: 9,
    }]);
    assert_eq!(
        serde_json::from_str::<Response>(&json(&apps)).unwrap(),
        apps
    );
    let with_result = Response::Done {
        message: "m".into(),
        place: None,
        change_id: None,
        result: Some(serde_json::json!({"id": "x"})),
    };
    assert_eq!(
        serde_json::from_str::<Response>(&json(&with_result)).unwrap(),
        with_result
    );
    // A 0.3.0 client still reads it.
    assert!(serde_json::from_str::<v030::Response>(&json(&with_result)).is_ok());
}

#[test]
fn done_without_result_is_byte_identical_to_v030() {
    let new = Response::Done {
        message: "m".into(),
        place: None,
        change_id: None,
        result: None,
    };
    assert_eq!(
        json(&new),
        json(&v030::Response::Done {
            message: "m".into()
        })
    );
    assert!(!json(&new).contains("result"));
    // And a 0.3.0 line decodes with no result.
    let old = json(&v030::Response::Done {
        message: "m".into(),
    });
    match serde_json::from_str::<Response>(&old).unwrap() {
        Response::Done { result, .. } => assert_eq!(result, None),
        other => panic!("{other:?}"),
    }
}

#[test]
fn old_clients_never_see_approval_settled_unless_subscribed() {
    // Only `Subscribe` connections are sent events, and no pre-existing reply
    // gains a field because of this one: replies to Approve and Decline are
    // the same bytes as in 0.3.0.
    let id = Uuid::new_v4();
    let done = Response::Done {
        message: "m".into(),
        place: None,
        change_id: None,
        result: None,
    };
    assert_eq!(
        json(&done),
        json(&v030::Response::Done {
            message: "m".into()
        })
    );
    // The new event is its own variant with its own tag; a 0.3.0 reader that
    // met one would fail to parse it rather than misread another reply.
    let ev = Response::ApprovalSettled {
        id,
        how: Settled::Declined,
        message: "m".into(),
        result: None,
        change_id: None,
    };
    let line = json(&ev);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        serde_json::json!({"type":"approval_settled","data":{"id":id,"how":"declined","message":"m"}})
    );
    assert!(serde_json::from_str::<v030::Response>(&line).is_err());
    let back: Response = serde_json::from_str(&line).unwrap();
    assert_eq!(back, ev);
}

// ---------------------------------------------------------------- SP5 Task 16

fn suggestion() -> Response {
    Response::Suggestion {
        command: "du -ah ~/Downloads | sort -rh | head -n 10".into(),
        parts: vec![SuggestionPart {
            bit: "du -ah".into(),
            means: "sizes of everything".into(),
        }],
        place: Some(Where::Cloud),
    }
}

/// A 0.3.0 daemon does not know `suggest_command`, so it answers `Error`
/// (the Terminal turns that into "Pikko's assistant needs an update.").
#[test]
fn old_agentd_error_for_suggest_is_a_plain_error() {
    let line = json(&Request::SuggestCommand {
        text: "find big files".into(),
    });
    assert_eq!(
        line,
        r#"{"type":"suggest_command","text":"find big files"}"#
    );
    assert!(serde_json::from_str::<v030::Request>(&line).is_err());
    // What a 0.3.0 server writes for a line it cannot parse.
    let old_reply = r#"{"type":"error","data":{"message":"I didn't understand that request."}}"#;
    assert!(matches!(
        serde_json::from_str::<Response>(old_reply).unwrap(),
        Response::Error { .. }
    ));
}

#[test]
fn suggestion_round_trips() {
    let s = suggestion();
    let back: Response = serde_json::from_str(&json(&s)).unwrap();
    assert_eq!(back, s);
    assert!(json(&s).contains(r#""where":"cloud""#), "{}", json(&s));
    let no_place = Response::Suggestion {
        command: "ls".into(),
        parts: vec![],
        place: None,
    };
    assert!(!json(&no_place).contains("where"));
    assert_eq!(
        serde_json::from_str::<Response>(&json(&no_place)).unwrap(),
        no_place
    );
    let r = Request::SuggestCommand { text: "x".into() };
    assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
}

/// A 0.3.0 client only ever sees `Suggestion` after sending `suggest_command`,
/// which it never does: no 0.3.0 request produces one, and the new request
/// is the only way to get one. Ask bytes are unchanged (next test).
#[test]
fn v030_client_never_sees_suggestion_unasked() {
    let old_requests = [
        r#"{"type":"ask","text":"find big files"}"#,
        r#"{"type":"history"}"#,
        r#"{"type":"tiers"}"#,
    ];
    for line in old_requests {
        let req: Request = serde_json::from_str(line).unwrap();
        assert!(!matches!(req, Request::SuggestCommand { .. }), "{line}");
    }
    // And a 0.3.0 client cannot parse a suggestion at all, so a daemon must
    // never push one unasked.
    assert!(serde_json::from_str::<v030::Response>(&json(&suggestion())).is_err());
}

#[test]
fn ask_without_accept_is_byte_identical_to_030() {
    let new = Request::Ask {
        text: "find my pdfs".into(),
        stream: false,
        accept: vec![],
    };
    assert_eq!(
        json(&new),
        json(&v030::Request::Ask {
            text: "find my pdfs".into()
        })
    );
    let streamed = Request::Ask {
        text: "x".into(),
        stream: true,
        accept: vec![],
    };
    assert_eq!(
        json(&streamed),
        r#"{"type":"ask","text":"x","stream":true}"#
    );
}

#[test]
fn ask_with_accept_round_trips() {
    let r = Request::Ask {
        text: "find my pdfs".into(),
        stream: true,
        accept: vec!["file_results".into()],
    };
    assert_eq!(
        json(&r),
        r#"{"type":"ask","text":"find my pdfs","stream":true,"accept":["file_results"]}"#
    );
    assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    // A 0.3.0 daemon ignores the unknown field.
    assert_eq!(
        serde_json::from_str::<v030::Request>(&json(&r)).unwrap(),
        v030::Request::Ask {
            text: "find my pdfs".into()
        }
    );
}

#[test]
fn file_results_round_trips() {
    let r = Response::FileResults {
        message: "I found 2 files.".into(),
        files: vec![
            FileHit {
                path: "/home/a/Documents/x.pdf".into(),
                size: Some(10),
                modified: Some(1_700_000_000),
            },
            FileHit {
                path: "/home/a/y.pdf".into(),
                size: None,
                modified: None,
            },
        ],
        place: Some(Where::Device),
    };
    assert_eq!(serde_json::from_str::<Response>(&json(&r)).unwrap(), r);
    assert!(
        json(&r).starts_with(r#"{"type":"file_results","data":{"message""#),
        "{}",
        json(&r)
    );
    assert!(json(&r).contains(r#""where":"device""#));
}

#[test]
fn features_list_left_out_when_empty() {
    let s = StatusInfo {
        protocol: PROTOCOL_VERSION,
        version: "0.4.0".into(),
        device_only: false,
        cloud_configured: false,
        safe_mode: None,
        locked: false,
        cloud_in_use: false,
        features: vec![],
        cap_usd_per_month: None,
    };
    assert!(!json(&s).contains("features"), "{}", json(&s));
    let with = StatusInfo {
        features: vec!["suggest".into()],
        ..s.clone()
    };
    assert!(json(&with).contains(r#""features":["suggest"]"#));
    let back: StatusInfo = serde_json::from_str(&json(&s)).unwrap();
    assert!(back.features.is_empty());
}

/// The version is bumped when the protocol gains something a client may want
/// to detect (6: `app`). A stray bump shows up here.
#[test]
fn protocol_version_is_the_one_this_branch_set() {
    assert_eq!(PROTOCOL_VERSION, 6);
}

// ------------------------------------------------------------ protocol 3

#[test]
fn old_client_lines_still_parse_with_v3_types() {
    // Every line a 0.3.0 client sends is read exactly as before.
    for line in [
        r#"{"type":"ask","text":"hi"}"#,
        r#"{"type":"undo"}"#,
        r#"{"type":"history"}"#,
        r#"{"type":"set_device_only","on":true}"#,
    ] {
        assert!(serde_json::from_str::<Request>(line).is_ok(), "{line}");
    }
    // The new requests need no optional field.
    assert_eq!(
        serde_json::from_str::<Request>(r#"{"type":"look"}"#).unwrap(),
        Request::Look { window: None }
    );
    assert_eq!(
        serde_json::from_str::<Request>(r#"{"type":"do","goal":"g"}"#).unwrap(),
        Request::Do {
            goal: "g".into(),
            allow_while_shared: false
        }
    );
    // Optional fields at their defaults are left out of the JSON.
    assert_eq!(json(&Request::Look { window: None }), r#"{"type":"look"}"#);
    assert_eq!(
        json(&Request::Do {
            goal: "g".into(),
            allow_while_shared: false
        }),
        r#"{"type":"do","goal":"g"}"#
    );
    // A v3 reply to a 0.3.0 reader is an unknown kind, which it reports as an error.
    assert!(serde_json::from_str::<v030::Response>(&json(&Response::Pending(vec![]))).is_err());
}

#[test]
fn look_do_stop_pending_round_trip() {
    let id = Uuid::new_v4();
    for r in [
        Request::Look {
            window: Some("Files".into()),
        },
        Request::Look { window: None },
        Request::Do {
            goal: "open the thing".into(),
            allow_while_shared: true,
        },
        Request::Stop,
        Request::Pending,
    ] {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    }
    let q = PendingQuestion {
        id,
        summary: "s".into(),
        details: vec!["d".into()],
        approve_label: Some("Look".into()),
        place: Some(Where::Cloud),
    };
    let view = SessionView {
        phase: SessionPhase::LimitReached,
        text: "t".into(),
        step: 3,
        place: Some(Where::Cloud),
        estimate: Some("about ₹4–8 for this task".into()),
    };
    for r in [
        Response::Looked {
            description: "a window".into(),
            place: Some(Where::Cloud),
        },
        Response::Session(view),
        Response::Pending(vec![q]),
        Response::Pending(vec![]),
    ] {
        assert_eq!(serde_json::from_str::<Response>(&json(&r)).unwrap(), r);
    }
    assert_eq!(json(&SessionPhase::HandedOver), r#""handed_over""#);
}

#[test]
fn where_spelled_where_on_looked() {
    let looked = Response::Looked {
        description: "d".into(),
        place: Some(Where::Cloud),
    };
    assert!(
        json(&looked).contains(r#""where":"cloud""#),
        "{}",
        json(&looked)
    );
    assert!(!json(&looked).contains("place"));
    let view = SessionView {
        phase: SessionPhase::Running,
        text: "t".into(),
        step: 1,
        place: Some(Where::Device),
        estimate: None,
    };
    assert!(json(&Response::Session(view)).contains(r#""where":"device""#));
    let q = PendingQuestion {
        id: Uuid::new_v4(),
        summary: "s".into(),
        details: vec![],
        approve_label: None,
        place: Some(Where::Cloud),
    };
    assert!(json(&Response::Pending(vec![q])).contains(r#""where":"cloud""#));
    // A reply without the place still reads.
    let back: Response =
        serde_json::from_str(r#"{"type":"looked","data":{"description":"d"}}"#).unwrap();
    assert_eq!(
        back,
        Response::Looked {
            description: "d".into(),
            place: None
        }
    );
}

// ------------------------------------------------------------ standing jobs

fn daily_spec() -> JobSpec {
    JobSpec {
        name: "Downloads tidy-up".into(),
        what: "Tidy my Downloads.".into(),
        schedule: JobSchedule::Daily { at: "20:00".into() },
        looks_at: vec![Scope::Files, Scope::Storage],
        does: "Finds old installers".into(),
        asks_first: vec!["Deleting".into()],
        never: vec!["Documents".into()],
        grant: None,
    }
}

#[test]
fn job_requests_round_trip_and_are_additive() {
    let id = Uuid::new_v4();
    for r in [
        Request::JobCreate { job: daily_spec() },
        Request::JobList,
        Request::JobPause { id },
        Request::JobResume { id },
        Request::JobDelete { id },
        Request::JobRunNow { id },
    ] {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    }
    assert_eq!(json(&Request::JobList), r#"{"type":"job_list"}"#);
    // The wire shape the clients rely on.
    assert_eq!(
        json(&Request::JobCreate { job: daily_spec() }),
        r#"{"type":"job_create","job":{"name":"Downloads tidy-up","what":"Tidy my Downloads.","schedule":{"kind":"daily","at":"20:00"},"looks_at":["files","storage"],"does":"Finds old installers","asks_first":["Deleting"],"never":["Documents"]}}"#
    );
    // A job needs only a name, words and a time.
    let min: Request = serde_json::from_str(
        r#"{"type":"job_create","job":{"name":"n","what":"w","schedule":{"kind":"weekly","day":"sun","at":"18:00"}}}"#,
    )
    .unwrap();
    match min {
        Request::JobCreate { job } => {
            assert!(job.looks_at.is_empty() && job.does.is_empty() && job.never.is_empty());
            assert_eq!(
                job.schedule,
                JobSchedule::Weekly {
                    day: Weekday::Sun,
                    at: "18:00".into()
                }
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(json(&JobSchedule::Manual), r#"{"kind":"manual"}"#);
    // 0.3.0 does not know them: an unknown request type is an error line.
    assert!(serde_json::from_str::<v030::Request>(&json(&Request::JobList)).is_err());
}

#[test]
fn job_replies_and_events_round_trip_with_defaults_left_out() {
    let id = Uuid::new_v4();
    let view = JobView {
        id,
        spec: daily_spec(),
        builtin: None,
        state: JobState::Running,
        step: Some(2),
        of: Some(3),
        status: "Working on this computer".into(),
        last_run_unix: None,
        next_run_unix: Some(10),
        runs_today: 0,
    };
    let list = Response::Jobs(vec![view.clone()]);
    let text = json(&list);
    assert!(
        !text.contains("builtin")
            && !text.contains("last_run_unix")
            && !text.contains("runs_today"),
        "{text}"
    );
    // The spec is flattened: a client reads `name` beside `state`.
    assert!(
        text.contains(r#""name":"Downloads tidy-up""#) && text.contains(r#""state":"running""#),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<Response>(&text).unwrap(), list);

    let brief = Response::JobEvent {
        id,
        run: Uuid::new_v4(),
        kind: JobEventKind::Brief,
        text: "t".into(),
        lines: vec![],
        step: None,
        of: None,
        approval: None,
    };
    let text = json(&brief);
    assert!(
        !text.contains("lines") && !text.contains("step") && !text.contains("approval"),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<Response>(&text).unwrap(), brief);
    let ask = Response::JobEvent {
        id,
        run: Uuid::new_v4(),
        kind: JobEventKind::Question,
        text: "t".into(),
        lines: vec!["a".into()],
        step: Some(3),
        of: Some(3),
        approval: Some(Uuid::new_v4()),
    };
    assert_eq!(serde_json::from_str::<Response>(&json(&ask)).unwrap(), ask);
    // A 0.3.0 reader reports an unknown event as an error, as it does for the others.
    assert!(serde_json::from_str::<v030::Response>(&json(&ask)).is_err());
}

// -------------------------------------------------------------- agent mode

fn review_line(what: ChangeWhat) -> ReviewLine {
    ReviewLine {
        id: Uuid::new_v4(),
        what,
        label: "a.pdf".into(),
        app: "Files".into(),
        via: Via::Direct,
        state: LineState::Kept,
        summary_line: "Moved".into(),
        from_dir: None,
        to_dir: None,
        size: None,
        preview: None,
        change_id: None,
    }
}

#[test]
fn review_requests_round_trip_and_are_additive() {
    let (run, line) = (Uuid::new_v4(), Uuid::new_v4());
    let reqs = [
        Request::ReviewOpen { run },
        Request::ReviewUndo {
            run,
            line: None,
            confirm: false,
            choice: None,
        },
        Request::ReviewUndo {
            run,
            line: Some(line),
            confirm: true,
            choice: Some(ConflictChoice::PutOriginalBack),
        },
        Request::ReviewAccept { run },
    ];
    for r in reqs {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
        // An older agentd does not know them; it answers Error to the line.
        assert!(serde_json::from_str::<v030::Request>(&json(&r)).is_err());
    }
    // Defaults are left out, so the common line is short.
    assert_eq!(
        json(&Request::ReviewUndo {
            run,
            line: None,
            confirm: false,
            choice: None
        }),
        format!(r#"{{"type":"review_undo","run":"{run}"}}"#)
    );
    assert_eq!(
        json(&Request::ReviewAccept { run }),
        format!(r#"{{"type":"review_accept","run":"{run}"}}"#)
    );
    // The undo for a line the person changed names the way out.
    assert!(
        json(&Request::ReviewUndo {
            run,
            line: Some(line),
            confirm: false,
            choice: Some(ConflictChoice::KeepMine)
        })
        .contains(r#""choice":"keep_mine""#)
    );
}

#[test]
fn a_review_reply_round_trips_with_defaults_left_out() {
    let view = ReviewView {
        run: Uuid::new_v4(),
        job: None,
        label: "Tidy my Downloads".into(),
        state: ReviewStatus::Open,
        lines: vec![review_line(ChangeWhat::Moved)],
        damaged: false,
        keep_until_unix: None,
        ask: None,
        notice: String::new(),
    };
    let r = Response::ReviewState(view.clone());
    let text = json(&r);
    for absent in [
        "job",
        "damaged",
        "keep_until",
        "ask",
        "notice",
        "via",
        "from_dir",
        "preview",
        "change_id",
    ] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
    assert!(
        text.contains(r#""state":"open""#) && text.contains(r#""what":"moved""#),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<Response>(&text).unwrap(), r);
    // Every state name is stable on the wire.
    for (s, w) in [
        (ReviewStatus::Open, "open"),
        (ReviewStatus::Accepted, "accepted"),
        (ReviewStatus::PartlyUndone, "partly_undone"),
        (ReviewStatus::AllUndone, "all_undone"),
        (ReviewStatus::ClosedKept, "closed_kept"),
    ] {
        assert_eq!(json(&s), format!("\"{w}\""));
    }
    for (s, w) in [
        (LineState::Kept, "kept"),
        (LineState::Undone, "undone"),
        (LineState::FailedToUndo, "failed_to_undo"),
        (LineState::Conflict, "conflict"),
    ] {
        assert_eq!(json(&s), format!("\"{w}\""));
    }
    // An older client reports the unknown reply as an error, as for jobs.
    assert!(serde_json::from_str::<v030::Response>(&text).is_err());
}

#[test]
fn the_review_event_carries_counts_never_a_file_name() {
    let ev = Response::JobEvent {
        id: Uuid::new_v4(),
        run: Uuid::new_v4(),
        kind: JobEventKind::Review,
        text: "3 changes".into(),
        lines: vec![],
        step: None,
        of: None,
        approval: None,
    };
    let text = json(&ev);
    assert!(text.contains(r#""kind":"review""#), "{text}");
    assert_eq!(serde_json::from_str::<Response>(&text).unwrap(), ev);
    assert!(serde_json::from_str::<v030::Response>(&text).is_err());
}

#[test]
fn every_old_line_is_still_byte_identical_with_agent_mode_in_the_protocol() {
    // The job types of the home design are untouched by the new variants.
    assert_eq!(json(&Request::JobList), r#"{"type":"job_list"}"#);
    assert_eq!(json(&JobEventKind::Brief), "\"brief\"");
    assert_eq!(json(&JobEventKind::Result), "\"result\"");
}

// ------------------------------------------------------------ protocol 4

#[test]
fn v4_requests_round_trip_and_defaults_stay_out() {
    assert_eq!(json(&Request::Snapshot), r#"{"type":"snapshot"}"#);
    let wrapped = Request::OnBehalf {
        from: "Pixel 8".into(),
        request: Box::new(Request::Ask {
            text: "hi".into(),
            stream: false,
            accept: vec![],
        }),
    };
    assert_eq!(
        json(&wrapped),
        r#"{"type":"on_behalf","from":"Pixel 8","request":{"type":"ask","text":"hi"}}"#
    );
    let q = Request::QuestionDetails { id: Uuid::new_v4() };
    for r in [Request::Snapshot, q, wrapped] {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    }
}

#[test]
fn v4_events_round_trip() {
    let id = Uuid::new_v4();
    for r in [
        Response::Progress {
            phase: SessionPhase::Running,
            step: 2,
            text: "Opening the page".into(),
        },
        Response::Question {
            id,
            summary: "Delete 5 files?".into(),
            approve_label: Some("Delete".into()),
            place: Some(Where::Device),
            expires_in_secs: 600,
        },
        Response::QuestionClosed {
            id,
            how: Settled::Declined,
        },
        Response::Snapshot {
            width: 720,
            height: 405,
            jpeg_base64: "AAAA".into(),
        },
    ] {
        assert_eq!(serde_json::from_str::<Response>(&json(&r)).unwrap(), r);
        // A 0.3.0 reader sees an unknown kind and reports an error; it is never a wrong answer.
        assert!(serde_json::from_str::<v030::Response>(&json(&r)).is_err());
    }
}

#[test]
fn history_by_is_left_out_when_nobody_else_asked() {
    let mut h = HistoryItem {
        at_unix: 1,
        summary: "s".into(),
        undoable: false,
        change_id: None,
        kind: None,
        by: None,
    };
    assert!(!json(&h).contains("by"));
    h.by = Some("Pixel 8".into());
    assert!(json(&h).contains(r#""by":"Pixel 8""#));
    // A 0.3.0 reader ignores the extra field.
    assert!(serde_json::from_str::<v030::HistoryItem>(&json(&h)).is_ok());
}

// ------------------------------------------------------------ agent mode, run grant

#[test]
fn a_job_without_a_grant_is_byte_identical_to_today() {
    // `grant: None` leaves no trace on the wire, so every old job line is unchanged.
    let text = json(&daily_spec());
    assert!(!text.contains("grant"), "{text}");
    assert_eq!(
        text,
        r#"{"name":"Downloads tidy-up","what":"Tidy my Downloads.","schedule":{"kind":"daily","at":"20:00"},"looks_at":["files","storage"],"does":"Finds old installers","asks_first":["Deleting"],"never":["Documents"]}"#
    );
    // And an old line reads back with no grant.
    let back: JobSpec = serde_json::from_str(&text).unwrap();
    assert_eq!(back.grant, None);
}

#[test]
fn a_job_grant_round_trips_and_an_old_client_ignores_it() {
    let mut spec = daily_spec();
    spec.grant = Some(Box::new(RunGrant {
        folders: vec!["~/Documents/Physics".into()],
        apps: vec!["files".into()],
        expires_unix: Some(1_900_000_000),
    }));
    let text = json(&spec);
    assert!(
        text.ends_with(
            r#","grant":{"folders":["~/Documents/Physics"],"apps":["files"],"expires_unix":1900000000}}"#
        ),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<JobSpec>(&text).unwrap(), spec);
    let empty = RunGrant {
        folders: vec![],
        apps: vec![],
        expires_unix: None,
    };
    assert_eq!(json(&empty), "{}");
}

#[test]
fn stop_all_round_trips_and_an_old_agentd_rejects_it() {
    assert_eq!(json(&Request::StopAll), r#"{"type":"stop_all"}"#);
    assert_eq!(
        serde_json::from_str::<Request>(r#"{"type":"stop_all"}"#).unwrap(),
        Request::StopAll
    );
    assert!(serde_json::from_str::<v030::Request>(r#"{"type":"stop_all"}"#).is_err());
    let r = Response::AllStopped {
        jobs: 3,
        runs: 2,
        approvals: 1,
    };
    let text = json(&r);
    assert_eq!(
        text,
        r#"{"type":"all_stopped","data":{"jobs":3,"runs":2,"approvals":1}}"#
    );
    assert_eq!(serde_json::from_str::<Response>(&text).unwrap(), r);
    assert!(serde_json::from_str::<v030::Response>(&text).is_err());
}

// ------------------------------------------------------------ protocol 5 and 6

#[test]
fn protocol_is_6_and_old_lines_are_byte_identical() {
    assert_eq!(PROTOCOL_VERSION, 6);
    // Every request and reply from before protocol 5 serialises as it did.
    for (value, line) in [
        (json(&Request::Status), r#"{"type":"status"}"#),
        (json(&Request::Look { window: None }), r#"{"type":"look"}"#),
        (
            json(&Request::Look {
                window: Some("Notes".into()),
            }),
            r#"{"type":"look","window":"Notes"}"#,
        ),
        (json(&Request::Snapshot), r#"{"type":"snapshot"}"#),
        (json(&Request::Stop), r#"{"type":"stop"}"#),
        (json(&Request::JobList), r#"{"type":"job_list"}"#),
        (
            json(&Response::Snapshot {
                width: 2,
                height: 1,
                jpeg_base64: "AA==".into(),
            }),
            r#"{"type":"snapshot","data":{"width":2,"height":1,"jpeg_base64":"AA=="}}"#,
        ),
        (
            json(&Response::Refused {
                message: "no".into(),
                place: None,
            }),
            r#"{"type":"refused","data":{"message":"no"}}"#,
        ),
    ] {
        assert_eq!(value, line);
    }
}

#[test]
fn pap_dump_round_trips() {
    let all = Request::PapDump { window: None };
    assert_eq!(json(&all), r#"{"type":"pap_dump"}"#);
    let one = Request::PapDump {
        window: Some("Notes".into()),
    };
    assert_eq!(json(&one), r#"{"type":"pap_dump","window":"Notes"}"#);
    for r in [all, one] {
        assert_eq!(serde_json::from_str::<Request>(&json(&r)).unwrap(), r);
    }
    let resp = Response::PapDump {
        json: "{\"nodes\":[]}".into(),
    };
    assert_eq!(
        json(&resp),
        r#"{"type":"pap_dump","data":{"json":"{\"nodes\":[]}"}}"#
    );
    assert_eq!(
        serde_json::from_str::<Response>(&json(&resp)).unwrap(),
        resp
    );
    // An older agentd doesn't know the request.
    assert!(
        serde_json::from_str::<v030::Request>(&json(&Request::PapDump { window: None })).is_err()
    );
}

// ------------------------------------------------------------ protocol 6: the Mac app

const ID: &str = "11111111-2222-4333-8444-555555555555";
const OTHER_ID: &str = "66666666-7777-4888-9999-aaaaaaaaaaaa";

fn uuid(s: &str) -> Uuid {
    s.parse().unwrap()
}

/// The line is exactly `line` (with ID and OTHER for the two ids), and reads
/// back as the same value.
fn pin<T>(value: T, line: &str)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let line = line.replace("OTHER", OTHER_ID).replace("ID", ID);
    assert_eq!(json(&value), line);
    assert_eq!(serde_json::from_str::<T>(&line).unwrap(), value);
}

#[test]
fn app_request_round_trips() {
    let id = uuid(ID);
    for (op, line) in [
        (AppRequest::State, r#"{"type":"app","op":"state"}"#),
        (
            AppRequest::SetFolders {
                folders: vec![Folder::Downloads, Folder::Documents, Folder::Desktop],
            },
            r#"{"type":"app","op":"set_folders","folders":["downloads","documents","desktop"]}"#,
        ),
        (
            AppRequest::Search {
                seq: 7,
                query: "rental".into(),
            },
            r#"{"type":"app","op":"search","seq":7,"query":"rental"}"#,
        ),
        (
            AppRequest::Ask {
                id,
                job: AppJob::Tidy {
                    folder: Folder::Downloads,
                },
            },
            r#"{"type":"app","op":"ask","id":"ID","job":"tidy","folder":"downloads"}"#,
        ),
        (
            AppRequest::Ask {
                id,
                job: AppJob::Write {
                    text: "one page about our street party".into(),
                    place: Where::Cloud,
                },
            },
            r#"{"type":"app","op":"ask","id":"ID","job":"write","text":"one page about our street party","place":"cloud"}"#,
        ),
        (
            AppRequest::Ask {
                id,
                job: AppJob::Question {
                    text: "how long is a marathon".into(),
                    place: Where::Device,
                },
            },
            r#"{"type":"app","op":"ask","id":"ID","job":"question","text":"how long is a marathon","place":"device"}"#,
        ),
        (
            AppRequest::Approve {
                id,
                approval: uuid(OTHER_ID),
            },
            r#"{"type":"app","op":"approve","id":"ID","approval":"OTHER"}"#,
        ),
        (
            AppRequest::Cancel { id },
            r#"{"type":"app","op":"cancel","id":"ID"}"#,
        ),
        (
            AppRequest::List { approval: id },
            r#"{"type":"app","op":"list","approval":"ID"}"#,
        ),
        (
            AppRequest::RemoveData,
            r#"{"type":"app","op":"remove_data"}"#,
        ),
    ] {
        pin(Request::App(op), line);
    }
}

#[test]
fn app_reply_round_trips() {
    let id = uuid(ID);
    let approval = uuid(OTHER_ID);
    let hit = FileHit {
        path: "/Users/me/Documents/rental contract.pdf".into(),
        size: Some(1200),
        modified: None,
    };
    for (reply, data) in [
        (
            AppReply::State(AppState {
                folders: None,
                question: None,
                write: None,
                write_problem: Some(AppProblem::NoKey),
                device_only: false,
                cloud_key: false,
                cap_usd_per_month: 5.0,
                running: None,
            }),
            r#"{"reply":"state","folders":null,"question":null,"write":null,"write_problem":"no_key","device_only":false,"cloud_key":false,"cap_usd_per_month":5.0,"running":null}"#,
        ),
        (
            // Chosen, but none: not the same as never chosen.
            AppReply::State(AppState {
                folders: Some(vec![]),
                question: Some(Where::Device),
                write: Some(Where::Cloud),
                write_problem: None,
                device_only: true,
                cloud_key: true,
                cap_usd_per_month: 12.5,
                running: Some(id),
            }),
            r#"{"reply":"state","folders":[],"question":"device","write":"cloud","write_problem":null,"device_only":true,"cloud_key":true,"cap_usd_per_month":12.5,"running":"ID"}"#,
        ),
        (
            AppReply::Found {
                seq: 7,
                files: vec![hit],
                ready: true,
                refused: vec![Folder::Desktop],
                ask: Some(AskRow::Tidy {
                    folder: Folder::Downloads,
                }),
            },
            r#"{"reply":"found","seq":7,"files":[{"path":"/Users/me/Documents/rental contract.pdf","size":1200}],"ready":true,"refused":["desktop"],"ask":{"kind":"tidy","folder":"downloads"}}"#,
        ),
        (
            AppReply::Found {
                seq: 8,
                files: vec![],
                ready: false,
                refused: vec![],
                ask: Some(AskRow::Write {
                    place: Some(Where::Cloud),
                }),
            },
            r#"{"reply":"found","seq":8,"files":[],"ready":false,"refused":[],"ask":{"kind":"write","place":"cloud"}}"#,
        ),
        (
            AppReply::Found {
                seq: 9,
                files: vec![],
                ready: true,
                refused: vec![],
                ask: Some(AskRow::Question { place: None }),
            },
            r#"{"reply":"found","seq":9,"files":[],"ready":true,"refused":[],"ask":{"kind":"question","place":null}}"#,
        ),
        (
            AppReply::Found {
                seq: u64::MAX,
                files: vec![],
                ready: true,
                refused: vec![],
                ask: None,
            },
            r#"{"reply":"found","seq":18446744073709551615,"files":[],"ready":true,"refused":[],"ask":null}"#,
        ),
        (
            AppReply::Step {
                id,
                steps: vec!["Looking".into(), "Sorting".into()],
                now: 1,
                place: Where::Device,
            },
            r#"{"reply":"step","id":"ID","steps":["Looking","Sorting"],"now":1,"place":"device"}"#,
        ),
        (
            AppReply::Asking {
                id,
                approval,
                summary: "Move 23 files?".into(),
                button: "Move 23 files".into(),
                groups: vec![ListGroup {
                    folder: "Downloads/PDFs".into(),
                    words: "23 PDFs".into(),
                    count: 23,
                }],
                note: "".into(),
            },
            r#"{"reply":"asking","id":"ID","approval":"OTHER","summary":"Move 23 files?","button":"Move 23 files","groups":[{"folder":"Downloads/PDFs","words":"23 PDFs","count":23}],"note":""}"#,
        ),
        (
            AppReply::List {
                approval,
                files: vec![ListFile {
                    name: "rental contract.pdf".into(),
                    group: 0,
                }],
            },
            r#"{"reply":"list","approval":"OTHER","files":[{"name":"rental contract.pdf","group":0}]}"#,
        ),
        (
            AppReply::Answer {
                id,
                text: "About 42 km.".into(),
                place: Where::Cloud,
            },
            r#"{"reply":"answer","id":"ID","text":"About 42 km.","place":"cloud"}"#,
        ),
        (
            AppReply::Done {
                id,
                message: "Saved".into(),
                detail: "In Documents".into(),
                change_id: Some(approval),
                files: vec!["/Users/me/Documents/Street party.docx".into()],
                place: Where::Cloud,
            },
            r#"{"reply":"done","id":"ID","message":"Saved","detail":"In Documents","change_id":"OTHER","files":["/Users/me/Documents/Street party.docx"],"place":"cloud"}"#,
        ),
        (
            AppReply::Stopped {
                id,
                message: "Stopped".into(),
                change_id: None,
            },
            r#"{"reply":"stopped","id":"ID","message":"Stopped","change_id":null}"#,
        ),
        (
            AppReply::Problem {
                id: Some(id),
                problem: AppProblem::FolderRefused,
                message: "I can't open Downloads.".into(),
                folder: Some(Folder::Downloads),
            },
            r#"{"reply":"problem","id":"ID","problem":"folder_refused","message":"I can't open Downloads.","folder":"downloads"}"#,
        ),
        (AppReply::Ok, r#"{"reply":"ok"}"#),
    ] {
        pin(
            Response::App(reply),
            &format!(r#"{{"type":"app","data":{data}}}"#),
        );
    }
}

#[test]
fn every_problem_has_its_own_word() {
    for (problem, word) in [
        (AppProblem::NoKey, "no_key"),
        (AppProblem::KeyRefused, "key_refused"),
        (AppProblem::MonthlyLimit, "monthly_limit"),
        (AppProblem::Offline, "offline"),
        (AppProblem::ThisMacOnly, "this_mac_only"),
        (AppProblem::Keychain, "keychain"),
        (AppProblem::OutOfCredit, "out_of_credit"),
        (AppProblem::CloudBusy, "cloud_busy"),
        (AppProblem::BadAnswer, "bad_answer"),
        (AppProblem::NoLocalModel, "no_local_model"),
        (AppProblem::PlaceChanged, "place_changed"),
        (AppProblem::FolderRefused, "folder_refused"),
        (AppProblem::DiskFull, "disk_full"),
        (AppProblem::Busy, "busy"),
        (AppProblem::ListExpired, "list_expired"),
        (AppProblem::SaveFailed, "save_failed"),
        (AppProblem::NotHere, "not_here"),
        (AppProblem::Other, "other"),
    ] {
        pin(problem, &format!("\"{word}\""));
    }
}

/// An agentd from 0.4.0 does not know `app`, so it answers with its plain
/// error, which the app can read.
#[test]
fn an_older_agentd_rejects_app_as_unknown() {
    // The 0.4.0 list reads a 0.4.0 line, whatever its fields are.
    assert_eq!(
        serde_json::from_str::<v040::Request>(r#"{"type":"look","window":"Notes"}"#).unwrap(),
        v040::Request::Look {}
    );
    for op in [
        AppRequest::State,
        AppRequest::Search {
            seq: 7,
            query: "rental".into(),
        },
    ] {
        let line = json(&Request::App(op));
        let err = serde_json::from_str::<v040::Request>(&line).unwrap_err();
        assert!(err.to_string().contains("unknown variant `app`"), "{err}");
        assert!(serde_json::from_str::<v030::Request>(&line).is_err());
    }
    let old_reply = r#"{"type":"error","data":{"message":"I didn't understand that request."}}"#;
    assert_eq!(
        serde_json::from_str::<Response>(old_reply).unwrap(),
        Response::Error {
            message: "I didn't understand that request.".into()
        }
    );
}

/// A newer agentd may name a problem this app has no words for.
#[test]
fn an_unknown_problem_becomes_other() {
    let reply = r#"{"type":"app","data":{"reply":"problem","id":null,"problem":"new_thing","message":"Something new went wrong.","folder":null}}"#;
    assert_eq!(
        serde_json::from_str::<Response>(reply).unwrap(),
        Response::App(AppReply::Problem {
            id: None,
            problem: AppProblem::Other,
            message: "Something new went wrong.".into(),
            folder: None,
        })
    );
    let state = r#"{"type":"app","data":{"reply":"state","folders":null,"question":null,"write":null,"write_problem":"new_thing","device_only":false,"cloud_key":false,"cap_usd_per_month":5.0,"running":null}}"#;
    let Response::App(AppReply::State(state)) = serde_json::from_str(state).unwrap() else {
        panic!("not a state");
    };
    assert_eq!(state.write_problem, Some(AppProblem::Other));
}
