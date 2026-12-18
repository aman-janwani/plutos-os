//! Plutos Browser's chrome and its host (`pikko-browser`): what the chrome's
//! page is told (`browser_state`, `browser_first_run`, `browser_update`) and
//! the shapes its calls carry. The page shows what the host says; it keeps
//! nothing itself.
//!
//! `BrowserState`, `TabView` and `Security` are Task 45b's; Task 45c adds the
//! tab operations, suggestions, the first-run choice and the update bar.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The longest text `browser_suggest` and `browser_navigate` take, in
/// characters (an address bar's worth).
pub const MAX_BROWSER_INPUT_CHARS: usize = 8192;
/// The longest search engine id.
pub const MAX_ENGINE_ID_CHARS: usize = 32;

/// A change to the tab strip (`browser_tab`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum TabOp {
    /// A new tab after the front one, in front.
    New,
    Close {
        id: u32,
    },
    Switch {
        id: u32,
    },
    /// Move a tab to `to` in the strip (past the end means last).
    Move {
        id: u32,
        to: u32,
    },
    /// Bring back the last closed tab (the last ten are kept).
    Reopen,
}

/// One line under the address bar (`browser_suggest`'s answer). From this
/// computer's history and bookmarks only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum Suggestion {
    Open { url: String, title: String },
    Search { words: String },
}

/// How a tab's connection is shown in the address bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum Security {
    Secure,
    NotSecure,
    Error,
}

/// One tab, as the strip and the address bar show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct TabView {
    pub id: u32,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub security: Security,
    pub can_back: bool,
    pub can_forward: bool,
    /// Room for the tab menu and tab groups (Task 45n): pinned to the start
    /// of the strip, its sound off, the group it is in.
    pub pinned: bool,
    pub muted: bool,
    pub group: Option<u32>,
}

/// The `browser_state` event: one window's tabs in strip order and the
/// front one. Each window's chrome is sent its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserState {
    /// The window these tabs are in.
    pub window: u32,
    pub tabs: Vec<TabView>,
    pub front: u32,
    /// No web page may load here (the sandbox is off).
    pub refused: bool,
}

/// A search engine offered at first run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct EngineView {
    pub id: String,
    pub name: String,
}

/// The `browser_first_run` event: ask which engine to search with. The first
/// is DuckDuckGo, and is chosen until the person picks another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserFirstRun {
    pub engines: Vec<EngineView>,
}

/// The `browser_resend` event: a tab would send a form again (a reload, or a
/// step back to a page a form made). Nothing is sent until the person
/// answers `browser_resend { send }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserResendAsk {
    pub tab: u32,
    /// The site the form goes to (its host), for the question.
    pub site: String,
}

/// The `browser_update` event: WebKitGTK was updated, and a restart finishes
/// it ("Restart to finish an update").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserUpdate {
    pub restart: bool,
    /// Why a restart the person asked for did not happen, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
