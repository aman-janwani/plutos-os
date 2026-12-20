//! A pretend agentd (a Unix socket that answers a few requests and records
//! every one), an in-process relay, and a started link.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pikko_agent::ipc::{
    CHECK_ON_COMPUTER, PendingQuestion, Request, Response, Settled, StatusInfo, Where,
};
use pikko_agent::secrets::MemoryStore;
use pikko_link::link::{Config, Link};
use pikko_link::store::Store;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::broadcast;
use uuid::Uuid;

pub struct FakeAgentd {
    pub dir: tempfile::TempDir,
    pub seen: Arc<Mutex<Vec<Request>>>,
    pub events: broadcast::Sender<Response>,
    pub questions: Arc<Mutex<Vec<PendingQuestion>>>,
    /// A picture of this many base64 bytes answers `snapshot`.
    pub snapshot_len: Arc<Mutex<usize>>,
}

impl FakeAgentd {
    pub fn socket(&self) -> std::path::PathBuf {
        self.dir.path().join("agentd.sock")
    }

    /// What the phone's requests were, with the wrapper taken off, leaving out
    /// the link's own housekeeping (status polls, question lookups, the subscription).
    pub fn inner_seen(&self) -> Vec<Request> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|r| match r {
                Request::OnBehalf { request, .. } => Some((**request).clone()),
                _ => None,
            })
            .collect()
    }

    /// Raises a question the way agentd does: a `Question` event.
    pub fn raise(&self, summary: &str, details: &[&str]) -> Uuid {
        let q = PendingQuestion {
            id: Uuid::new_v4(),
            summary: summary.into(),
            details: details.iter().map(|s| s.to_string()).collect(),
            approve_label: Some("Do it".into()),
            place: Some(Where::Device),
        };
        self.questions.lock().unwrap().push(q.clone());
        let _ = self.events.send(Response::Question {
            id: q.id,
            summary: q.summary,
            approve_label: q.approve_label,
            place: q.place,
            expires_in_secs: 600,
        });
        q.id
    }
}

impl FakeAgentd {
    /// Raises a risky screen step's question the way agentd does: the
    /// picture for the computer's own card (`QuestionPicture`), then the
    /// `Question` event. The question's own details carry the line to check
    /// the screen. Returns its id and the picture's base64 text.
    pub fn raise_with_picture(&self, summary: &str) -> (Uuid, String) {
        let q = PendingQuestion {
            id: Uuid::new_v4(),
            summary: summary.into(),
            details: vec![CHECK_ON_COMPUTER.into()],
            approve_label: Some("Click".into()),
            place: Some(Where::Cloud),
        };
        self.questions.lock().unwrap().push(q.clone());
        let png = "iVBORw0KGgoAAAANSUhEUgTHEBUTTONITSELF".to_string();
        let _ = self.events.send(Response::QuestionPicture {
            id: q.id,
            png_base64: png.clone(),
        });
        let _ = self.events.send(Response::Question {
            id: q.id,
            summary: q.summary,
            approve_label: q.approve_label,
            place: q.place,
            expires_in_secs: 600,
        });
        (q.id, png)
    }
}

fn status() -> Response {
    Response::Status(StatusInfo {
        protocol: 4,
        version: "test".into(),
        device_only: true,
        cloud_configured: false,
        safe_mode: None,
        locked: false,
        cloud_in_use: false,
        features: vec![],
        cap_usd_per_month: None,
        screen_session: false,
    })
}

fn done(m: &str) -> Response {
    Response::Done {
        message: m.into(),
        place: None,
        change_id: None,
        result: None,
    }
}

pub fn spawn_agentd() -> FakeAgentd {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentd.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (events, _) = broadcast::channel(64);
    let fake = FakeAgentd {
        dir,
        seen: Arc::new(Mutex::new(Vec::new())),
        events: events.clone(),
        questions: Arc::new(Mutex::new(Vec::new())),
        snapshot_len: Arc::new(Mutex::new(1000)),
    };
    let (seen, questions, snap) = (
        fake.seen.clone(),
        fake.questions.clone(),
        fake.snapshot_len.clone(),
    );
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (seen, questions, snap, events) = (
                seen.clone(),
                questions.clone(),
                snap.clone(),
                events.clone(),
            );
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut lines = BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(req) = serde_json::from_str::<Request>(&line) else {
                        let _ = w
                            .write_all(b"{\"type\":\"error\",\"data\":{\"message\":\"?\"}}\n")
                            .await;
                        continue;
                    };
                    seen.lock().unwrap().push(req.clone());
                    if req == Request::Subscribe {
                        let mut rx = events.subscribe();
                        let mut first = serde_json::to_string(&status()).unwrap();
                        first.push('\n');
                        let _ = w.write_all(first.as_bytes()).await;
                        while let Ok(ev) = rx.recv().await {
                            let mut l = serde_json::to_string(&ev).unwrap();
                            l.push('\n');
                            if w.write_all(l.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                        return;
                    }
                    let inner = match &req {
                        Request::OnBehalf { request, .. } => (**request).clone(),
                        other => other.clone(),
                    };
                    let reply = match inner {
                        Request::Status => status(),
                        Request::Pending => Response::Pending(questions.lock().unwrap().clone()),
                        Request::QuestionDetails { id } => Response::Pending(
                            questions
                                .lock()
                                .unwrap()
                                .iter()
                                .filter(|q| q.id == id)
                                .cloned()
                                .collect(),
                        ),
                        Request::History => Response::History(vec![]),
                        Request::Ask { .. } => {
                            let id = Uuid::new_v4();
                            let q = PendingQuestion {
                                id,
                                summary: "Delete 5 files?".into(),
                                details: vec!["old.iso".into()],
                                approve_label: Some("Delete".into()),
                                place: Some(Where::Device),
                            };
                            questions.lock().unwrap().push(q.clone());
                            let _ = events.send(Response::Question {
                                id,
                                summary: q.summary.clone(),
                                approve_label: q.approve_label.clone(),
                                place: q.place,
                                expires_in_secs: 600,
                            });
                            Response::NeedsApproval {
                                id,
                                summary: q.summary,
                                details: q.details,
                                not_run: vec![],
                                approve_label: q.approve_label,
                                place: q.place,
                            }
                        }
                        Request::Approve { id } | Request::Decline { id } => {
                            questions.lock().unwrap().retain(|q| q.id != id);
                            let _ = events.send(Response::QuestionClosed {
                                id,
                                how: Settled::Approved,
                            });
                            done("Done.")
                        }
                        Request::Snapshot => Response::Snapshot {
                            width: 720,
                            height: 405,
                            jpeg_base64: "A".repeat(*snap.lock().unwrap()),
                        },
                        Request::Stop => done("Stopped."),
                        Request::Do { .. } => done("Started."),
                        _ => Response::Error {
                            message: "unexpected".into(),
                        },
                    };
                    let mut l = serde_json::to_string(&reply).unwrap();
                    l.push('\n');
                    if w.write_all(l.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    fake
}

/// A relay on a free port; returns its `ws://` address.
pub async fn spawn_relay() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = plutos_relay::serve(
            listener,
            plutos_relay::Config::default(),
            std::future::pending(),
        )
        .await;
    });
    format!("ws://{addr}")
}

pub struct Rig {
    pub agentd: FakeAgentd,
    pub relay: String,
    pub link: Link,
    /// The secret store the link keeps its state in (to look at it as a
    /// restarted link would).
    pub secrets: Arc<MemoryStore>,
}

pub async fn rig_with(tweak: impl FnOnce(&mut Config)) -> Rig {
    let agentd = spawn_agentd();
    let relay = spawn_relay().await;
    let mut cfg = Config::new(relay.clone(), agentd.socket());
    cfg.computer_name = "Test PC".into();
    tweak(&mut cfg);
    let secrets = Arc::new(MemoryStore::default());
    let store = Store::open(secrets.clone()).unwrap();
    let link = Link::start(cfg, store);
    // Let the agentd watcher subscribe.
    tokio::time::sleep(Duration::from_millis(150)).await;
    Rig {
        agentd,
        relay,
        link,
        secrets,
    }
}

pub async fn rig() -> Rig {
    rig_with(|_| {}).await
}

pub async fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

pub fn j(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}
