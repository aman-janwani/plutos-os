//! The messages of the Mac app: `Request::App` and `Response::App`. Detected
//! with the `app` feature in `StatusInfo.features`, never by protocol number.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{FileHit, Where};

/// What the Mac app asks, e.g. `{"type":"app","op":"search",...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AppRequest {
    State,
    /// The folders the app may look in and tidy. Answered with `Ok`.
    SetFolders {
        folders: Vec<Folder>,
    },
    /// Find files by name. `seq` comes back in `Found`, so the app can drop
    /// an answer to words typed earlier.
    Search {
        seq: u64,
        query: String,
    },
    /// Start a job under an id the app chose.
    Ask {
        id: Uuid,
        #[serde(flatten)]
        job: AppJob,
    },
    /// Say yes to the question `approval` of run `id`. When it isn't waiting
    /// the answer is `Problem` with `ListExpired`.
    Approve {
        id: Uuid,
        approval: Uuid,
    },
    /// Stop a run. Answered with `Ok`, or `Problem` with `NotHere` when there
    /// is no such run.
    Cancel {
        id: Uuid,
    },
    /// Every file the question `approval` is about. When it isn't waiting the
    /// answer is `Problem` with `ListExpired`.
    List {
        approval: Uuid,
    },
    /// Remove what agentd keeps for the app. Answered with `Ok`.
    RemoveData,
}

/// The folders the app can be allowed to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Folder {
    Downloads,
    Documents,
    Desktop,
}

impl Folder {
    /// Every folder, in the order they are shown.
    pub const ALL: [Folder; 3] = [Folder::Downloads, Folder::Documents, Folder::Desktop];

    /// Its name in the home folder, which is also what people call it.
    pub fn name(&self) -> &'static str {
        match self {
            Folder::Downloads => "Downloads",
            Folder::Documents => "Documents",
            Folder::Desktop => "Desktop",
        }
    }
}

/// A job for the assistant. `place` is where the person was told it would
/// run; agentd refuses with `PlaceChanged` if it would now run elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case")]
pub enum AppJob {
    Tidy { folder: Folder },
    Write { text: String, place: Where },
    Question { text: String, place: Where },
}

/// What the Mac app is told, e.g.
/// `{"type":"app","data":{"reply":"found",...}}`. Paths in `files` go only to
/// the app itself, which swaps them for tokens before its pages see them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum AppReply {
    State(AppState),
    /// The files found for `Search`.
    Found {
        seq: u64,
        files: Vec<FileHit>,
        /// False while the names are still being read.
        ready: bool,
        /// Allowed folders that macOS would not open.
        refused: Vec<Folder>,
        /// The job the words also ask for, if any.
        ask: Option<AskRow>,
    },
    /// How far a run is.
    Step {
        id: Uuid,
        steps: Vec<String>,
        /// The index in `steps` of the one being worked on; those before it
        /// are done.
        now: u32,
        place: Where,
    },
    /// The run waits for a yes (`Approve` with this `approval`).
    Asking {
        id: Uuid,
        approval: Uuid,
        summary: String,
        button: String,
        groups: Vec<ListGroup>,
        note: String,
    },
    /// The files a waiting question is about.
    List {
        approval: Uuid,
        files: Vec<ListFile>,
    },
    Answer {
        id: Uuid,
        text: String,
        place: Where,
    },
    Done {
        id: Uuid,
        message: String,
        detail: String,
        change_id: Option<Uuid>,
        files: Vec<String>,
        place: Where,
    },
    /// The run was stopped. `change_id` is set when something had already
    /// been changed.
    Stopped {
        id: Uuid,
        message: String,
        change_id: Option<Uuid>,
    },
    /// Something could not be done. `id` is the run, when there was one.
    Problem {
        id: Option<Uuid>,
        problem: AppProblem,
        message: String,
        folder: Option<Folder>,
    },
    Ok,
}

/// What the app needs to draw itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppState {
    /// `None` means never chosen, which is not the same as none allowed.
    pub folders: Option<Vec<Folder>>,
    /// Where a question would run now; `None` when it can't.
    pub question: Option<Where>,
    /// Where writing would run now; `None` when it can't, and
    /// `write_problem` says why.
    pub write: Option<Where>,
    pub write_problem: Option<AppProblem>,
    pub device_only: bool,
    /// Whether a cloud key is saved. Never the key.
    pub cloud_key: bool,
    pub cap_usd_per_month: f64,
    pub running: Option<Uuid>,
}

/// The job a search's words also ask for, shown as a row above the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AskRow {
    Tidy { folder: Folder },
    Write { place: Option<Where> },
    Question { place: Option<Where> },
}

/// Files that go to the same folder: "Downloads/PDFs", "23 PDFs", 23.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListGroup {
    pub folder: String,
    pub words: String,
    pub count: u32,
}

/// One file of a question; `group` is its index in `Asking`'s `groups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListFile {
    pub name: String,
    pub group: u32,
}

/// Why something could not be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppProblem {
    NoKey,
    KeyRefused,
    MonthlyLimit,
    Offline,
    ThisMacOnly,
    Keychain,
    OutOfCredit,
    CloudBusy,
    BadAnswer,
    NoLocalModel,
    PlaceChanged,
    FolderRefused,
    DiskFull,
    Busy,
    ListExpired,
    SaveFailed,
    NotHere,
    /// One a newer agentd knows and this reader doesn't.
    #[serde(other)]
    Other,
}
