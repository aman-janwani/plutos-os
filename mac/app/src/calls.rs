//! What the bar's page and the app say to each other. The page calls
//! `window.ipc.postMessage(JSON)` with a [`MacCall`]; the app calls
//! `window.__plutos.onEvent(text)` with a [`MacEvent`].
//!
//! The types `pikko-ipc` already has (`Folder`, `AskRow`, `AppProblem`, …)
//! are mirrored here with the same serde shapes, because `pikko-ipc` stays
//! free of ts-rs (as `desktop/bridge/src/home.rs` does); `tests/bindings.rs`
//! checks each pair reads the other's JSON, so the app converts with
//! `serde_json`. A page never sees a path: files reach it as a token the app
//! handed out, a name and a folder ([`PageFile`]).
//!
//! TypeScript is made with ts-rs into `desktop/ui/src/gen/mac/` by
//! `cargo test -p plutos-mac` and committed; `tests/bindings.rs` fails when
//! the committed copy is stale. ts-rs resolves `export_to` against its
//! export base, `./bindings` under this crate, hence the three `..`. A u64
//! is a `number` in TypeScript: JSON.parse never makes a bigint.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// What the page asks of the app. Unknown calls and fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "call", rename_all = "snake_case", deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum MacCall {
    /// The page is drawn and listening.
    Ready,
    /// Esc, or "Not now": hide the bar. A run keeps going.
    Close,
    /// The bar's height in CSS pixels, each time it changes.
    Resize {
        height: u32,
    },
    /// The first key after `Opened { opening }` reached the field.
    KeysReady {
        #[ts(type = "number")]
        opening: u64,
    },
    /// Find files by name; `seq` comes back in `Found`.
    Search {
        #[ts(type = "number")]
        seq: u64,
        query: String,
    },
    /// Open a file the app handed out, or show it in Finder.
    Open {
        token: String,
        in_finder: bool,
    },
    Start {
        job: PageJob,
    },
    Approve {
        approval: Uuid,
    },
    Decline {
        approval: Uuid,
    },
    Stop {
        id: Uuid,
    },
    /// Every file a waiting question is about.
    List {
        approval: Uuid,
    },
    Undo {
        change_id: Uuid,
    },
    History,
    Show {
        page: Page,
    },
    /// The cloud key, once, straight from the field. The app never sends it
    /// back.
    SetKey {
        key: String,
    },
    SetCap {
        usd: f64,
    },
    SetThisMacOnly {
        on: bool,
    },
    SetFolders {
        folders: Vec<Folder>,
    },
    SetHotkey {
        keys: String,
    },
    SetLogin {
        on: bool,
    },
    SetAutoUpdates {
        on: bool,
    },
    TryAgain,
    StopHomebrew,
    SaveReport,
    /// Open System Settings at Privacy, Files and Folders.
    OpenPrivacy,
    CheckUpdates,
    RemoveData,
    FinishWelcome,
}

/// What the app tells the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "event", rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum MacEvent {
    /// The bar was shown; `KeysReady` answers with the same number.
    Opened {
        #[ts(type = "number")]
        opening: u64,
    },
    /// What agentd and the app's settings say now. Also means agentd answers
    /// again, after `Trouble`.
    State {
        state: PageState,
    },
    /// The files found for `Search { seq }`.
    Found {
        #[ts(type = "number")]
        seq: u64,
        files: Vec<PageFile>,
        /// False while the names are still being read.
        ready: bool,
        /// Allowed folders macOS would not open.
        refused: Vec<Folder>,
        /// The job the words also ask for, if any.
        ask: Option<AskRow>,
    },
    Reply {
        reply: PageReply,
    },
    History {
        items: Vec<PageChange>,
    },
    /// agentd isn't running, and why.
    Trouble {
        trouble: PageTrouble,
    },
    /// A line of plain words from the app, e.g. about the hotkey.
    Note {
        text: String,
    },
}

/// A file as the page sees it: never a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub struct PageFile {
    /// Opens it through `Open`; good until the next search.
    pub token: String,
    pub name: String,
    /// The folder it is in, from the allowed one down: "Documents/House".
    pub folder: String,
}

/// Which page of the app to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum Page {
    Bar,
    History,
    Settings,
    Welcome,
}

/// Why agentd isn't there for the app (the supervisor's `Trouble`, without
/// the Homebrew path).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum PageTrouble {
    /// Three starts failed.
    WontStart,
    /// `brew services` runs the Homebrew agentd.
    Homebrew,
    /// Something else answers on the socket.
    AnotherCopy,
}

/// `pikko_ipc::AppState`, and the app's own settings and agentd's features.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub struct PageState {
    /// `None` means never chosen, which is not the same as none allowed.
    pub folders: Option<Vec<Folder>>,
    pub question: Option<Where>,
    pub write: Option<Where>,
    pub write_problem: Option<AppProblem>,
    pub device_only: bool,
    pub cloud_key: bool,
    pub cap_usd_per_month: f64,
    pub running: Option<Uuid>,
    /// The hotkey, e.g. "alt+space".
    pub hotkey: String,
    /// Start at login.
    pub login: bool,
    /// `StatusInfo.features`: a job is shown only when its feature is here.
    pub features: Vec<String>,
    /// Get updates by itself.
    pub updates: bool,
}

/// One change in History (`pikko_ipc::HistoryItem`, as the page shows it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub struct PageChange {
    #[ts(type = "number")]
    pub at_unix: u64,
    pub summary: String,
    pub undoable: bool,
    pub change_id: Option<Uuid>,
    /// Who asked, when it was not the person at this Mac.
    pub by: Option<String>,
}

/// `pikko_ipc::AppReply` as the page sees it: `Done`'s files are
/// [`PageFile`]s, and `State` and `Found` come as their own events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "reply", rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum PageReply {
    Step {
        id: Uuid,
        steps: Vec<String>,
        now: u32,
        place: Where,
    },
    Asking {
        id: Uuid,
        approval: Uuid,
        summary: String,
        button: String,
        groups: Vec<ListGroup>,
        note: String,
    },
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
        files: Vec<PageFile>,
        place: Where,
    },
    Stopped {
        id: Uuid,
        message: String,
        change_id: Option<Uuid>,
    },
    Problem {
        id: Option<Uuid>,
        problem: AppProblem,
        message: String,
        folder: Option<Folder>,
    },
    Ok,
}

/// `pikko_ipc::AppJob`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "job", rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum PageJob {
    Tidy { folder: Folder },
    Write { text: String, place: Where },
    Question { text: String, place: Where },
}

/// `pikko_ipc::Folder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum Folder {
    Downloads,
    Documents,
    Desktop,
}

/// `pikko_ipc::Where`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum Where {
    Device,
    Cloud,
}

/// `pikko_ipc::AskRow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub enum AskRow {
    Tidy { folder: Folder },
    Write { place: Option<Where> },
    Question { place: Option<Where> },
}

/// `pikko_ipc::ListGroup`: "Downloads/PDFs", "23 PDFs", 23.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub struct ListGroup {
    pub folder: String,
    pub words: String,
    pub count: u32,
}

/// `pikko_ipc::ListFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
pub struct ListFile {
    pub name: String,
    pub group: u32,
}

/// `pikko_ipc::AppProblem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/mac/")]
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
    /// One a newer agentd knows and this page doesn't.
    #[serde(other)]
    Other,
}
