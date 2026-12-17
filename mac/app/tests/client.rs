//! The app's side of the socket, against a pretend agentd in this test.

use std::path::Path;
use std::time::Duration;

use pikko_ipc::{AppReply, AppRequest, Request, Response, Where};
use plutos_mac::client::{AgentClient, ClientError};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::oneshot;
use uuid::Uuid;

/// Answers the first connection's first line with `lines`, then keeps the
/// connection open, as a slow agentd would. The line it got comes back
/// through the receiver.
fn pretend_agentd(socket: &Path, lines: Vec<String>) -> oneshot::Receiver<String> {
    let listener = UnixListener::bind(socket).unwrap();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut got = String::new();
        BufReader::new(read).read_line(&mut got).await.unwrap();
        let _ = tx.send(got);
        for line in lines {
            write.write_all(line.as_bytes()).await.unwrap();
            write.write_all(b"\n").await.unwrap();
        }
        // Never closes on its own: the client has to know when it is done.
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(write);
    });
    rx
}

fn line(reply: AppReply) -> String {
    serde_json::to_string(&Response::App(reply)).unwrap()
}

#[tokio::test]
async fn run_delivers_replies_in_order_and_ends_on_the_last() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let id = Uuid::new_v4();
    let step = |now| AppReply::Step {
        id,
        steps: vec!["Looking".into(), "Sorting".into()],
        now,
        place: Where::Device,
    };
    let done = AppReply::Done {
        id,
        message: "Done".into(),
        detail: String::new(),
        change_id: None,
        files: vec![],
        place: Where::Device,
    };
    let _got = pretend_agentd(
        &socket,
        vec![
            line(step(0)),
            line(step(1)),
            line(done.clone()),
            // After the last reply: never delivered.
            line(step(2)),
        ],
    );

    let client = AgentClient::new(&socket);
    let mut seen = Vec::new();
    let ask = AppRequest::Ask {
        id,
        job: pikko_ipc::AppJob::Tidy {
            folder: pikko_ipc::Folder::Downloads,
        },
    };
    tokio::time::timeout(
        Duration::from_secs(5),
        client.run(ask.clone(), |r| seen.push(r)),
    )
    .await
    .expect("run ends on the last reply, without waiting for the connection to close")
    .unwrap();
    assert_eq!(seen, vec![step(0), step(1), done]);
}

#[tokio::test]
async fn run_sends_one_app_line() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let got = pretend_agentd(&socket, vec![line(AppReply::Ok)]);
    let mut seen = Vec::new();
    AgentClient::new(&socket)
        .run(AppRequest::State, |r| seen.push(r))
        .await
        .unwrap();
    assert_eq!(seen, vec![AppReply::Ok]);
    assert_eq!(got.await.unwrap(), "{\"type\":\"app\",\"op\":\"state\"}\n");
}

#[tokio::test]
async fn an_older_agentd_is_reported_not_a_hang() {
    let old = r#"{"type":"error","data":{"message":"I didn't understand that request."}}"#;
    let dir = tempfile::tempdir().unwrap();

    let socket = dir.path().join("a.sock");
    let _got = pretend_agentd(&socket, vec![old.to_string()]);
    let got = tokio::time::timeout(
        Duration::from_secs(5),
        AgentClient::new(&socket).run(AppRequest::State, |_| {}),
    )
    .await
    .expect("not a hang");
    assert!(matches!(got, Err(ClientError::TooOld)), "{got:?}");

    // The same through `request`, for an App request.
    let socket = dir.path().join("b.sock");
    let _got = pretend_agentd(&socket, vec![old.to_string()]);
    let got = tokio::time::timeout(
        Duration::from_secs(5),
        AgentClient::new(&socket).request(Request::App(AppRequest::State)),
    )
    .await
    .expect("not a hang");
    assert!(matches!(got, Err(ClientError::TooOld)), "{got:?}");
}

#[tokio::test]
async fn a_closed_connection_before_the_last_reply_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let id = Uuid::new_v4();
    let step = AppReply::Step {
        id,
        steps: vec!["Looking".into()],
        now: 0,
        place: Where::Device,
    };
    let first = line(step.clone());
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut got = String::new();
        BufReader::new(read).read_line(&mut got).await.unwrap();
        write
            .write_all(format!("{first}\n").as_bytes())
            .await
            .unwrap();
        // agentd went away mid-run.
    });
    let mut seen = Vec::new();
    let got = AgentClient::new(&socket)
        .run(AppRequest::State, |r| seen.push(r))
        .await;
    assert!(matches!(got, Err(ClientError::Closed)), "{got:?}");
    assert_eq!(seen, vec![step]);
}

#[tokio::test]
async fn nobody_listening_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let got = AgentClient::new(dir.path().join("none.sock"))
        .request(Request::Status)
        .await;
    assert!(matches!(got, Err(ClientError::NotRunning(_))), "{got:?}");
}

#[test]
fn what_people_may_read_is_plain_words() {
    let errors = [
        ClientError::NotRunning(std::io::Error::other("os error 2")),
        ClientError::Io(std::io::Error::other("os error 32")),
        ClientError::Closed,
        ClientError::TooOld,
        ClientError::Agent("I can't do that on this computer.".into()),
        ClientError::Unexpected(Box::new(Response::Tiers(vec![]))),
        ClientError::BadLine("expected value at line 1 column 1".into()),
    ];
    for e in errors {
        let text = e.to_string();
        let first = text.chars().next().unwrap();
        assert!(first.is_uppercase(), "{text:?}");
        assert!(text.ends_with('.'), "{text:?}");
        for inside in ["{", "(", "os error", "Tiers", "column", "Response"] {
            assert!(!text.contains(inside), "{text:?}");
        }
    }
}
