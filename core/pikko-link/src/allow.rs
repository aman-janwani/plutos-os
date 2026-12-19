//! The allow-list: what a phone may ask agentd for, and nothing else.
//!
//! A phone's message is untrusted JSON. [`vet`] turns it into one fresh
//! agentd request built from the few fields it understands, or into a plain
//! refusal. It never forwards the phone's own JSON, so a field the phone
//! invents (or a request type added to agentd tomorrow) has no way through.

use pikko_agent::ipc::Request;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The request types a phone may use, exactly. (`Ask`, `Do`, `Stop`, `Status`,
/// `Pending`, `Approve`, `Decline`, `History`, `Subscribe`, `Snapshot`.)
pub const ALLOWED: [&str; 10] = [
    "ask",
    "do",
    "stop",
    "status",
    "pending",
    "approve",
    "decline",
    "history",
    "subscribe",
    "snapshot",
];

/// The longest task a phone may send.
pub const MAX_ASK_CHARS: usize = 4000;
/// The longest screen goal a phone may send.
pub const MAX_GOAL_CHARS: usize = 1000;

/// What a paired phone is allowed to do. (Remote hands is a later level.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Look only: status, progress, History, the picture.
    ViewOnly,
    /// And send a task, answer questions, stop a session.
    ViewAndApprove,
}

impl Level {
    /// The request types this level may use.
    pub fn allows(self, kind: &str) -> bool {
        match self {
            Level::ViewOnly => matches!(
                kind,
                "status" | "pending" | "history" | "subscribe" | "snapshot"
            ),
            Level::ViewAndApprove => ALLOWED.contains(&kind),
        }
    }
}

/// A phone's request, checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Vetted {
    /// Goes to agentd as it is (already built by us).
    Send(Request),
    /// An `approve` or `decline` for this question: the caller checks that it
    /// is open and was shown to this phone before it sends anything.
    Answer {
        id: Uuid,
        yes: bool,
        /// The phone's signature over this answer (base64); `link` checks it.
        sig: String,
    },
    /// Start sending events to this phone.
    Subscribe,
}

/// Why a request was turned away, in plain words for the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl Refusal {
    fn new(s: &str) -> Self {
        Refusal(s.into())
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub const NOT_FOR_PHONES: &str = "That isn't something a phone can do.";
pub const NOT_AT_THIS_LEVEL: &str = "This phone can only look, not change anything.";

fn text_field(req: &Value, field: &str, max: usize) -> Result<String, Refusal> {
    let t = req
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| Refusal::new("That request is missing its text."))?;
    if t.trim().is_empty() {
        return Err(Refusal::new("That request is empty."));
    }
    if t.chars().count() > max {
        return Err(Refusal::new("That request is too long."));
    }
    Ok(t.to_string())
}

fn sig_field(req: &Value) -> Result<String, Refusal> {
    let s = req
        .get("sig")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.chars().count() <= crate::approval::MAX_SIG_CHARS)
        .ok_or_else(|| Refusal::new(crate::approval::COULD_NOT_CHECK))?;
    Ok(s.to_string())
}

fn id_field(req: &Value) -> Result<Uuid, Refusal> {
    req.get("id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| Refusal::new("That question isn't one I know."))
}

/// Checks one phone request (`req`, the object under `"req"` in its message)
/// against the allow-list and the phone's stored `level`.
pub fn vet(level: Level, req: &Value) -> Result<Vetted, Refusal> {
    let kind = req
        .as_object()
        .and_then(|o| o.get("type"))
        .and_then(Value::as_str)
        .ok_or_else(|| Refusal::new(NOT_FOR_PHONES))?;
    // Exact text only: no case folding, no trimming, no look-alike letters.
    if !ALLOWED.contains(&kind) {
        return Err(Refusal::new(NOT_FOR_PHONES));
    }
    if !level.allows(kind) {
        return Err(Refusal::new(NOT_AT_THIS_LEVEL));
    }
    Ok(match kind {
        // Plain text only: no streaming and no structured replies.
        "ask" => Vetted::Send(Request::Ask {
            text: text_field(req, "text", MAX_ASK_CHARS)?,
            stream: false,
            accept: Vec::new(),
        }),
        // A phone can never override the "your screen is being shared" stop.
        "do" => Vetted::Send(Request::Do {
            goal: text_field(req, "goal", MAX_GOAL_CHARS)?,
            allow_while_shared: false,
            // Show-me is started at the computer, by the person who does the steps.
            show_me: false,
        }),
        "stop" => Vetted::Send(Request::Stop),
        "status" => Vetted::Send(Request::Status),
        "pending" => Vetted::Send(Request::Pending),
        "history" => Vetted::Send(Request::History),
        "snapshot" => Vetted::Send(Request::Snapshot),
        "subscribe" => Vetted::Subscribe,
        "approve" => Vetted::Answer {
            id: id_field(req)?,
            yes: true,
            sig: sig_field(req)?,
        },
        "decline" => Vetted::Answer {
            id: id_field(req)?,
            yes: false,
            sig: sig_field(req)?,
        },
        _ => return Err(Refusal::new(NOT_FOR_PHONES)),
    })
}

/// True for the agentd request variants a phone's allow-list can ever
/// produce. The match has no wildcard: a request type added to agentd later
/// does not compile here until someone decides, and the answer is "no".
pub fn is_phone_request(r: &Request) -> bool {
    match r {
        Request::Ask { .. }
        | Request::Do { .. }
        | Request::Stop
        | Request::Status
        | Request::Pending
        | Request::Approve { .. }
        | Request::Decline { .. }
        | Request::History
        | Request::Subscribe
        | Request::Snapshot => true,
        // A kept yes (an app's rights, saved) is given at the computer.
        Request::ApproveAlways { .. }
        | Request::PapStopReading { .. }
        | Request::Undo { .. }
        | Request::Tiers
        | Request::SetTier { .. }
        | Request::ClearSafeMode
        | Request::EmptyStaging
        | Request::SetDeviceOnly { .. }
        | Request::SetCloudKey { .. }
        | Request::Invoke { .. }
        | Request::SetJobModel { .. }
        | Request::MadeApps
        | Request::SummarisePage { .. }
        | Request::SuggestCommand { .. }
        | Request::SetCloudCap { .. }
        | Request::GetPrefs
        | Request::SetPref { .. }
        | Request::Spend
        | Request::GroupWindows { .. }
        | Request::Look { .. }
        | Request::QuestionDetails { .. }
        // The tree dump is a tool at the computer; the screen's text never goes to a phone.
        | Request::PapDump { .. }
        | Request::OnBehalf { .. }
        // Standing jobs are managed at the computer, not from a phone (yet).
        | Request::JobCreate { .. }
        | Request::JobList
        | Request::JobPause { .. }
        | Request::JobResume { .. }
        | Request::JobDelete { .. }
        | Request::JobRunNow { .. }
        // Reviews are read and settled at the computer, not from a phone (yet).
        | Request::ReviewOpen { .. }
        | Request::ReviewUndo { .. }
        | Request::ReviewAccept { .. }
        // Stop all jobs from a phone comes with the phone's own review work.
        | Request::StopAll => false,
    }
}
