//! The phone link against the real agentd, in the rig (desktop/docker/cc-tests/
//! t_phone_control.sh): a real relay and link in this process, the real agentd
//! on its socket with its real screen helper, and a scripted phone.
//!
//! Ignored by default: it needs agentd. The rig test runs it with
//! `--ignored` and PIKKO_RIG_AGENTD_SOCKET set.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use pikko_agent::secrets::MemoryStore;
use pikko_link::link::{Config, Link, PairStatus};
use pikko_link::noise;
use pikko_link::phone::{FakePhone, Qr};
use pikko_link::store::{Store, unhex16};
use serde_json::{Value, json};

const T: Duration = Duration::from_secs(60);

async fn relay() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = pikko_relay::serve(
            listener,
            pikko_relay::Config::default(),
            std::future::pending(),
        )
        .await;
    });
    format!("ws://{addr}")
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..100 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
#[ignore = "needs agentd (run by desktop/docker/cc-tests/t_phone_control.sh)"]
async fn a_phone_pairs_asks_answers_looks_and_is_removed() {
    let socket = std::env::var("PIKKO_RIG_AGENTD_SOCKET").expect("PIKKO_RIG_AGENTD_SOCKET");
    let relay = relay().await;
    let mut cfg = Config::new(relay.clone(), socket.into());
    cfg.computer_name = "Rig PC".into();
    let link = Link::start(cfg, Store::open(Arc::new(MemoryStore::default())).unwrap());
    tokio::time::sleep(Duration::from_millis(300)).await;

    // ---- pair: QR secret, compare code on both screens, Allow on the computer
    let info = link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let (mut pairing, code) = FakePhone::pair_begin(&qr, "Pixel 8", &keys).await.unwrap();
    until("the pairing request", || {
        matches!(link.pair_status(), PairStatus::Request { .. })
    })
    .await;
    match link.pair_status() {
        PairStatus::Request { name, code: c, .. } => {
            assert_eq!(name, "Pixel 8");
            assert_eq!(c, code);
        }
        other => panic!("{other:?}"),
    }
    assert!(link.phones().is_empty(), "nothing stored before Allow");
    link.pair_allow(&code).unwrap();
    let paired = pairing.recv(T).await.unwrap();
    let room = unhex16(paired["paired"]["room"].as_str().unwrap()).unwrap();
    let mut phone = FakePhone::connect(&relay, &room, &link.store().public_key(), &keys)
        .await
        .unwrap();
    assert_eq!(phone.recv(T).await.unwrap()["hello"]["name"], "Rig PC");
    let (sub, _) = phone
        .request(1, json!({"type": "subscribe"}))
        .await
        .unwrap();
    assert_eq!(sub["res"]["type"], "status");
    assert!(sub["res"]["data"]["protocol"].as_u64().unwrap() >= 4);

    // ---- a question raised by a task, answered from the phone; History says who
    let (ask, mut events) = phone
        .request(2, json!({"type": "ask", "text": "free up space"}))
        .await
        .unwrap();
    assert_eq!(ask["res"]["type"], "needs_approval", "{ask}");
    let qid = ask["res"]["data"]["id"].as_str().unwrap().to_string();
    let q = match events.iter().find(|e| e["ev"]["type"] == "question") {
        Some(q) => q.clone(),
        None => phone
            .wait_for(T, |m| m["ev"]["type"] == "question")
            .await
            .unwrap(),
    };
    assert_eq!(q["ev"]["data"]["id"], qid.as_str());
    assert!(!q["ev"]["data"]["details"].as_array().unwrap().is_empty());
    let (done, ev) = phone
        .request(3, json!({"type": "approve", "id": qid}))
        .await
        .unwrap();
    assert_eq!(done["res"]["type"], "done", "{done}");
    events.extend(ev);
    let (hist, _) = phone.request(4, json!({"type": "history"})).await.unwrap();
    assert_eq!(hist["res"]["data"][0]["by"], "Pixel 8", "{hist}");

    // ---- a screen task: its start question, then Progress to the end
    let (started, _) = phone
        .request(5, json!({"type": "do", "goal": "Say you are done"}))
        .await
        .unwrap();
    assert_eq!(started["res"]["type"], "needs_approval", "{started}");
    let sid = started["res"]["data"]["id"].as_str().unwrap().to_string();
    let (go, _) = phone
        .request(6, json!({"type": "approve", "id": sid}))
        .await
        .unwrap();
    assert_eq!(go["res"]["type"], "session", "{go}");
    let end = phone
        .wait_for(T, |m| {
            m["ev"]["type"] == "progress" && m["ev"]["data"]["phase"] == "done"
        })
        .await
        .unwrap();
    assert_eq!(end["ev"]["data"]["text"], "All done from the phone.");

    // ---- the picture: one redacted JPEG, at most 720 wide
    let (snap, _) = phone.request(7, json!({"type": "snapshot"})).await.unwrap();
    assert_eq!(snap["res"]["type"], "snapshot", "{snap}");
    let d = &snap["res"]["data"];
    assert!(d["width"].as_u64().unwrap() <= 720);
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(d["jpeg_base64"].as_str().unwrap())
        .unwrap();
    let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    assert_eq!(img.width() as u64, d["width"].as_u64().unwrap());

    // ---- things a phone must never reach are refused, and agentd's tiers are untouched
    for req in [
        json!({"type": "set_tier", "action": "storage.delete", "tier": "just_does_it"}),
        json!({"type": "set_cloud_cap", "usd_per_month": 1000}),
    ] {
        let (r, _) = phone.request(20, req).await.unwrap();
        assert!(r["refused"].is_string(), "{r}");
    }

    // ---- remove the phone: the next message is refused, and it cannot come back
    let id = link.phones()[0].id.clone();
    assert!(link.remove(&id));
    let told = phone
        .wait_for(Duration::from_secs(10), |m| m["ev"]["type"] == "revoked")
        .await
        .unwrap();
    assert_eq!(told["ev"]["type"], "revoked");
    let _ = phone
        .send(json!({"id": 30, "req": {"type": "status"}}))
        .await;
    assert!(phone.recv(Duration::from_secs(3)).await.is_err());
    assert!(
        FakePhone::connect(&relay, &room, &link.store().public_key(), &keys)
            .await
            .is_err()
    );
    link.shutdown();
    let _: Option<Value> = None;
}
