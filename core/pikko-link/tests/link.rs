//! The link end to end, over a real relay, with a pretend agentd and a
//! scripted phone: pairing, the allow-list, questions, replay, revoking.

mod common;

use std::time::Duration;

use common::*;
use pikko_agent::ipc::Request;
use pikko_link::allow::Level;
use pikko_link::link::PairStatus;
use pikko_link::noise;
use pikko_link::phone::{FakePhone, Qr};
use pikko_link::store::{hex, unhex16};
use serde_json::{Value, json};

const T: Duration = Duration::from_secs(5);

/// Pairs a phone the way the person would: QR, handshake, compare codes, Allow.
async fn pair(rig: &Rig, name: &str) -> (FakePhone, noise::KeyPair, Value) {
    let info = rig.link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let (mut phone, code) = FakePhone::pair_begin(&qr, name, &keys).await.unwrap();
    // The computer shows the same name and the same code.
    let mut shown = None;
    for _ in 0..100 {
        if let PairStatus::Request {
            name: n, code: c, ..
        } = rig.link.pair_status()
        {
            shown = Some((n, c));
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (n, c) = shown.expect("a pairing request");
    assert_eq!(n, name);
    assert_eq!(c, code, "both screens show the same code");
    // Nothing is stored until Allow.
    assert!(rig.link.phones().is_empty());
    rig.link.pair_allow(&code).unwrap();
    let paired = phone.recv(T).await.unwrap();
    (phone, keys, paired)
}

async fn connect(rig: &Rig, keys: &noise::KeyPair, paired: &Value) -> FakePhone {
    let room = unhex16(paired["paired"]["room"].as_str().unwrap()).unwrap();
    let mut p = FakePhone::connect(&rig.relay, &room, &rig.link.store().public_key(), keys)
        .await
        .unwrap();
    let hello = p.recv(T).await.unwrap();
    assert_eq!(hello["hello"]["name"], "Test PC");
    assert_eq!(hello["hello"]["level"], "view_and_approve");
    p
}

async fn paired_phone(rig: &Rig) -> (FakePhone, noise::KeyPair, Value) {
    let (_pairing, keys, paired) = pair(rig, "Pixel 8").await;
    let phone = connect(rig, &keys, &paired).await;
    (phone, keys, paired)
}

#[tokio::test]
async fn pairs_with_the_qr_secret_and_a_compare_code_then_works() {
    let rig = rig().await;
    let (_p, _keys, paired) = pair(&rig, "Pixel 8").await;
    assert_eq!(paired["paired"]["level"], "view_and_approve");
    assert_eq!(rig.link.phones().len(), 1);
    assert_eq!(rig.link.phones()[0].name, "Pixel 8");
    // The QR is dead once used.
    assert_eq!(rig.link.pair_status(), PairStatus::Idle);
}

#[tokio::test]
async fn a_wrong_allow_code_allows_nothing() {
    let rig = rig().await;
    let info = rig.link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let (_phone, code) = FakePhone::pair_begin(&qr, "Pixel 8", &keys).await.unwrap();
    until("the request", || {
        matches!(rig.link.pair_status(), PairStatus::Request { .. })
    })
    .await;
    let wrong = if code == "0000" { "0001" } else { "0000" };
    assert!(rig.link.pair_allow(wrong).is_err());
    assert!(rig.link.phones().is_empty());
    rig.link.pair_deny();
    until("the pairing to end", || {
        rig.link.pair_status() == PairStatus::Idle
    })
    .await;
    assert!(rig.link.phones().is_empty());
}

#[tokio::test]
async fn a_wrong_secret_never_reaches_the_allow_prompt_and_five_tries_kill_the_qr() {
    let rig = rig().await;
    let info = rig.link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let bad = [7u8; 32];
    for _ in 0..5 {
        let _ = FakePhone::pair_begin_with_secret(&qr, &bad, "Thief", &keys).await;
        assert!(
            !matches!(rig.link.pair_status(), PairStatus::Request { .. }),
            "no prompt for a wrong secret"
        );
    }
    until("the QR to die", || {
        rig.link.pair_status() == PairStatus::Idle
    })
    .await;
    assert!(rig.link.phones().is_empty());
}

#[tokio::test]
async fn silence_after_the_handshake_forgets_the_phone() {
    let rig = rig_with(|c| c.pair_allow_wait = Duration::from_millis(400)).await;
    let info = rig.link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let (_p, _code) = FakePhone::pair_begin(&qr, "Pixel 8", &keys).await.unwrap();
    until("the request", || {
        matches!(rig.link.pair_status(), PairStatus::Request { .. })
    })
    .await;
    until("the wait to run out", || {
        rig.link.pair_status() == PairStatus::Idle
    })
    .await;
    assert!(rig.link.phones().is_empty());
}

#[tokio::test]
async fn the_qr_expires() {
    let rig = rig_with(|c| c.pair_valid = Duration::from_millis(300)).await;
    let _ = rig.link.pair_start().await.unwrap();
    until("the QR to expire", || {
        rig.link.pair_status() == PairStatus::Idle
    })
    .await;
}

#[tokio::test]
async fn a_task_a_question_and_one_answer() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let (sub, _) = p.request(1, json!({"type": "subscribe"})).await.unwrap();
    assert_eq!(sub["res"]["type"], "status");
    let (ask, events) = p
        .request(2, json!({"type": "ask", "text": "free up space"}))
        .await
        .unwrap();
    assert_eq!(ask["res"]["type"], "needs_approval");
    let qid = ask["res"]["data"]["id"].as_str().unwrap().to_string();
    // The question reaches the phone as an event with its full text.
    let mut seen = events;
    let q = match seen.iter().find(|e| e["ev"]["type"] == "question") {
        Some(q) => q.clone(),
        None => p
            .wait_for(T, |m| m["ev"]["type"] == "question")
            .await
            .unwrap(),
    };
    assert_eq!(q["ev"]["data"]["id"], qid.as_str());
    assert_eq!(q["ev"]["data"]["details"][0], "old.iso");
    // The request was made on behalf of the phone, by name.
    let seen_by_agentd = rig.agentd.seen.lock().unwrap().clone();
    assert!(seen_by_agentd.iter().any(|r| matches!(r,
        Request::OnBehalf { from, request } if from == "Pixel 8" && matches!(**request, Request::Ask { .. }))));
    // Approve once.
    let (done, ev) = p.answer(3, &qid, true).await.unwrap();
    assert_eq!(done["res"]["type"], "done");
    seen.extend(ev);
    // A second answer is refused, from the same phone or any other.
    let (again, _) = p.answer(4, &qid, true).await.unwrap();
    assert_eq!(again["refused"], "That question was already answered.");
    let (other, _) = p.answer(5, &qid, false).await.unwrap();
    assert!(other["refused"].is_string());
    let approves = rig
        .agentd
        .inner_seen()
        .into_iter()
        .filter(|r| matches!(r, Request::Approve { .. } | Request::Decline { .. }))
        .count();
    assert_eq!(approves, 1, "agentd was asked once");
}

#[tokio::test]
async fn a_question_nobody_showed_this_phone_cannot_be_answered() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    // Raised on the computer; this phone never subscribed, so it was never shown.
    let id = rig.agentd.raise("Delete things?", &["a"]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (r, _) = p.answer(1, &id.to_string(), true).await.unwrap();
    assert_eq!(r["refused"], "That question isn't one I showed this phone.");
    // An id that never existed.
    let (r, _) = p.answer(2, &uuid_like(), true).await.unwrap();
    assert!(r["refused"].is_string());
    assert!(
        rig.agentd
            .inner_seen()
            .iter()
            .all(|r| !matches!(r, Request::Approve { .. }))
    );
}

fn uuid_like() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[tokio::test]
async fn a_question_expires_after_its_time() {
    let rig = rig_with(|c| c.question_ttl = Duration::from_millis(500)).await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    p.request(1, json!({"type": "subscribe"})).await.unwrap();
    let (ask, _) = p
        .request(2, json!({"type": "ask", "text": "x"}))
        .await
        .unwrap();
    let qid = ask["res"]["data"]["id"].as_str().unwrap().to_string();
    let closed = p
        .wait_for(T, |m| {
            m["ev"]["type"] == "question_closed" && m["ev"]["data"]["how"] == "expired"
        })
        .await
        .unwrap();
    assert_eq!(closed["ev"]["data"]["id"], qid.as_str());
    let (late, _) = p.answer(3, &qid, true).await.unwrap();
    assert_eq!(
        late["refused"],
        "That question ran out of time. Ask again if you still want it."
    );
    assert!(
        rig.agentd
            .inner_seen()
            .iter()
            .all(|r| !matches!(r, Request::Approve { .. }))
    );
}

#[tokio::test]
async fn nothing_outside_the_allow_list_reaches_agentd() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let forbidden = [
        json!({"type": "set_tier", "action": "storage.delete", "tier": "just_does_it"}),
        json!({"type": "set_cloud_key", "key": "sk-nope"}),
        json!({"type": "set_cloud_cap", "usd_per_month": 1000}),
        json!({"type": "set_device_only", "on": false}),
        json!({"type": "set_pref", "pref": {"tone": "brief"}}),
        json!({"type": "empty_staging"}),
        json!({"type": "invoke", "tool": "apps.install", "args": {}}),
        json!({"type": "clear_safe_mode"}),
        json!({"type": "undo"}),
        json!({"type": "look"}),
        json!({"type": "on_behalf", "from": "x", "request": {"type": "status"}}),
        json!({"type": "ASK", "text": "x"}),
        json!({"type": "ask ", "text": "x"}),
        json!({"nope": 1}),
    ];
    for (i, req) in forbidden.into_iter().enumerate() {
        let (r, _) = p.request(100 + i as u64, req.clone()).await.unwrap();
        assert!(r["refused"].is_string(), "{req} -> {r}");
    }
    assert!(
        rig.agentd.inner_seen().is_empty(),
        "agentd saw: {:?}",
        rig.agentd.inner_seen()
    );
}

#[tokio::test]
async fn a_do_cannot_override_the_shared_screen_stop_and_an_ask_is_plain() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let _ = p
        .request(
            1,
            json!({"type": "do", "goal": "g", "allow_while_shared": true}),
        )
        .await
        .unwrap();
    let _ = p
        .request(
            2,
            json!({"type": "ask", "text": "t", "stream": true, "accept": ["file_results"]}),
        )
        .await
        .unwrap();
    let seen = rig.agentd.inner_seen();
    assert!(seen.iter().any(|r| matches!(r,
        Request::Do { goal, allow_while_shared: false, show_me: false } if goal == "g")));
    assert!(seen.iter().any(|r| matches!(r,
        Request::Ask { text, stream: false, accept } if text == "t" && accept.is_empty())));
}

#[tokio::test]
async fn view_only_phones_can_look_but_not_change() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let id = rig.link.phones()[0].id.clone();
    assert!(rig.link.set_level(&id, Level::ViewOnly));
    for (n, req) in [
        json!({"type": "ask", "text": "x"}),
        json!({"type": "do", "goal": "x"}),
        json!({"type": "stop"}),
        json!({"type": "approve", "id": uuid_like()}),
    ]
    .into_iter()
    .enumerate()
    {
        let (r, _) = p.request(n as u64 + 1, req).await.unwrap();
        assert_eq!(
            r["refused"],
            "This phone can only look, not change anything."
        );
    }
    let (r, _) = p.request(9, json!({"type": "status"})).await.unwrap();
    assert_eq!(r["res"]["type"], "status");
    let (r, _) = p.request(10, json!({"type": "snapshot"})).await.unwrap();
    assert_eq!(r["res"]["type"], "snapshot");
}

#[tokio::test]
async fn a_picture_bigger_than_one_noise_message_arrives_whole() {
    let rig = rig().await;
    *rig.agentd.snapshot_len.lock().unwrap() = 300_000;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let (r, _) = p.request(1, json!({"type": "snapshot"})).await.unwrap();
    assert_eq!(
        r["res"]["data"]["jpeg_base64"].as_str().unwrap().len(),
        300_000
    );
}

#[tokio::test]
async fn a_replayed_frame_ends_the_connection_and_runs_nothing_twice() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let (_r, _) = p.request(1, json!({"type": "history"})).await.unwrap();
    let before = rig.agentd.inner_seen().len();
    let frame = p.sent_frames.last().unwrap().clone();
    p.send_raw(frame).await.unwrap();
    // The link cannot decrypt the repeat and hangs up.
    let r = p.recv(Duration::from_secs(2)).await;
    assert!(r.is_err(), "{r:?}");
    assert_eq!(rig.agentd.inner_seen().len(), before);
}

#[tokio::test]
async fn a_repeated_counter_is_refused() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let (_r, _) = p.request(1, json!({"type": "history"})).await.unwrap();
    // Valid encryption, but the same `n` again.
    p.send_numbered(json!({"n": 1, "id": 2, "req": {"type": "history"}}))
        .await
        .unwrap();
    let m = p.recv(T).await.unwrap();
    assert_eq!(m["refused"], "That message was already seen.");
    assert_eq!(rig.agentd.inner_seen().len(), 1);
}

#[tokio::test]
async fn too_many_requests_in_a_minute_are_refused() {
    let rig = rig_with(|c| c.requests_per_minute = 3).await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    for i in 1..=3 {
        let (r, _) = p.request(i, json!({"type": "status"})).await.unwrap();
        assert_eq!(r["res"]["type"], "status");
    }
    let (r, _) = p.request(4, json!({"type": "status"})).await.unwrap();
    assert!(r["refused"].as_str().unwrap().starts_with("Slow down"));
}

#[tokio::test]
async fn removing_a_phone_closes_it_and_the_next_message_is_refused() {
    let rig = rig().await;
    let (mut p, keys, paired) = paired_phone(&rig).await;
    let (r, _) = p.request(1, json!({"type": "status"})).await.unwrap();
    assert_eq!(r["res"]["type"], "status");
    let id = rig.link.phones()[0].id.clone();
    assert!(rig.link.remove(&id));
    assert!(rig.link.phones().is_empty());
    // Told, then closed.
    let told = p
        .wait_for(T, |m| m["ev"]["type"] == "revoked")
        .await
        .unwrap();
    assert_eq!(told["ev"]["type"], "revoked");
    let after = p.send(json!({"id": 2, "req": {"type": "status"}})).await;
    if after.is_ok() {
        assert!(p.recv(Duration::from_secs(2)).await.is_err());
    }
    // It cannot come back: its key is gone, so no handshake is answered.
    let room = unhex16(paired["paired"]["room"].as_str().unwrap()).unwrap();
    let back = FakePhone::connect(&rig.relay, &room, &rig.link.store().public_key(), &keys).await;
    assert!(back.is_err());
    // Only the one status it was allowed to send before it was removed.
    let seen = rig.agentd.inner_seen();
    assert_eq!(seen, vec![Request::Status], "{seen:?}");
}

#[tokio::test]
async fn remove_all_replaces_the_computers_key() {
    let rig = rig().await;
    let (_p, _k, _paired) = paired_phone(&rig).await;
    let before = rig.link.store().public_key();
    assert_eq!(rig.link.remove_all(), 1);
    assert_ne!(rig.link.store().public_key(), before);
    assert!(rig.link.phones().is_empty());
}

#[tokio::test]
async fn another_phones_key_gets_no_answer_in_this_room() {
    let rig = rig().await;
    let (_p, _k, paired) = paired_phone(&rig).await;
    let room = unhex16(paired["paired"]["room"].as_str().unwrap()).unwrap();
    let stranger = noise::generate().unwrap();
    let r = FakePhone::connect(&rig.relay, &room, &rig.link.store().public_key(), &stranger).await;
    assert!(r.is_err());
}

#[tokio::test]
async fn the_pairing_room_does_not_accept_ordinary_connections() {
    let rig = rig().await;
    let info = rig.link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let r = FakePhone::connect(&rig.relay, &qr.room, &qr.computer_key, &keys).await;
    assert!(r.is_err());
    let _ = hex(&qr.room);
}

#[tokio::test]
async fn the_control_socket_says_which_phones_are_connected() {
    use pikko_link::control;
    let rig = rig().await;
    let (_pairing, keys, paired) = pair(&rig, "Pixel 8").await;
    // Paired but not connected: listed, and not connected.
    let r = control::handle(&rig.link, &json!({"cmd": "phones"})).await;
    assert_eq!(r["phones"][0]["connected"], false);
    let s = control::handle(&rig.link, &json!({"cmd": "status"})).await;
    assert_eq!(s["ok"], true);
    assert_eq!(s["connected"], json!([]));
    assert_eq!(s["paired"], 1);

    let mut phone = connect(&rig, &keys, &paired).await;
    until("the phone to show as connected", || {
        rig.link.connected_names() == vec!["Pixel 8".to_string()]
    })
    .await;
    let r = control::handle(&rig.link, &json!({"cmd": "phones"})).await;
    assert_eq!(r["phones"][0]["connected"], true);
    let s = control::handle(&rig.link, &json!({"cmd": "status"})).await;
    assert_eq!(s["connected"], json!(["Pixel 8"]));

    // The phone goes away: not connected any more.
    drop(phone.recv(Duration::from_millis(1)).await);
    drop(phone);
    until("the phone to show as gone", || {
        rig.link.connected_names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_removed_phone_is_not_connected() {
    let rig = rig().await;
    let (_p, keys, paired) = pair(&rig, "Pixel 8").await;
    let _phone = connect(&rig, &keys, &paired).await;
    until("connected", || !rig.link.connected_names().is_empty()).await;
    let id = rig.link.phones()[0].id.clone();
    assert!(rig.link.remove(&id));
    until("not connected", || rig.link.connected_names().is_empty()).await;
}

fn approves(rig: &Rig) -> usize {
    rig.agentd
        .inner_seen()
        .iter()
        .filter(|r| matches!(r, Request::Approve { .. } | Request::Decline { .. }))
        .count()
}

/// Subscribes and raises a question the phone is shown; returns its id.
async fn shown_question(p: &mut FakePhone) -> String {
    p.request(1, json!({"type": "subscribe"})).await.unwrap();
    let (ask, _) = p
        .request(2, json!({"type": "ask", "text": "free up space"}))
        .await
        .unwrap();
    ask["res"]["data"]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_phone_on_protocol_1_is_told_to_update_and_nothing_is_stored() {
    let rig = rig().await;
    let info = rig.link.pair_start().await.unwrap();
    let qr = Qr::parse(&info.fragment).unwrap();
    let keys = noise::generate().unwrap();
    let (mut phone, _code) =
        FakePhone::pair_begin_with_payload(&qr, &keys, json!({"v": 1, "name": "Old phone"}))
            .await
            .unwrap();
    let r = phone.recv(T).await.unwrap();
    assert_eq!(r["refused"], "Update the Plutos app");
    assert!(rig.link.phones().is_empty());
    assert!(!matches!(
        rig.link.pair_status(),
        PairStatus::Request { .. }
    ));
}

#[tokio::test]
async fn a_phone_with_a_missing_or_bad_approval_key_is_refused() {
    for payload in [
        json!({"v": 2, "name": "No key"}),
        json!({"v": 2, "name": "Junk", "approval_key": "not base64!"}),
        json!({"v": 2, "name": "Short", "approval_key": "AAAA"}),
        json!({"v": 2, "name": "Off curve", "approval_key": base64_of(&[4u8; 65])}),
        json!({"v": 2, "name": "Number", "approval_key": 7}),
    ] {
        let rig = rig().await;
        let info = rig.link.pair_start().await.unwrap();
        let qr = Qr::parse(&info.fragment).unwrap();
        let keys = noise::generate().unwrap();
        let (mut phone, _) = FakePhone::pair_begin_with_payload(&qr, &keys, payload.clone())
            .await
            .unwrap();
        let r = phone.recv(T).await.unwrap();
        assert_eq!(r["refused"], "Update the Plutos app", "{payload}");
        assert!(rig.link.phones().is_empty());
    }
}

fn base64_of(b: &[u8]) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b)
}

#[tokio::test]
async fn a_signed_answer_reaches_agentd_as_an_approval() {
    let rig = rig().await;
    let (mut p, _k, _paired) = paired_phone(&rig).await;
    let qid = shown_question(&mut p).await;
    let (done, _) = p.answer(3, &qid, true).await.unwrap();
    assert_eq!(done["res"]["type"], "done", "{done}");
    let seen = rig.agentd.inner_seen();
    assert!(
        seen.iter()
            .any(|r| matches!(r, Request::Approve { id } if id.to_string() == qid))
    );
}

#[tokio::test]
async fn an_answer_with_the_wrong_signature_or_none_reaches_nothing() {
    let rig = rig().await;
    let (mut p, _k, paired) = paired_phone(&rig).await;
    let qid = shown_question(&mut p).await;
    let room = paired["paired"]["room"].as_str().unwrap().to_string();
    let bad = "That answer couldn't be checked. Try again.";
    // A signature made for another question.
    let other = p.sign_answer(&room, &uuid_like(), true);
    let (r, _) = p
        .request(3, json!({"type": "approve", "id": qid, "sig": other}))
        .await
        .unwrap();
    assert_eq!(r["refused"], bad);
    // A signature for the opposite answer.
    let flipped = p.sign_answer(&room, &qid, false);
    let (r, _) = p
        .request(4, json!({"type": "approve", "id": qid, "sig": flipped}))
        .await
        .unwrap();
    assert_eq!(r["refused"], bad);
    // A signature for another room.
    let elsewhere = p.sign_answer(&"00".repeat(16), &qid, true);
    let (r, _) = p
        .request(5, json!({"type": "approve", "id": qid, "sig": elsewhere}))
        .await
        .unwrap();
    assert_eq!(r["refused"], bad);
    // No signature, and garbage.
    let (r, _) = p
        .request(6, json!({"type": "approve", "id": qid}))
        .await
        .unwrap();
    assert_eq!(r["refused"], bad);
    let (r, _) = p
        .request(7, json!({"type": "approve", "id": qid, "sig": "////"}))
        .await
        .unwrap();
    assert_eq!(r["refused"], bad);
    assert_eq!(approves(&rig), 0, "agentd received nothing");
    // The question is still open: a bad try did not close it.
    let (ok, _) = p.answer(8, &qid, true).await.unwrap();
    assert_eq!(ok["res"]["type"], "done", "{ok}");
}

#[tokio::test]
async fn the_same_signed_answer_sent_twice_reaches_agentd_once() {
    let rig = rig().await;
    let (mut p, _k, paired) = paired_phone(&rig).await;
    let qid = shown_question(&mut p).await;
    let room = paired["paired"]["room"].as_str().unwrap().to_string();
    let sig = p.sign_answer(&room, &qid, true);
    let req = json!({"type": "approve", "id": qid, "sig": sig});
    let (first, _) = p.request(3, req.clone()).await.unwrap();
    assert_eq!(first["res"]["type"], "done", "{first}");
    let (second, _) = p.request(4, req).await.unwrap();
    assert_eq!(second["refused"], "That question was already answered.");
    assert_eq!(approves(&rig), 1);
}
