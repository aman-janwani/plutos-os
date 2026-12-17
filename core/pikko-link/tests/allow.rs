//! The allow-list: every request that is not on it stays refused, whatever
//! the phone sends and whatever the level.

use pikko_agent::ipc::{
    AiPref, AppJob, AppRequest, Folder, Job, Request, SecretString, Tier, WindowBrief,
};
use pikko_link::allow::{
    ALLOWED, Level, NOT_AT_THIS_LEVEL, NOT_FOR_PHONES, Vetted, is_phone_request, vet,
};
use proptest::prelude::*;
use serde_json::{Value, json};
use uuid::Uuid;

/// Every agentd request, one of each, with the `type` text it travels as.
fn every_request() -> Vec<Request> {
    vec![
        Request::Ask {
            text: "x".into(),
            stream: false,
            accept: vec![],
        },
        Request::Approve { id: Uuid::new_v4() },
        Request::Decline { id: Uuid::new_v4() },
        Request::Undo { change_id: None },
        Request::History,
        Request::Tiers,
        Request::SetTier {
            action: "a".into(),
            tier: Tier::JustDoesIt,
        },
        Request::ClearSafeMode,
        Request::EmptyStaging,
        Request::SetDeviceOnly { on: false },
        Request::Status,
        Request::Subscribe,
        Request::SetCloudKey {
            key: SecretString::new("k"),
        },
        Request::Invoke {
            tool: "t".into(),
            args: json!({}),
        },
        Request::SetJobModel {
            job: Job::Chat,
            model: "m".into(),
        },
        Request::MadeApps,
        Request::SummarisePage {
            title: "t".into(),
            text: "x".into(),
        },
        Request::SuggestCommand { text: "x".into() },
        Request::SetCloudCap { usd_per_month: 1 },
        Request::GetPrefs,
        Request::SetPref {
            pref: AiPref::WindowSort(true),
        },
        Request::Spend,
        Request::GroupWindows {
            windows: vec![WindowBrief {
                id: 1,
                app: "a".into(),
                title: "t".into(),
            }],
        },
        Request::Look { window: None },
        Request::Do {
            goal: "g".into(),
            allow_while_shared: true,
        },
        Request::Stop,
        Request::Pending,
        Request::Snapshot,
        Request::PapDump { window: None },
        Request::QuestionDetails { id: Uuid::new_v4() },
        Request::OnBehalf {
            from: "x".into(),
            request: Box::new(Request::Status),
        },
        Request::App(AppRequest::State),
    ]
}

fn type_of(r: &Request) -> String {
    serde_json::to_value(r).unwrap()["type"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn the_list_is_exactly_the_ten() {
    assert_eq!(
        ALLOWED,
        [
            "ask",
            "do",
            "stop",
            "status",
            "pending",
            "approve",
            "decline",
            "history",
            "subscribe",
            "snapshot"
        ]
    );
    // Of every agentd request, the ones a phone may send are exactly those ten.
    let allowed: Vec<String> = every_request()
        .iter()
        .filter(|r| is_phone_request(r))
        .map(type_of)
        .collect();
    let mut want: Vec<String> = ALLOWED.iter().map(|s| s.to_string()).collect();
    let mut got = allowed;
    want.sort();
    got.sort();
    assert_eq!(got, want);
}

#[test]
fn every_request_not_on_the_list_is_refused_at_every_level_with_whatever_fields_it_has() {
    for r in every_request() {
        let kind = type_of(&r);
        if ALLOWED.contains(&kind.as_str()) {
            continue;
        }
        let json = serde_json::to_value(&r).unwrap();
        for level in [Level::ViewOnly, Level::ViewAndApprove] {
            assert_eq!(vet(level, &json).unwrap_err().0, NOT_FOR_PHONES, "{kind}");
        }
    }
}

#[test]
fn what_the_list_lets_through_is_always_an_allowed_request() {
    for r in every_request() {
        let json = serde_json::to_value(&r).unwrap();
        if let Ok(Vetted::Send(sent)) = vet(Level::ViewAndApprove, &json) {
            assert!(is_phone_request(&sent), "{sent:?}");
            if let Request::Do {
                allow_while_shared, ..
            } = sent
            {
                assert!(!allow_while_shared);
            }
            if let Request::Ask { stream, accept, .. } = sent {
                assert!(!stream && accept.is_empty());
            }
        }
    }
}

#[test]
fn view_only_cannot_change_anything() {
    for kind in ["ask", "do", "stop", "approve", "decline"] {
        let req = json!({"type": kind, "text": "x", "goal": "x", "id": Uuid::new_v4().to_string()});
        assert_eq!(
            vet(Level::ViewOnly, &req).unwrap_err().0,
            NOT_AT_THIS_LEVEL,
            "{kind}"
        );
    }
    for kind in ["status", "pending", "history", "subscribe", "snapshot"] {
        assert!(
            vet(Level::ViewOnly, &json!({"type": kind})).is_ok(),
            "{kind}"
        );
    }
}

#[test]
fn bad_fields_are_refused_in_plain_words() {
    let l = Level::ViewAndApprove;
    assert!(vet(l, &json!({"type": "ask"})).is_err());
    assert!(vet(l, &json!({"type": "ask", "text": ""})).is_err());
    assert!(vet(l, &json!({"type": "ask", "text": "x".repeat(4001)})).is_err());
    assert!(vet(l, &json!({"type": "ask", "text": "x".repeat(4000)})).is_ok());
    assert!(vet(l, &json!({"type": "do", "goal": "x".repeat(1001)})).is_err());
    assert!(vet(l, &json!({"type": "approve", "id": "not a uuid"})).is_err());
    assert!(vet(l, &json!({"type": "approve"})).is_err());
    assert!(vet(l, &json!([1, 2])).is_err());
    assert!(vet(l, &json!("ask")).is_err());
    assert!(vet(l, &Value::Null).is_err());
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        ".{0,20}".prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::hash_map("[a-z_]{1,8}", inner, 0..4)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    /// Any `type` text that is not one of the ten, exactly, is refused, with any other fields.
    #[test]
    fn any_other_type_text_is_refused(kind in ".{0,30}", extra in prop::collection::hash_map("[a-z_]{1,8}", json_value(), 0..5), level in prop::bool::ANY) {
        prop_assume!(!ALLOWED.contains(&kind.as_str()));
        let mut obj: serde_json::Map<String, Value> = extra.into_iter().collect();
        obj.insert("type".into(), Value::String(kind));
        let level = if level { Level::ViewAndApprove } else { Level::ViewOnly };
        prop_assert!(vet(level, &Value::Object(obj)).is_err());
    }

    /// Look-alikes of allowed names (case, spaces, padding) are refused.
    #[test]
    fn look_alikes_of_allowed_names_are_refused(i in 0usize..10, pad in "[ \t\u{200b}\u{ff41}-\u{ff5a}]{1,3}", upper in prop::bool::ANY, front in prop::bool::ANY) {
        let base = ALLOWED[i];
        let kind = if upper { base.to_uppercase() } else if front { format!("{pad}{base}") } else { format!("{base}{pad}") };
        let req = json!({"type": kind, "text": "x", "goal": "x"});
        prop_assert!(vet(Level::ViewAndApprove, &req).is_err());
    }

    /// Whatever else the phone puts in an allowed request, what is sent is a fresh allowed request.
    #[test]
    fn extra_fields_never_change_what_is_sent(i in 0usize..10, extra in prop::collection::hash_map("[a-z_]{1,8}", json_value(), 0..6)) {
        let kind = ALLOWED[i];
        let mut obj: serde_json::Map<String, Value> = extra.into_iter().collect();
        obj.insert("type".into(), json!(kind));
        obj.insert("text".into(), json!("t"));
        obj.insert("goal".into(), json!("g"));
        obj.insert("id".into(), json!(Uuid::new_v4().to_string()));
        match vet(Level::ViewAndApprove, &Value::Object(obj)) {
            Ok(Vetted::Send(r)) => {
                prop_assert!(is_phone_request(&r));
                if let Request::Do { allow_while_shared, .. } = r { prop_assert!(!allow_while_shared); }
                if let Request::Ask { stream, accept, .. } = r { prop_assert!(!stream && accept.is_empty()); }
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }

    /// Anything that is not an object with a text `type` is refused.
    #[test]
    fn non_requests_are_refused(v in json_value()) {
        let has_allowed_type = v.get("type").and_then(Value::as_str).is_some_and(|t| ALLOWED.contains(&t));
        prop_assume!(!has_allowed_type);
        prop_assert!(vet(Level::ViewAndApprove, &v).is_err());
    }
}

#[test]
fn a_phone_cannot_ask_for_the_tree_dump() {
    assert!(!ALLOWED.contains(&"pap_dump"));
    assert!(!is_phone_request(&Request::PapDump { window: None }));
    for level in [Level::ViewOnly, Level::ViewAndApprove] {
        for req in [
            json!({"type": "pap_dump"}),
            json!({"type": "pap_dump", "window": "Notes"}),
        ] {
            assert_eq!(vet(level, &req).unwrap_err().0, NOT_FOR_PHONES);
        }
    }
}

#[test]
fn a_phone_cannot_send_app() {
    assert!(!ALLOWED.contains(&"app"));
    let id = Uuid::new_v4();
    for op in [
        AppRequest::State,
        AppRequest::Search {
            seq: 7,
            query: "rental".into(),
        },
        AppRequest::Ask {
            id,
            job: AppJob::Tidy {
                folder: Folder::Downloads,
            },
        },
        AppRequest::Approve { id, approval: id },
        AppRequest::RemoveData,
    ] {
        let req = Request::App(op);
        assert!(!is_phone_request(&req), "{req:?}");
        let line = serde_json::to_value(&req).unwrap();
        for level in [Level::ViewOnly, Level::ViewAndApprove] {
            assert_eq!(vet(level, &line).unwrap_err().0, NOT_FOR_PHONES, "{line}");
        }
    }
}

#[test]
fn an_answer_without_a_signature_is_refused() {
    let l = Level::ViewAndApprove;
    let id = Uuid::new_v4().to_string();
    for kind in ["approve", "decline"] {
        let no_sig = vet(l, &json!({"type": kind, "id": id})).unwrap_err();
        assert_eq!(no_sig.0, "That answer couldn't be checked. Try again.");
        assert!(vet(l, &json!({"type": kind, "id": id, "sig": 5})).is_err());
        assert!(vet(l, &json!({"type": kind, "id": id, "sig": "x".repeat(201)})).is_err());
        assert!(matches!(
            vet(l, &json!({"type": kind, "id": id, "sig": "x".repeat(200)})),
            Ok(Vetted::Answer { .. })
        ));
    }
}
