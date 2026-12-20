//! The shell's client for agentd, Pikko's assistant: one JSON object per line
//! on `$XDG_RUNTIME_DIR/pikko/agentd.sock`.
//!
//! - [`AgentClient::ask`] and [`AgentClient::call`] use one short-lived
//!   connection each. The exchange runs in its own task: once a request is
//!   sent it is read to the end even if the caller's future is dropped (a
//!   card closed, a surface gone), so agentd never sees a hang-up half way
//!   through an ask, an approve or an undo. Nothing here times them out.
//! - [`AgentClient::signals`] keeps one `Subscribe` connection open and
//!   reconnects by itself, so the indicator recovers when agentd comes back.
//! - Compatibility (P4): `Ask { stream: true }` and `Undo { change_id }` are
//!   sent only to an agentd whose `Status.protocol >= 2`. Pikko 0.3.x has no
//!   `Status` (it answers `Error`), ignores `stream`, and would ignore
//!   `change_id` and undo the latest change instead.
//!
//! Everything needs a Tokio runtime (net, io-util, time, rt).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::Stream;
use pikko_bridge::{AgentCard, DEFAULT_APPROVE_LABEL};
use pikko_ipc::{Request, Response, StatusInfo, Where};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Take};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Notify, mpsc};
use uuid::Uuid;

/// What an undo by id says when agentd is too old to undo that change.
pub const UPDATE_TO_UNDO: &str = "Update Plutos's assistant to undo this.";

/// The reply when agentd answered something this shell can't read.
pub const UNREADABLE_REPLY: &str = "I couldn't understand Plutos's assistant's answer.";

/// The longest line read from agentd. A longer one ends the connection.
const MAX_LINE: u64 = 1024 * 1024;

/// How long a new event connection waits for agentd's first `Status`.
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(10);

/// agentd isn't running (no socket, connection refused, or it went away
/// before it answered).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentDown;

impl std::fmt::Display for AgentDown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Plutos's assistant isn't running.")
    }
}

impl std::error::Error for AgentDown {}

/// What the event connection reports.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentSignal {
    /// Connected (or reconnected), with agentd's current state.
    Up(StatusInfo),
    /// agentd isn't running. Sent once when it goes; retries are quiet.
    Down,
    /// agentd answers `Error` to `Subscribe` (protocol 1, pikko 0.3.x). The
    /// indicator treats it like `Down`; the dock shows
    /// `AgentCard::AssistantTooOld`.
    TooOld,
    /// An event: `CloudUse`, `DeviceOnly`, `Changed`, or a pushed
    /// `NeedsApproval` (see [`approval_card`](AgentSignal::approval_card)).
    Event(Response),
}

impl AgentSignal {
    /// The approval card for a `NeedsApproval` pushed on the event stream
    /// (questions from computer-control sessions, which outlive the request
    /// that started them). The card shows agentd's exact lists and answers
    /// with one `Approve`/`Decline` for this id.
    pub fn approval_card(&self) -> Option<AgentCard> {
        let AgentSignal::Event(Response::NeedsApproval {
            id,
            summary,
            details,
            not_run,
            approve_label,
            place,
        }) = self
        else {
            return None;
        };
        Some(AgentCard::NeedsApproval {
            id: *id,
            summary: summary.clone(),
            details: details.clone(),
            not_run: not_run.clone(),
            approve_label: approve_label
                .clone()
                .unwrap_or_else(|| DEFAULT_APPROVE_LABEL.to_owned()),
            place: *place,
            always_label: None,
            decline_label: None,
            picture: None,
        })
    }
}

/// The text of an ask as agentd may see it: NUL and every other control
/// character removed, except newline and tab.
pub fn clean_ask_text(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

/// Reconnect delays: 0.5 s, doubling, at most 5 s.
#[derive(Debug, Clone)]
pub struct Backoff {
    next: Duration,
}

impl Backoff {
    const FIRST: Duration = Duration::from_millis(500);
    const MAX: Duration = Duration::from_secs(5);

    pub fn new() -> Self {
        Backoff { next: Self::FIRST }
    }

    pub fn next_delay(&mut self) -> Duration {
        let d = self.next;
        self.next = (self.next * 2).min(Self::MAX);
        d
    }

    pub fn reset(&mut self) {
        self.next = Self::FIRST;
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Backoff::new()
    }
}

/// One ask, for the indicator: each of the shell's asks gets its own id,
/// so one ending never clears another's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AskId(u64);

impl AskId {
    /// A new id, never handed out before in this process.
    pub fn next() -> AskId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        AskId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// What one of the shell's asks is doing, reported by the exchange itself,
/// so the indicator hears about it even when nobody awaits the ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AskActivity {
    pub ask: AskId,
    pub event: AskEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskEvent {
    /// A `Working` line: `None` while agentd decides, then each route.
    Working(Option<Where>),
    /// The ask is over: answered, failed, or agentd went away. Always the
    /// last event for an ask, and always sent.
    Ended,
}

#[derive(Debug, Clone)]
pub struct AgentClient {
    socket: PathBuf,
    /// Every ask's activity, for the indicator (see `with_activity`).
    activity: Option<mpsc::UnboundedSender<AskActivity>>,
    /// Woken when a request gets an answer, so a waiting event connection
    /// retries now rather than at the end of its backoff.
    answered: Arc<Notify>,
}

impl AgentClient {
    pub fn new(socket: impl AsRef<Path>) -> Self {
        AgentClient {
            socket: socket.as_ref().to_path_buf(),
            activity: None,
            answered: Arc::new(Notify::new()),
        }
    }

    /// Reports every [`ask`](AgentClient::ask) made through this client (and
    /// its clones) to `tx`: its `Working` lines, then `Ended`, which is sent
    /// even if the caller dropped the ask. The shell feeds these to
    /// [`IndicatorModel::on_ask`](crate::indicator::IndicatorModel::on_ask).
    pub fn with_activity(mut self, tx: mpsc::UnboundedSender<AskActivity>) -> Self {
        self.activity = Some(tx);
        self
    }

    /// agentd's socket under a runtime directory: `<dir>/pikko/agentd.sock`.
    pub fn in_runtime_dir(dir: &Path) -> Self {
        AgentClient::new(dir.join("pikko").join("agentd.sock"))
    }

    /// The session's agentd, from `$XDG_RUNTIME_DIR`.
    pub fn from_env() -> Option<Self> {
        std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|d| !d.is_empty())
            .map(|d| AgentClient::in_runtime_dir(Path::new(&d)))
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Asks agentd. `on_working` gets each `Working` line before the reply:
    /// `None` as work starts, then the place of each model request. The text
    /// is cleaned first ([`clean_ask_text`]).
    pub async fn ask(
        &self,
        text: &str,
        on_working: impl FnMut(Option<Where>),
    ) -> Result<Response, AgentDown> {
        self.ask_accepting(text, Vec::new(), on_working).await
    }

    /// [`ask`](AgentClient::ask) for a client that can show structured
    /// answers: `accept` names the kinds (`"file_results"`).
    pub async fn ask_accepting(
        &self,
        text: &str,
        accept: Vec<String>,
        on_working: impl FnMut(Option<Where>),
    ) -> Result<Response, AgentDown> {
        let report = self.activity.clone().map(|tx| AskReport {
            ask: AskId::next(),
            tx,
        });
        self.run(
            Job::Ask {
                text: clean_ask_text(text),
                accept,
                report,
            },
            on_working,
        )
        .await
    }

    /// Sends one request and returns its reply. An `Ask` is sent without
    /// streaming (use [`ask`](AgentClient::ask) for that) and an undo by id
    /// is treated as for a change that may not be the latest
    /// ([`undo`](AgentClient::undo)). For events use
    /// [`signals`](AgentClient::signals).
    pub async fn call(&self, req: Request) -> Result<Response, AgentDown> {
        let job = match req {
            Request::Ask { text, .. } => Job::Send(Request::Ask {
                text: clean_ask_text(&text),
                stream: false,
                accept: vec![],
            }),
            Request::Undo {
                change_id: Some(change_id),
            } => Job::Undo {
                change_id,
                card_is_latest: false,
            },
            other => Job::Send(other),
        };
        self.run(job, |_| {}).await
    }

    /// Undoes the change a card shows. agentd with protocol 2 or later
    /// undoes exactly `change_id`. An older one can only undo its latest
    /// change, so it is asked to only when `card_is_latest` (no other change
    /// was reported since the card's); otherwise the reply is
    /// `Refused { UPDATE_TO_UNDO }` and nothing is sent.
    pub async fn undo(&self, change_id: Uuid, card_is_latest: bool) -> Result<Response, AgentDown> {
        self.run(
            Job::Undo {
                change_id,
                card_is_latest,
            },
            |_| {},
        )
        .await
    }

    async fn run(
        &self,
        job: Job,
        mut on_working: impl FnMut(Option<Where>),
    ) -> Result<Response, AgentDown> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        // Detached: dropping this future never cuts the exchange short.
        let socket = self.socket.clone();
        let answered = self.answered.clone();
        tokio::spawn(async move {
            if exchange(socket, job, tx).await.is_ok() {
                // agentd is up: an event connection in backoff retries now.
                answered.notify_waiters();
            }
        });
        while let Some(p) = rx.recv().await {
            match p {
                Progress::Working(w) => on_working(w),
                Progress::Reply(r) => return Ok(r),
            }
        }
        Err(AgentDown)
    }

    /// agentd's events, for as long as the stream is kept: `Up` on every
    /// (re)connect, then events; `Down` (or `TooOld`) once when it goes, then
    /// quiet retries after 0.5 s, doubling to 5 s, until it is back. After a
    /// lag (agentd's fresh `Status` mid-stream, followed by a replay of older
    /// events) it resubscribes at once, so no stale event is passed on.
    pub fn signals(&self) -> impl Stream<Item = AgentSignal> + Send + 'static {
        let sub = Subscription {
            socket: self.socket.clone(),
            conn: None,
            backoff: Backoff::new(),
            wait: false,
            last: None,
            answered: self.answered.clone(),
        };
        futures_util::stream::unfold(sub, |mut sub| async move {
            let s = sub.next().await;
            Some((s, sub))
        })
    }
}

enum Job {
    Ask {
        text: String,
        accept: Vec<String>,
        report: Option<AskReport>,
    },
    Undo {
        change_id: Uuid,
        card_is_latest: bool,
    },
    Send(Request),
}

/// Where an ask reports its activity; sends `Ended` when dropped.
struct AskReport {
    ask: AskId,
    tx: mpsc::UnboundedSender<AskActivity>,
}

impl AskReport {
    fn send(&self, event: AskEvent) {
        let _ = self.tx.send(AskActivity {
            ask: self.ask,
            event,
        });
    }
}

impl Drop for AskReport {
    fn drop(&mut self) {
        self.send(AskEvent::Ended);
    }
}

enum Progress {
    Working(Option<Where>),
    Reply(Response),
}

/// One request on its own connection, run to the end.
async fn exchange(
    socket: PathBuf,
    job: Job,
    tx: mpsc::UnboundedSender<Progress>,
) -> Result<(), AgentDown> {
    // Sends the ask's `Ended` however this returns (or if it is dropped).
    let mut report = None;
    let mut c = Conn::open(&socket).await.map_err(|_| AgentDown)?;
    let req = match job {
        Job::Ask {
            text,
            accept,
            report: r,
        } => {
            report = r;
            let stream = c.protocol().await? >= 2;
            Request::Ask {
                text,
                stream,
                accept,
            }
        }
        Job::Undo {
            change_id,
            card_is_latest,
        } => {
            if c.protocol().await? >= 2 {
                Request::Undo {
                    change_id: Some(change_id),
                }
            } else if card_is_latest {
                Request::Undo { change_id: None }
            } else {
                let _ = tx.send(Progress::Reply(Response::Refused {
                    message: UPDATE_TO_UNDO.into(),
                    place: None,
                }));
                return Ok(());
            }
        }
        Job::Send(req) => req,
    };
    c.send(&req).await.map_err(|_| AgentDown)?;
    loop {
        match c.next().await {
            Ok(Some(Ok(Response::Working { place }))) => {
                if let Some(r) = &report {
                    r.send(AskEvent::Working(place));
                }
                let _ = tx.send(Progress::Working(place));
            }
            Ok(Some(Ok(r))) => {
                let _ = tx.send(Progress::Reply(r));
                return Ok(());
            }
            // A reply this shell doesn't know: say so rather than wait.
            Ok(Some(Err(_))) => {
                let _ = tx.send(Progress::Reply(Response::Error {
                    message: UNREADABLE_REPLY.into(),
                }));
                return Ok(());
            }
            Ok(None) | Err(_) => return Err(AgentDown),
        }
    }
}

/// One connection to agentd, reading whole lines of at most [`MAX_LINE`].
struct Conn {
    r: BufReader<Take<OwnedReadHalf>>,
    w: OwnedWriteHalf,
}

impl Conn {
    async fn open(socket: &Path) -> io::Result<Conn> {
        let (r, w) = UnixStream::connect(socket).await?.into_split();
        Ok(Conn {
            r: BufReader::new(r.take(MAX_LINE)),
            w,
        })
    }

    async fn send(&mut self, req: &Request) -> io::Result<()> {
        let mut line = serde_json::to_string(req).map_err(io::Error::other)?;
        line.push('\n');
        self.w.write_all(line.as_bytes()).await
    }

    /// The next line, parsed. `Ok(None)` when agentd closed the connection;
    /// `Err` for a broken connection or a line over the limit.
    async fn next(&mut self) -> io::Result<Option<Result<Response, serde_json::Error>>> {
        self.r.get_mut().set_limit(MAX_LINE);
        let mut line = String::new();
        if self.r.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        if !line.ends_with('\n') {
            return Err(io::Error::other("line cut short"));
        }
        Ok(Some(serde_json::from_str(line.trim_end())))
    }

    /// agentd's protocol version: from `Status`, or 1 for an agentd that
    /// doesn't know `Status` (0.3.x answers `Error`).
    async fn protocol(&mut self) -> Result<u32, AgentDown> {
        self.send(&Request::Status).await.map_err(|_| AgentDown)?;
        match self.next().await {
            Ok(Some(Ok(Response::Status(info)))) => Ok(info.protocol),
            Ok(Some(_)) => Ok(1),
            Ok(None) | Err(_) => Err(AgentDown),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reported {
    Up,
    Down,
    TooOld,
}

struct Subscription {
    socket: PathBuf,
    conn: Option<Conn>,
    backoff: Backoff,
    /// Wait out the backoff before the next connect.
    wait: bool,
    last: Option<Reported>,
    answered: Arc<Notify>,
}

enum SubscribeFailed {
    Down,
    TooOld,
}

impl Subscription {
    async fn next(&mut self) -> AgentSignal {
        loop {
            if let Some(conn) = self.conn.as_mut() {
                match conn.next().await {
                    // A lag: agentd sends a fresh Status, then replays events
                    // older than it. Resubscribe now instead.
                    Ok(Some(Ok(Response::Status(_)))) => {
                        self.conn = None;
                        self.wait = false;
                    }
                    Ok(Some(Ok(r))) => return AgentSignal::Event(r),
                    // An event type newer than this shell.
                    Ok(Some(Err(_))) => {}
                    Ok(None) | Err(_) => {
                        self.conn = None;
                        self.wait = true;
                        if let Some(s) = self.report(Reported::Down) {
                            return s;
                        }
                    }
                }
                continue;
            }
            if self.wait {
                let delay = self.backoff.next_delay();
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    // Some request just got an answer: agentd is back.
                    _ = self.answered.notified() => self.backoff.reset(),
                }
            }
            self.wait = true;
            match subscribe(&self.socket).await {
                Ok((conn, info)) => {
                    self.conn = Some(conn);
                    self.backoff.reset();
                    self.last = Some(Reported::Up);
                    return AgentSignal::Up(info);
                }
                Err(SubscribeFailed::TooOld) => {
                    if let Some(s) = self.report(Reported::TooOld) {
                        return s;
                    }
                }
                Err(SubscribeFailed::Down) => {
                    if let Some(s) = self.report(Reported::Down) {
                        return s;
                    }
                }
            }
        }
    }

    /// `Down` and `TooOld` are sent once each time they start.
    fn report(&mut self, r: Reported) -> Option<AgentSignal> {
        if self.last == Some(r) {
            return None;
        }
        self.last = Some(r);
        match r {
            Reported::Down => Some(AgentSignal::Down),
            Reported::TooOld => Some(AgentSignal::TooOld),
            Reported::Up => None,
        }
    }
}

async fn subscribe(socket: &Path) -> Result<(Conn, StatusInfo), SubscribeFailed> {
    let mut c = Conn::open(socket)
        .await
        .map_err(|_| SubscribeFailed::Down)?;
    c.send(&Request::Subscribe)
        .await
        .map_err(|_| SubscribeFailed::Down)?;
    match tokio::time::timeout(SUBSCRIBE_TIMEOUT, c.next()).await {
        Ok(Ok(Some(Ok(Response::Status(info))))) => Ok((c, info)),
        Ok(Ok(Some(Ok(Response::Error { .. })))) => Err(SubscribeFailed::TooOld),
        _ => Err(SubscribeFailed::Down),
    }
}
