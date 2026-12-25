//! A small app run through the harness, on the host's path: only the exact
//! shape of one of its own calls reaches `handle`.

use std::cell::Cell;
use std::rc::Rc;

use plutos_app::testing::Harness;
use plutos_app::{App, AppCtx, Call, CallError, Host, erase};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "call",
    content = "args",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum DemoCall {
    DemoPing,
    DemoEcho { text: String },
}

impl Call for DemoCall {
    fn namespace(&self) -> &'static str {
        "demo"
    }

    fn check(&self) -> Result<(), String> {
        match self {
            DemoCall::DemoEcho { text } if text.chars().count() > 10 => Err("text too long".into()),
            _ => Ok(()),
        }
    }
}

/// Counts the calls that reach `handle`.
struct Demo {
    handled: Rc<Cell<u32>>,
}

impl App for Demo {
    type Call = DemoCall;

    async fn handle(&self, call: DemoCall, ctx: &AppCtx) -> Result<Value, String> {
        self.handled.set(self.handled.get() + 1);
        match call {
            DemoCall::DemoPing => {
                ctx.emit("pinged", json!({ "win": ctx.win_id() }));
                Ok(json!("pong"))
            }
            DemoCall::DemoEcho { text } if text == "fail" => Err("That didn't work.".into()),
            DemoCall::DemoEcho { text } => Ok(json!({ "text": text })),
        }
    }
}

const OWNS: &[&str] = &["demo"];

fn demo() -> (Harness, Rc<Cell<u32>>) {
    let handled = Rc::new(Cell::new(0));
    let app = Demo {
        handled: handled.clone(),
    };
    (Harness::new(app, OWNS), handled)
}

const NOT_UNDERSTOOD: &str = "I didn't understand that request.";

#[test]
fn own_calls_reach_the_app() {
    let (h, handled) = demo();
    assert_eq!(
        h.call(r#"{"id":1,"body":{"call":"demo_ping"}}"#),
        json!({"id": 1, "ok": "pong", "err": null})
    );
    assert_eq!(
        h.call(r#"{"id":2,"body":{"call":"demo_echo","args":{"text":"hi"}}}"#),
        json!({"id": 2, "ok": {"text": "hi"}, "err": null})
    );
    // The app's own words come back as they are.
    assert_eq!(
        h.call(r#"{"id":3,"body":{"call":"demo_echo","args":{"text":"fail"}}}"#),
        json!({"id": 3, "ok": null, "err": "That didn't work."})
    );
    assert_eq!(handled.get(), 3);
}

#[test]
fn shared_calls_are_the_hosts() {
    let (h, handled) = demo();
    assert_eq!(
        h.call(r#"{"id":4,"body":{"call":"app_ready"}}"#),
        json!({"id": 4, "ok": {"state": null}, "err": null})
    );
    assert_eq!(
        h.call(r#"{"id":5,"body":{"call":"app_set_title","args":{"title":"Hi"}}}"#),
        json!({"id": 5, "ok": null, "err": null})
    );
    assert_eq!(handled.get(), 0);
}

#[test]
fn exact_shape_is_required() {
    let (h, handled) = demo();
    for raw in [
        // An extra field.
        r#"{"id":1,"body":{"call":"demo_echo","args":{"text":"hi","more":1}}}"#,
        // A missing field.
        r#"{"id":1,"body":{"call":"demo_echo","args":{}}}"#,
        r#"{"id":1,"body":{"call":"demo_echo"}}"#,
        // Args on a call that has none.
        r#"{"id":1,"body":{"call":"demo_ping","args":{}}}"#,
        r#"{"id":1,"body":{"call":"demo_ping","args":null}}"#,
        // The wrong type, and a call the app doesn't have.
        r#"{"id":1,"body":{"call":"demo_echo","args":{"text":5}}}"#,
        r#"{"id":1,"body":{"call":"demo_nope"}}"#,
    ] {
        assert_eq!(
            h.call(raw),
            json!({"id": 1, "ok": null, "err": NOT_UNDERSTOOD}),
            "{raw}"
        );
    }
    // A call the app owns by name but whose namespace() says otherwise.
    struct NoHost;
    impl Host for NoHost {
        fn emit(&self, _: &str, _: Value) {}
    }
    let ctx = AppCtx::new(1, Rc::new(NoHost));
    let app = erase(Demo {
        handled: handled.clone(),
    });
    let refused = app.call("elsewhere", &json!({"call": "demo_ping"}), &ctx);
    assert!(matches!(refused, Err(CallError::NotAllowed(_))));
    assert_eq!(handled.get(), 0, "nothing reached handle");
}

#[test]
fn check_limits_are_malformed() {
    let (h, handled) = demo();
    assert_eq!(
        h.call(r#"{"id":9,"body":{"call":"demo_echo","args":{"text":"eleven char"}}}"#),
        json!({"id": 9, "ok": null, "err": NOT_UNDERSTOOD})
    );
    assert_eq!(handled.get(), 0);
    assert_eq!(
        h.call(r#"{"id":9,"body":{"call":"demo_echo","args":{"text":"ten chars!"}}}"#)["ok"],
        json!({"text": "ten chars!"})
    );
    assert_eq!(handled.get(), 1);
}

#[test]
fn refusals_carry_the_id_and_the_bridges_words() {
    let (h, handled) = demo();
    assert_eq!(
        h.call(r#"{"id":6,"body":{"call":"agent_ask","args":{"text":"hi"}}}"#),
        json!({"id": 6, "ok": null, "err": "This app can't do that."})
    );
    assert_eq!(
        h.call(r#"{"id":7,"body":{"call":"demo_ping"},"tab":0}"#),
        json!({"id": 7, "ok": null, "err": NOT_UNDERSTOOD})
    );
    let big = format!(
        r#"{{"id":8,"body":{{"call":"demo_echo","args":{{"text":"{}"}}}}}}"#,
        "a".repeat(plutos_app::MAX_CALL_BYTES)
    );
    // Too large to read, so its id is not read either.
    assert_eq!(
        h.call(&big),
        json!({"id": 0, "ok": null, "err": "That was too much to send at once."})
    );
    assert_eq!(
        h.call("not json"),
        json!({"id": 0, "ok": null, "err": NOT_UNDERSTOOD})
    );
    assert_eq!(handled.get(), 0);
}

#[test]
fn events_are_recorded() {
    let (h, _) = demo();
    assert!(h.events().is_empty());
    h.call(r#"{"id":1,"body":{"call":"demo_ping"}}"#);
    h.call(r#"{"id":2,"body":{"call":"demo_ping"}}"#);
    assert_eq!(
        h.events(),
        [
            ("pinged".to_string(), json!({"win": 1})),
            ("pinged".to_string(), json!({"win": 1})),
        ]
    );
}

/// Asks for a password in the host's field and says only how long it was.
struct Asker;

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "call",
    content = "args",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum AskCall {
    AskLength,
}

impl Call for AskCall {
    fn namespace(&self) -> &'static str {
        "ask"
    }
}

impl App for Asker {
    type Call = AskCall;

    async fn handle(&self, _call: AskCall, ctx: &AppCtx) -> Result<Value, String> {
        match ctx.ask_secret("App password", "Password").await {
            Some(secret) => Ok(json!(secret.expose().len())),
            None => Ok(Value::Null),
        }
    }
}

#[test]
fn the_hosts_password_field_answers_what_the_person_typed() {
    let h = Harness::new(Asker, &["ask"]);
    let ask = || h.call(r#"{"id":1,"body":{"call":"ask_length"}}"#)["ok"].clone();
    h.will_type(Some("hunter22"));
    h.will_type(None);
    assert_eq!(ask(), json!(8));
    // Cancel, and then nothing queued: no password either way.
    assert_eq!(ask(), Value::Null);
    assert_eq!(ask(), Value::Null);
    assert_eq!(h.secrets_asked(), ["App password"; 3]);

    // A host without a field (the trait's own answer) has no password.
    struct NoField;
    impl Host for NoField {
        fn emit(&self, _: &str, _: Value) {}
    }
    let ctx = AppCtx::new(1, Rc::new(NoField));
    let app = erase(Asker);
    let running = app
        .call("ask", &json!({"call": "ask_length"}), &ctx)
        .unwrap_or_else(|_| panic!("routed"));
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    let mut running = running;
    assert_eq!(
        running.as_mut().poll(&mut cx),
        std::task::Poll::Ready(Ok(Value::Null))
    );
}
