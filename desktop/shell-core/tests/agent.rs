//! The shell's agentd client, against a scripted fake agentd on a Unix socket.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use pikko_bridge::AgentCard;
use pikko_ipc::{Request, Response, StatusInfo, TierItem, Where};
use pikko_shell_core::agent::{
    AgentClient, AgentDown, AgentSignal, AskActivity, AskEvent, Backoff, clean_ask_text,
};
use pikko_shell_core::indicator::{IndicatorKind, IndicatorModel};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

// ------------------------------------------------------------ the fake

/// A fresh, short socket path (macOS caps them at 104 bytes).
fn sock_path() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "pkac-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("a.sock")
}

fn bind(path: &Path) -> UnixListener {
    let _ = std::fs::remove_file(path);
    UnixListener::bind(path).unwrap()
}

struct Conn {
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
}

impl Conn {
    async fn accept(l: &UnixListener) -> Conn {
        let (s, _) = timeout(Duration::from_secs(10), l.accept())
            .await
            .expect("a client connects")
            .unwrap();
        let (r, w) = s.into_split();
        Conn {
            r: BufReader::new(r),
            w,
        }
    }

    /// The next request line as JSON (`None` once the client hung up).
    async fn read(&mut self) -> Option<Value> {
        let mut line = String::new();
        let n = timeout(Duration::from_secs(10), self.r.read_line(&mut line))
            .await
            .expect("a request line")
            .unwrap();
        (n > 0).then(|| serde_json::from_str(&line).unwrap())
    }

    async fn send(&mut self, r: &Response) {
        let mut line = serde_json::to_string(r).unwrap();
        line.push('\n');
        self.w.write_all(line.as_bytes()).await.unwrap();
    }

    /// Writes all of `rs` at once, ignoring a client that already hung up.
    async fn send_lossy(&mut self, rs: &[Response]) {
        let mut out = String::new();
        for r in rs {
            out.push_str(&serde_json::to_string(r).unwrap());
            out.push('\n');
        }
        let _ = self.w.write_all(out.as_bytes()).await;
    }

    async fn send_raw(&mut self, line: &str) {
        self.w.write_all(line.as_bytes()).await.unwrap();
        self.w.write_all(b"\n").await.unwrap();
    }

    /// Answers the client's protocol probe the way a current agentd does.
    async fn answer_status(&mut self, protocol: u32) {
        assert_eq!(self.read().await, Some(json!({"type": "status"})));
        self.send(&Response::Status(status(protocol, false))).await;
    }

    /// Answers the probe the way agentd 0.3.x does (it has no `status`).
    async fn answer_status_old(&mut self) {
        assert_eq!(self.read().await, Some(json!({"type": "status"})));
        self.send_raw(r#"{"type":"error","data":{"message":"I didn't understand that request."}}"#)
            .await;
    }

    /// True if the client hung up within `wait`.
    async fn hung_up_within(&mut self, wait: Duration) -> bool {
        let mut b = [0u8; 1];
        matches!(
            timeout(wait, self.r.read(&mut b)).await,
            Ok(Ok(0)) | Ok(Err(_))
        )
    }
}

fn status(protocol: u32, cloud_in_use: bool) -> StatusInfo {
    StatusInfo {
        protocol,
        version: "0.4.0".into(),
        device_only: false,
        cloud_configured: true,
        safe_mode: None,
        locked: false,
        cloud_in_use,
        features: vec![],
        cap_usd_per_month: None,
        screen_session: false,
    }
}

fn done(message: &str) -> Response {
    Response::Done {
        message: message.into(),
        place: Some(Where::Device),
        change_id: None,
        result: None,
    }
}

/// The client's signals, polled all the time (the stream is lazy).
fn signals(client: &AgentClient) -> mpsc::UnboundedReceiver<AgentSignal> {
    let (tx, rx) = mpsc::unbounded_channel();
    let stream = client.signals();
    tokio::spawn(async move {
        let mut stream = std::pin::pin!(stream);
        while let Some(s) = stream.next().await {
            if tx.send(s).is_err() {
                return;
            }
        }
    });
    rx
}

async fn next_signal(
    s: &mut mpsc::UnboundedReceiver<AgentSignal>,
    within: Duration,
) -> AgentSignal {
    timeout(within, s.recv())
        .await
        .expect("a signal in time")
        .expect("the stream goes on")
}

async fn next_activity(rx: &mut mpsc::UnboundedReceiver<AskActivity>) -> AskActivity {
    timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("ask activity in time")
        .expect("the channel stays open")
}

// ------------------------------------------------------------- asking

#[tokio::test]
async fn ask_reads_working_lines_then_reply() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        assert_eq!(
            c.read().await,
            Some(json!({"type": "ask", "text": "make the text bigger", "stream": true}))
        );
        c.send(&Response::Working { place: None }).await;
        c.send(&Response::Working {
            place: Some(Where::Device),
        })
        .await;
        c.send(&done("Made the text bigger.")).await;
    });
    let client = AgentClient::new(&path);
    let mut seen = Vec::new();
    let reply = client
        .ask("make the text bigger", |w| seen.push(w))
        .await
        .unwrap();
    assert_eq!(seen, vec![None, Some(Where::Device)]);
    assert_eq!(reply, done("Made the text bigger."));
    fake.await.unwrap();
}

#[tokio::test]
async fn ask_to_an_old_agentd_does_not_stream() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status_old().await;
        // 0.3.0's Ask has only `text`.
        assert_eq!(c.read().await, Some(json!({"type": "ask", "text": "hi"})));
        c.send_raw(r#"{"type":"done","data":{"message":"Hello."}}"#)
            .await;
    });
    let client = AgentClient::new(&path);
    let mut seen = Vec::new();
    let reply = client.ask("hi", |w| seen.push(w)).await.unwrap();
    assert!(seen.is_empty());
    assert_eq!(
        reply,
        Response::Done {
            message: "Hello.".into(),
            place: None,
            change_id: None,
            result: None
        }
    );
    fake.await.unwrap();
}

#[tokio::test]
async fn ask_strips_nul_and_control_characters_before_agentd_sees_them() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        let req = c.read().await.unwrap();
        assert_eq!(req["text"], json!("open\nthe\tbin [31m now"));
        c.send(&done("ok")).await;
    });
    let client = AgentClient::new(&path);
    client
        .ask("open\0\n\rthe\t\u{1b}bin [31m\u{7f}\u{85} now", |_| {})
        .await
        .unwrap();
    fake.await.unwrap();
}

#[test]
fn clean_ask_text_keeps_words_newlines_and_tabs() {
    assert_eq!(clean_ask_text("a\0b"), "ab");
    assert_eq!(clean_ask_text("one\ntwo\tthree"), "one\ntwo\tthree");
    assert_eq!(clean_ask_text("\u{1b}[2Jclear\r\u{7}"), "[2Jclear");
    assert_eq!(clean_ask_text("\u{9c}C1\u{80}"), "C1");
    assert_eq!(clean_ask_text("தமிழ் café ✓"), "தமிழ் café ✓");
}

#[tokio::test]
async fn missing_socket_is_agent_down() {
    let path = sock_path(); // nothing listens here
    let client = AgentClient::new(&path);
    assert_eq!(client.ask("hi", |_| {}).await, Err(AgentDown));
    assert_eq!(client.call(Request::Tiers).await, Err(AgentDown));
    assert_eq!(client.undo(Uuid::nil(), true).await, Err(AgentDown));
    assert_eq!(AgentDown.to_string(), "Plutos's assistant isn't running.");
}

#[tokio::test]
async fn agentd_dying_mid_ask_is_agent_down() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        c.read().await.unwrap();
        c.send(&Response::Working {
            place: Some(Where::Cloud),
        })
        .await;
        // agentd exits 75 for an update: the connection just ends.
    });
    let client = AgentClient::new(&path);
    let mut seen = Vec::new();
    assert_eq!(client.ask("hi", |w| seen.push(w)).await, Err(AgentDown));
    assert_eq!(seen, vec![Some(Where::Cloud)]);
    fake.await.unwrap();
}

#[tokio::test]
async fn an_unknown_reply_is_an_error_not_a_hang() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        c.read().await.unwrap();
        c.send_raw(r#"{"type":"something_new","data":{}}"#).await;
        // agentd keeps the connection open for the next request.
        let _ = c.read().await;
    });
    let client = AgentClient::new(&path);
    let reply = timeout(Duration::from_secs(5), client.ask("hi", |_| {}))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(reply, Response::Error { .. }), "{reply:?}");
    fake.await.unwrap();
}

#[tokio::test]
async fn ask_runs_to_completion_even_if_the_caller_goes_away() {
    let path = sock_path();
    let l = bind(&path);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        c.read().await.unwrap();
        rx.await.unwrap(); // the caller has dropped its future
        assert!(
            !c.hung_up_within(Duration::from_millis(300)).await,
            "the ask was cut off"
        );
        c.send(&done("ok")).await;
        assert!(
            c.hung_up_within(Duration::from_secs(5)).await,
            "closed after the reply"
        );
    });
    let client = AgentClient::new(&path);
    let _ = timeout(Duration::from_millis(200), client.ask("hi", |_| {})).await;
    tx.send(()).unwrap();
    fake.await.unwrap();
}

// ------------------------------------------------------------- calls

#[tokio::test]
async fn call_sends_one_request_and_reads_one_reply() {
    let path = sock_path();
    let l = bind(&path);
    let tiers = Response::Tiers(vec![TierItem {
        action: "audio.volume".into(),
        tier: pikko_ipc::Tier::JustDoesIt,
    }]);
    let sent = tiers.clone();
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        assert_eq!(c.read().await, Some(json!({"type": "tiers"})));
        c.send(&sent).await;
        assert!(c.hung_up_within(Duration::from_secs(5)).await);
    });
    let client = AgentClient::new(&path);
    assert_eq!(client.call(Request::Tiers).await, Ok(tiers));
    fake.await.unwrap();
}

#[tokio::test]
async fn call_never_streams_an_ask() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        assert_eq!(c.read().await, Some(json!({"type": "ask", "text": "hi"})));
        c.send(&done("ok")).await;
    });
    let client = AgentClient::new(&path);
    let reply = client
        .call(Request::Ask {
            text: "hi\0".into(),
            stream: true,
            accept: vec![],
        })
        .await;
    assert_eq!(reply, Ok(done("ok")));
    fake.await.unwrap();
}

// ------------------------------------------------------------- undo (P4)

#[tokio::test]
async fn undo_names_the_change_on_a_current_agentd() {
    let path = sock_path();
    let l = bind(&path);
    let id = Uuid::new_v4();
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        assert_eq!(
            c.read().await,
            Some(json!({"type": "undo", "change_id": id}))
        );
        c.send(&done("Put back: text size.")).await;
    });
    let client = AgentClient::new(&path);
    // Whether it is the latest doesn't matter when agentd can undo by id.
    assert_eq!(
        client.undo(id, false).await,
        Ok(done("Put back: text size."))
    );
    fake.await.unwrap();
}

#[tokio::test]
async fn undo_on_an_old_agentd_undoes_the_latest_only_when_that_is_the_card() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status_old().await;
        assert_eq!(c.read().await, Some(json!({"type": "undo"})));
        c.send_raw(r#"{"type":"done","data":{"message":"Put back."}}"#)
            .await;

        // Not the latest change: nothing but the probe is sent.
        let mut c = Conn::accept(&l).await;
        c.answer_status_old().await;
        assert!(
            c.hung_up_within(Duration::from_secs(5)).await,
            "no undo was sent"
        );
    });
    let client = AgentClient::new(&path);
    let id = Uuid::new_v4();
    assert_eq!(
        client.undo(id, true).await,
        Ok(Response::Done {
            message: "Put back.".into(),
            place: None,
            change_id: None,
            result: None
        })
    );
    assert_eq!(
        client.undo(id, false).await,
        Ok(Response::Refused {
            message: "Update Plutos's assistant to undo this.".into(),
            place: None
        })
    );
    fake.await.unwrap();
}

#[tokio::test]
async fn a_raw_undo_by_id_never_reaches_an_old_agentd() {
    // 0.3.0 ignores change_id and would undo the latest change instead.
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status_old().await;
        assert!(
            c.hung_up_within(Duration::from_secs(5)).await,
            "no undo was sent"
        );
    });
    let client = AgentClient::new(&path);
    let reply = client
        .call(Request::Undo {
            change_id: Some(Uuid::new_v4()),
        })
        .await;
    assert_eq!(
        reply,
        Ok(Response::Refused {
            message: "Update Plutos's assistant to undo this.".into(),
            place: None
        })
    );
    fake.await.unwrap();
}

#[tokio::test]
async fn undo_is_never_cancelled_mid_flight() {
    let path = sock_path();
    let l = bind(&path);
    let id = Uuid::new_v4();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        assert_eq!(
            c.read().await,
            Some(json!({"type": "undo", "change_id": id}))
        );
        rx.await.unwrap(); // the card went away while the restore runs
        assert!(
            !c.hung_up_within(Duration::from_millis(300)).await,
            "the undo was cut off"
        );
        c.send(&done("Put back.")).await;
        assert!(
            c.hung_up_within(Duration::from_secs(5)).await,
            "closed after the reply"
        );
    });
    let client = AgentClient::new(&path);
    let _ = timeout(Duration::from_millis(200), client.undo(id, true)).await;
    tx.send(()).unwrap();
    fake.await.unwrap();
}

// ------------------------------------------------------------- events

#[tokio::test]
async fn old_agentd_is_reported_too_old() {
    let path = sock_path();
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        assert_eq!(c.read().await, Some(json!({"type": "subscribe"})));
        c.send_raw(r#"{"type":"error","data":{"message":"I didn't understand that request."}}"#)
            .await;
    });
    let client = AgentClient::new(&path);
    let mut s = signals(&client);
    assert_eq!(
        next_signal(&mut s, Duration::from_secs(5)).await,
        AgentSignal::TooOld
    );
    let mut m = IndicatorModel::new();
    m.on_signal(&AgentSignal::TooOld, Instant::now());
    assert_eq!(m.state(Instant::now()), IndicatorKind::Off);
    fake.await.unwrap();
}

#[tokio::test]
async fn nothing_listening_is_down_once() {
    let path = sock_path();
    let client = AgentClient::new(&path);
    let mut s = signals(&client);
    assert_eq!(
        next_signal(&mut s, Duration::from_secs(1)).await,
        AgentSignal::Down
    );
    // Retries go on quietly: no second Down while it stays down.
    assert!(
        timeout(Duration::from_millis(1800), s.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn event_stream_reconnects_and_indicator_recovers() {
    let path = sock_path();
    let l = bind(&path);
    let (atx, mut activity) = mpsc::unbounded_channel();
    let client = AgentClient::new(&path).with_activity(atx);
    let mut model = IndicatorModel::new();
    let mut s = signals(&client);

    // Subscribed; a cloud request is out; our own ask is in flight.
    let mut sub = Conn::accept(&l).await;
    assert_eq!(sub.read().await, Some(json!({"type": "subscribe"})));
    sub.send(&Response::Status(status(2, false))).await;
    let sig = next_signal(&mut s, Duration::from_secs(5)).await;
    assert!(matches!(sig, AgentSignal::Up(_)), "{sig:?}");
    model.on_signal(&sig, Instant::now());
    sub.send(&Response::CloudUse { active: true }).await;
    let sig = next_signal(&mut s, Duration::from_secs(5)).await;
    assert_eq!(sig, AgentSignal::Event(Response::CloudUse { active: true }));
    model.on_signal(&sig, Instant::now());

    let asker = client.clone();
    let ask = tokio::spawn(async move { asker.ask("summarise this", |_| {}).await });
    let mut ask_conn = Conn::accept(&l).await;
    ask_conn.answer_status(2).await;
    ask_conn.read().await.unwrap();
    ask_conn
        .send(&Response::Working {
            place: Some(Where::Cloud),
        })
        .await;
    let a = next_activity(&mut activity).await;
    assert_eq!(a.event, AskEvent::Working(Some(Where::Cloud)));
    model.on_ask(&a, Instant::now());
    assert_eq!(model.state(Instant::now()), IndicatorKind::UsingCloud);

    // agentd exits 75 (an update) with everything open.
    drop(l);
    drop(sub);
    drop(ask_conn);
    std::fs::remove_file(&path).unwrap();

    assert_eq!(
        ask.await.unwrap(),
        Err(AgentDown),
        "the card says the assistant isn't running"
    );
    let end = next_activity(&mut activity).await;
    assert_eq!((end.ask, end.event), (a.ask, AskEvent::Ended));
    model.on_ask(&end, Instant::now());
    let sig = next_signal(&mut s, Duration::from_secs(5)).await;
    assert_eq!(sig, AgentSignal::Down);
    model.on_signal(&sig, Instant::now());
    assert_eq!(
        model.state(Instant::now()),
        IndicatorKind::Off,
        "hollow, never stuck on coral"
    );
    assert_eq!(model.next_change(Instant::now()), None);

    // systemd starts the new agentd a moment later; nothing is clicked.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let reopened = Instant::now();
    let l = bind(&path);
    let mut sub = Conn::accept(&l).await;
    assert_eq!(sub.read().await, Some(json!({"type": "subscribe"})));
    sub.send(&Response::Status(status(2, false))).await;
    let sig = next_signal(&mut s, Duration::from_secs(6)).await;
    assert!(matches!(sig, AgentSignal::Up(_)), "{sig:?}");
    assert!(reopened.elapsed() < Duration::from_secs(6));
    model.on_signal(&sig, Instant::now());
    assert_eq!(model.state(Instant::now()), IndicatorKind::DeviceAndCloud);
    let later = Instant::now() + Duration::from_secs(4);
    assert_eq!(model.state(later), IndicatorKind::DeviceAndCloud);
}

#[tokio::test]
async fn reconnect_status_with_cloud_in_use_reports_it() {
    let path = sock_path();
    let l = bind(&path);
    let client = AgentClient::new(&path);
    let mut s = signals(&client);
    let mut sub = Conn::accept(&l).await;
    sub.read().await.unwrap();
    sub.send(&Response::Status(status(2, true))).await;
    let sig = next_signal(&mut s, Duration::from_secs(5)).await;
    let mut m = IndicatorModel::new();
    m.on_signal(&sig, Instant::now());
    assert_eq!(m.state(Instant::now()), IndicatorKind::UsingCloud);
}

#[tokio::test]
async fn after_a_lag_old_events_are_not_replayed() {
    // agentd answers a lag with a fresh Status, then replays what is still
    // in its buffer — older than that Status. The client resubscribes
    // instead, so a finished cloud request never turns the indicator coral.
    let path = sock_path();
    let l = bind(&path);
    let client = AgentClient::new(&path);
    let mut s = signals(&client);

    let mut sub = Conn::accept(&l).await;
    assert_eq!(sub.read().await, Some(json!({"type": "subscribe"})));
    sub.send(&Response::Status(status(2, false))).await;
    assert!(matches!(
        next_signal(&mut s, Duration::from_secs(5)).await,
        AgentSignal::Up(_)
    ));
    // The lag, then a replayed, stale cloud request. The client may hang up
    // part way through, so these writes may fail.
    sub.send_lossy(&[
        Response::Status(status(2, false)),
        Response::CloudUse { active: true },
        Response::CloudUse { active: false },
    ])
    .await;

    let mut again = Conn::accept(&l).await;
    assert_eq!(again.read().await, Some(json!({"type": "subscribe"})));
    assert!(
        sub.hung_up_within(Duration::from_secs(5)).await,
        "the lagged connection is dropped"
    );
    again.send(&Response::Status(status(2, false))).await;
    again.send(&Response::DeviceOnly { on: true }).await;

    let mut model = IndicatorModel::new();
    model.on_signal(&AgentSignal::Up(status(2, false)), Instant::now());
    let a = next_signal(&mut s, Duration::from_secs(5)).await;
    assert!(matches!(a, AgentSignal::Up(_)), "{a:?}");
    model.on_signal(&a, Instant::now());
    let b = next_signal(&mut s, Duration::from_secs(5)).await;
    assert_eq!(b, AgentSignal::Event(Response::DeviceOnly { on: true }));
    model.on_signal(&b, Instant::now());
    assert_eq!(model.state(Instant::now()), IndicatorKind::Device);
}

#[tokio::test]
async fn unknown_event_types_are_skipped() {
    let path = sock_path();
    let l = bind(&path);
    let client = AgentClient::new(&path);
    let mut s = signals(&client);
    let mut sub = Conn::accept(&l).await;
    sub.read().await.unwrap();
    sub.send(&Response::Status(status(2, false))).await;
    assert!(matches!(
        next_signal(&mut s, Duration::from_secs(5)).await,
        AgentSignal::Up(_)
    ));
    sub.send_raw(r#"{"type":"session","data":{"phase":"running"}}"#)
        .await;
    sub.send(&Response::DeviceOnly { on: true }).await;
    assert_eq!(
        next_signal(&mut s, Duration::from_secs(5)).await,
        AgentSignal::Event(Response::DeviceOnly { on: true })
    );
}

#[tokio::test]
async fn pushed_needs_approval_is_an_approval_signal() {
    // Computer-control sessions push their questions on the event stream.
    let path = sock_path();
    let l = bind(&path);
    let client = AgentClient::new(&path);
    let mut s = signals(&client);
    let mut sub = Conn::accept(&l).await;
    sub.read().await.unwrap();
    sub.send(&Response::Status(status(2, false))).await;
    let up = next_signal(&mut s, Duration::from_secs(5)).await;
    assert_eq!(up.approval_card(), None);

    let id = Uuid::new_v4();
    let pushed = Response::NeedsApproval {
        id,
        summary: "Click \"Send\"".into(),
        details: vec!["In Firefox".into()],
        not_run: vec![],
        approve_label: None,
        place: Some(Where::Cloud),
    };
    sub.send(&pushed).await;
    let sig = next_signal(&mut s, Duration::from_secs(5)).await;
    assert_eq!(sig, AgentSignal::Event(pushed));
    assert_eq!(
        sig.approval_card(),
        Some(AgentCard::NeedsApproval {
            id,
            summary: "Click \"Send\"".into(),
            details: vec!["In Firefox".into()],
            not_run: vec![],
            approve_label: "Go ahead".into(),
            place: Some(Where::Cloud),
            always_label: None,
            decline_label: None,
            picture: None,
        })
    );
    let other = AgentSignal::Event(Response::CloudUse { active: true });
    assert_eq!(other.approval_card(), None);
}

#[test]
fn backoff_is_half_a_second_doubling_to_five() {
    let mut b = Backoff::new();
    let got: Vec<u64> = (0..7).map(|_| b.next_delay().as_millis() as u64).collect();
    assert_eq!(got, vec![500, 1000, 2000, 4000, 5000, 5000, 5000]);
    b.reset();
    assert_eq!(b.next_delay(), Duration::from_millis(500));
}

#[test]
fn the_session_socket_is_under_the_runtime_dir() {
    assert_eq!(
        AgentClient::in_runtime_dir(Path::new("/run/user/1000")).socket(),
        Path::new("/run/user/1000/pikko/agentd.sock")
    );
}

#[tokio::test]
async fn closing_the_card_mid_ask_never_leaves_the_indicator_working() {
    // The caller's future is dropped mid-ask (the card closed); the exchange
    // runs on, and its end still reaches the indicator.
    let path = sock_path();
    let l = bind(&path);
    let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        c.read().await.unwrap();
        c.send(&Response::Working { place: None }).await;
        c.send(&Response::Working {
            place: Some(Where::Device),
        })
        .await;
        go_rx.await.unwrap();
        c.send(&done("ok")).await;
        // A second ask whose agentd dies part way.
        let mut c = Conn::accept(&l).await;
        c.answer_status(2).await;
        c.read().await.unwrap();
        c.send(&Response::Working { place: None }).await;
    });
    let (atx, mut activity) = mpsc::unbounded_channel();
    let client = AgentClient::new(&path).with_activity(atx);
    let t0 = Instant::now();
    let mut model = IndicatorModel::new();
    model.on_signal(&AgentSignal::Up(status(2, false)), t0);

    let _ = timeout(
        Duration::from_millis(300),
        client.ask("tidy my desktop", |_| {}),
    )
    .await;
    for _ in 0..2 {
        let a = next_activity(&mut activity).await;
        model.on_ask(&a, Instant::now());
    }
    assert_eq!(model.state(Instant::now()), IndicatorKind::WorkingDevice);
    go_tx.send(()).unwrap();
    let end = next_activity(&mut activity).await;
    assert_eq!(end.event, AskEvent::Ended);
    model.on_ask(&end, Instant::now());
    assert_eq!(model.state(Instant::now()), IndicatorKind::DeviceAndCloud);

    // agentd going away mid-ask ends it too, though nobody awaits it.
    let task = {
        let client = client.clone();
        tokio::spawn(async move { client.ask("again", |_| {}).await })
    };
    let a = next_activity(&mut activity).await;
    assert_eq!(a.event, AskEvent::Working(None));
    model.on_ask(&a, Instant::now());
    task.abort();
    fake.await.unwrap();
    let end = next_activity(&mut activity).await;
    assert_eq!((end.ask, end.event), (a.ask, AskEvent::Ended));
    model.on_ask(&end, Instant::now());
    assert_eq!(model.state(Instant::now()), IndicatorKind::DeviceAndCloud);
}

#[tokio::test]
async fn an_answered_request_wakes_the_event_connection() {
    // After a Down the retries back off to 5 s; when any request gets an
    // answer, agentd is clearly back: resubscribe now.
    let path = sock_path();
    let client = AgentClient::new(&path);
    let mut s = signals(&client);
    assert_eq!(
        next_signal(&mut s, Duration::from_secs(1)).await,
        AgentSignal::Down
    );
    // Retries at 0.5 s and 1.5 s fail; the next would be at 3.5 s.
    tokio::time::sleep(Duration::from_millis(1700)).await;
    let l = bind(&path);
    let fake = tokio::spawn(async move {
        let mut c = Conn::accept(&l).await;
        assert_eq!(c.read().await, Some(json!({"type": "tiers"})));
        c.send(&Response::Tiers(vec![])).await;
        let mut sub = Conn::accept(&l).await;
        assert_eq!(sub.read().await, Some(json!({"type": "subscribe"})));
        sub.send(&Response::Status(status(2, false))).await;
        sub
    });
    let asked = Instant::now();
    assert_eq!(
        client.call(Request::Tiers).await,
        Ok(Response::Tiers(vec![]))
    );
    let up = next_signal(&mut s, Duration::from_secs(5)).await;
    assert!(matches!(up, AgentSignal::Up(_)), "{up:?}");
    assert!(
        asked.elapsed() < Duration::from_millis(1000),
        "Up came {:?} after the answer",
        asked.elapsed()
    );
    drop(fake.await.unwrap());
}
