//! The wire protocol between agentd and its clients (the `pikko` command and the
//! desktop shell): one JSON object per line.
//!
//! Compatibility rule: Pikko 0.3.0 is in the field, so changes are additive only.
//! Every new field is optional with a default and is left out of the JSON when it
//! holds its default, so unchanged messages are byte-identical to 0.3.0.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Bumped whenever the protocol gains something a client may want to detect.
///
/// 4: the `snapshot` request, `on_behalf` wrapper, `progress`, `question` and
/// `question_closed` events, and `by` on history items (phone control).
pub const PROTOCOL_VERSION: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    JustDoesIt,
    AsksFirst,
    Off,
    UserOnly,
}

/// Where a piece of work runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Where {
    Device,
    Cloud,
}

/// The tools an app may ask for with `Request::Invoke`. `music.play_mix`,
/// `apps.make`, `apps.change` and `docs.export` are deliberately absent: they
/// are reached only through the ask router, and the apps' own Export buttons
/// run `pikko-export` inside the module. agentd refuses any other tool, and
/// each app's own `Invoker` list is a subset of this one.
pub const INVOCABLE: &[&str] = &[
    "docs.create",
    "docs.rewrite",
    "apps.install",
    "apps.uninstall",
    "apps.remove_made",
];

/// A secret that never shows up in `Debug` output. On the wire it is a plain string.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(s: impl Into<String>) -> Self {
        SecretString(s.into())
    }

    /// The secret itself. Call only where it goes straight to its store.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

/// The secret is overwritten before its memory is given back.
impl Drop for SecretString {
    fn drop(&mut self) {
        wipe(std::mem::take(&mut self.0));
    }
}

/// Overwrites a string's bytes with zeros, then frees it. For text that held
/// a secret, such as the request line it arrived in.
pub fn wipe(s: String) {
    let mut bytes = s.into_bytes();
    for b in bytes.iter_mut() {
        // SAFETY: `b` is a valid, aligned, exclusive reference. A volatile
        // write is never optimised away, though the memory is freed next.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
}

/// The kind of work a model is chosen for. `Chat` always uses the default
/// model; the rest can each be given their own in agentd's `[models]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Chat,
    Document,
    Sheet,
    Slides,
    App,
    Rewrite,
}

/// An app the person made, as listed by `Request::MadeApps`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeApp {
    pub id: String,
    pub name: String,
    pub version: u32,
    pub updated_unix: u64,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Ask {
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        stream: bool,
        /// Structured reply kinds this client can show (`"file_results"`).
        /// A 0.3.0 client never sends it, so its bytes are unchanged.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        accept: Vec<String>,
    },
    Approve {
        id: Uuid,
    },
    Decline {
        id: Uuid,
    },
    Undo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change_id: Option<Uuid>,
    },
    History,
    Tiers,
    SetTier {
        action: String,
        tier: Tier,
    },
    /// The user confirms their settings after damage was found.
    ClearSafeMode,
    /// Ask to permanently empty the recoverable area (goes through approval).
    EmptyStaging,
    /// The "This device only" switch.
    SetDeviceOnly {
        on: bool,
    },
    /// Ask for the daemon's current state.
    Status,
    /// Keep the connection open and receive events as they happen.
    Subscribe,
    /// Store the cloud key (goes straight to the secret store).
    SetCloudKey {
        key: SecretString,
    },
    /// An app asks for one of the few tools it may use (see agentd's
    /// `INVOCABLE` list). It goes through the same approval, snapshot and
    /// history path as any other action. An approval it raises belongs to the
    /// daemon, not to this connection: the shell answers it with `Approve` or
    /// `Decline` on its own connection.
    Invoke {
        tool: String,
        args: serde_json::Value,
    },
    /// Choose the model for one kind of work (written to agentd's config).
    SetJobModel {
        job: Job,
        model: String,
    },
    /// List the apps the person made.
    MadeApps,
    /// Summarise a web page's text (the browser extension asks for this).
    SummarisePage {
        title: String,
        text: String,
    },
    /// Ask for one single-line shell command and what each part means. The
    /// model is offered no tools and nothing is run. An older agentd answers
    /// `Error` to this unknown type.
    SuggestCommand {
        text: String,
    },
    /// Set the monthly cloud spending limit, in whole US dollars (1 to 1000).
    SetCloudCap {
        usd_per_month: u32,
    },
    /// The assistant's saved choices.
    GetPrefs,
    /// Change one saved choice.
    SetPref {
        pref: AiPref,
    },
    /// This month's cloud spend and the recent cloud calls.
    Spend,
    /// Ask the on-device model to sort open windows into named groups.
    GroupWindows {
        windows: Vec<WindowBrief>,
    },
    /// Look at the screen (or one window) and describe it. Asks first, with
    /// the per-look cloud sentence.
    Look {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
    },
    /// Work towards a goal on the screen, step by step.
    Do {
        goal: String,
        /// Allow this session while the screen is shared or a call is on.
        #[serde(default, skip_serializing_if = "is_false")]
        allow_while_shared: bool,
    },
    /// Stop the running screen session.
    Stop,
    /// List the questions still waiting for an answer.
    Pending,
    /// Standing jobs (feature `standing_jobs`): make one from a confirmed
    /// job card. An older agentd answers `Error` to these unknown types.
    JobCreate {
        job: JobSpec,
    },
    /// The standing jobs, as `Response::Jobs`.
    JobList,
    /// Stop a job's schedule (a running run finishes). The morning brief is
    /// turned off this way.
    JobPause {
        id: Uuid,
    },
    JobResume {
        id: Uuid,
    },
    /// Delete a job (the built-in morning brief can only be paused).
    JobDelete {
        id: Uuid,
    },
    /// Run a job once now, whatever its schedule says ("Try it once now").
    JobRunNow {
        id: Uuid,
    },
    /// One picture of the screen for a client that shows it (the phone link):
    /// redacted exactly like what `Look` sends the model, about 720 pixels
    /// wide, JPEG at quality 60. Refused while screen access is off. Nothing
    /// goes to a model, so it asks nothing. An older agentd answers `Error`
    /// to this unknown type.
    Snapshot,
    /// The full text of one waiting question, as a one-item `Pending` reply
    /// (empty when it is not waiting). Covers every kind of question, which
    /// `Pending` does not: it lists screen questions only.
    QuestionDetails {
        id: Uuid,
    },
    /// Run `request` on behalf of `from` (a phone's name), so History can say
    /// who asked. It changes nothing else: the request goes through the same
    /// tiers, approvals and limits. Wrapping a wrapper is refused. The name is
    /// cleaned and cut to 40 characters.
    OnBehalf {
        from: String,
        request: Box<Request>,
    },
}

/// What a standing job's run may touch. Each is a fixed set of tools in
/// agentd; a tool outside the job's scopes is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Files,
    Documents,
    Apps,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

/// When a standing job runs, in the person's local time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobSchedule {
    /// Every day at `at` ("08:00", 24 hour clock).
    Daily { at: String },
    /// Every week on `day` at `at`.
    Weekly { day: Weekday, at: String },
    /// Only when asked ("Try it once now").
    Manual,
}

/// A standing job as the person confirmed it on the job card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobSpec {
    pub name: String,
    /// What to do, in the person's own words.
    pub what: String,
    pub schedule: JobSchedule,
    /// What the run may touch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks_at: Vec<Scope>,
    /// What it does, in plain words (shown on the card).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub does: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks_first: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Idle,
    Running,
    /// A run is waiting for the person's OK.
    Waiting,
    Paused,
}

/// One standing job, as listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobView {
    pub id: Uuid,
    #[serde(flatten)]
    pub spec: JobSpec,
    /// `"brief"` for the built-in morning brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    pub state: JobState,
    /// A running job's step and how many there are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
    /// One line of plain words about what it is doing or did last.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runs_today: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobEventKind {
    Started,
    Progress,
    Result,
    /// The run needs the person: `approval` is the executor's approval id.
    Question,
    Failed,
    /// The morning brief: `lines` are its bullets.
    Brief,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Brief,
    Chatty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Formality {
    Friendly,
    Formal,
}

/// Whether a note may be sent to the cloud when the person presses
/// Summarise. `Ask` (the default) means they have not chosen yet, so nothing
/// is sent until they do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotesCloud {
    #[default]
    Ask,
    Allow,
    Never,
}

/// The exact `Refused` message agentd gives to a Notes Summarise request when
/// the person has not yet chosen whether notes may go to the cloud. The Notes
/// app answers it by asking them; nothing was sent.
pub const NOTES_CLOUD_CONSENT_NEEDED: &str = "pikko:notes-cloud-consent-needed";

/// One assistant choice to change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiPref {
    CloudModel(String),
    SpendCapUsd(f64),
    Tone(Tone),
    Formality(Formality),
    AssistantName(String),
    WindowSort(bool),
    ShowMeHow(bool),
    NotesCloud(NotesCloud),
    CloudFolderAdd(String),
    CloudFolderRemove(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefsView {
    pub cloud_model: String,
    pub spend_cap_usd: f64,
    pub tone: Tone,
    pub formality: Formality,
    pub assistant_name: String,
    pub window_sort: bool,
    pub show_me_how: bool,
    #[serde(default)]
    pub notes_cloud: NotesCloud,
    pub cloud_folders: Vec<String>,
}

/// One cloud call, as shown in the log. Never holds the prompt or the reply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CloudLogItem {
    pub at_unix: u64,
    pub model: String,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpendView {
    pub month_usd: f64,
    pub cap_usd: f64,
    pub recent: Vec<CloudLogItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBrief {
    pub id: u64,
    pub app: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGroup {
    pub name: String,
    pub ids: Vec<u64>,
}

/// A question waiting for `approve <id>` or `decline <id>`, from any connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub id: Uuid,
    pub summary: String,
    pub details: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve_label: Option<String>,
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Where>,
}

/// Where a screen session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPhase {
    Starting,
    Running,
    Paused,
    HandedOver,
    Done,
    GaveUp,
    Stopped,
    LimitReached,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionView {
    pub phase: SessionPhase,
    pub text: String,
    pub step: u32,
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Where>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<String>,
}

/// What kind of thing a recorded change touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Files,
    Setting,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub at_unix: u64,
    pub summary: String,
    pub undoable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChangeKind>,
    /// Who asked, when it was not the person at the computer (a phone's name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierItem {
    pub action: String,
    pub tier: Tier,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusInfo {
    pub protocol: u32,
    pub version: String,
    pub device_only: bool,
    pub cloud_configured: bool,
    /// Set (with a plain-words reason) while the daemon is in safe mode.
    pub safe_mode: Option<String>,
    pub locked: bool,
    /// True while a cloud request is out, so a client that connects (or
    /// reconnects) mid-request shows the cloud from the start.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cloud_in_use: bool,
    /// Optional things this agentd can do (`suggest`, `file_results`), so a
    /// client can detect them. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// The monthly cloud spending limit in US dollars. Left out by an older
    /// agentd, which has a fixed limit it doesn't report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap_usd_per_month: Option<f64>,
}

/// One piece of a suggested command and what it means, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionPart {
    pub bit: String,
    pub means: String,
}

/// One file found by the read-only file search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileHit {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
}

/// How an approval ended; see [`Response::ApprovalSettled`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Settled {
    Approved,
    Declined,
    Expired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Response {
    Done {
        message: String,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change_id: Option<Uuid>,
        /// What a tool produced for the caller, when it produced anything.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
    },
    NeedsApproval {
        id: Uuid,
        summary: String,
        details: Vec<String>,
        /// Other things asked for in the same request that haven't been run yet.
        #[serde(default)]
        not_run: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approve_label: Option<String>,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
    },
    Refused {
        message: String,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
    },
    /// The answer to `SuggestCommand`. Never run by agentd.
    Suggestion {
        command: String,
        parts: Vec<SuggestionPart>,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
    },
    /// The answer to an `Ask` that accepted `"file_results"`, when the answer
    /// is a list of files found by the read-only file search.
    FileResults {
        message: String,
        files: Vec<FileHit>,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
    },
    History(Vec<HistoryItem>),
    Tiers(Vec<TierItem>),
    Error {
        message: String,
    },
    /// Event: work has started, and where it runs once that is known.
    Working {
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
    },
    Status(StatusInfo),
    MadeApps(Vec<MadeApp>),
    Prefs(PrefsView),
    Spend(SpendView),
    WindowGroups(Vec<WindowGroup>),
    /// Event: the cloud is (or has stopped being) in use.
    CloudUse {
        active: bool,
    },
    /// Event: the "This device only" switch changed.
    DeviceOnly {
        on: bool,
    },
    /// Event: something was changed (or undone).
    Changed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change_id: Option<Uuid>,
        summary: String,
    },
    /// What the screen looked like, in words.
    Looked {
        description: String,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
    },
    /// Where a screen session is.
    Session(SessionView),
    /// The questions waiting for an answer.
    Pending(Vec<PendingQuestion>),
    /// Event: an approval ended (approved and run, declined, expired or
    /// failed). `id` is the one in the `NeedsApproval` it settles, so the app
    /// that raised it can match. `result` is the tool's result, at most 4 KB.
    ApprovalSettled {
        id: Uuid,
        how: Settled,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change_id: Option<Uuid>,
    },
    /// The standing jobs (the reply to `JobList`, `JobCreate` and the other
    /// job requests, and an event whenever any of them changes).
    Jobs(Vec<JobView>),
    /// Event: a standing job's run reports (see [`JobEventKind`]).
    JobEvent {
        id: Uuid,
        /// One run's id: every event of a run carries it.
        run: Uuid,
        kind: JobEventKind,
        text: String,
        /// The brief's bullets, or a result's list; left out when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        of: Option<u32>,
        /// With `Question`: the approval waiting, the same id as the
        /// `NeedsApproval` event published with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<Uuid>,
    },
    /// Event: a session moved on. The plain-words text of the step and the
    /// phase, for a client that only wants progress. Sent with every change of
    /// the `Session` view.
    Progress {
        phase: SessionPhase,
        step: u32,
        text: String,
    },
    /// Event: a question is waiting for `approve <id>` or `decline <id>`.
    /// `summary` is the question's short sentence; its `details` can name
    /// files, so they are not in events: `QuestionDetails` asks for them.
    /// `expires_in_secs` is how long it waits.
    Question {
        id: Uuid,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approve_label: Option<String>,
        #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
        place: Option<Where>,
        expires_in_secs: u64,
    },
    /// Event: that question was answered (from anywhere), or ran out of time.
    QuestionClosed {
        id: Uuid,
        how: Settled,
    },
    /// The answer to `Snapshot`: one JPEG, base64 text, with its size in pixels.
    Snapshot {
        width: u32,
        height: u32,
        jpeg_base64: String,
    },
}
