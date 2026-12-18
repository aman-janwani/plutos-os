//! Plutos Browser's chrome: what the browser tells its own buttons, and the
//! limits on what they may ask. The chrome is a Plutos web app
//! (`pikko://app/browser/`); the page itself is a native WebKit view beside
//! it, which this bridge never reaches.
//!
//! Task 45b: `BrowserState`, `TabView`, `Security` and the window's calls.
//! Task 45c: the tab operations, suggestions, the first-run choice, the
//! update bar and "Send the form again?".

use pikko_bridge::Rect;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::call::AppCall;
use crate::decode::AppError;

/// The most bytes the address bar may send (what was typed).
pub const MAX_BROWSER_INPUT_BYTES: usize = 8 * 1024;
/// The largest page area, and the farthest it may start from the window's
/// corner, in logical pixels.
pub const MAX_PAGE_AREA_PX: u32 = 16_384;
/// The longest search engine id.
pub const MAX_ENGINE_ID_CHARS: usize = 32;

/// How safe the front page's connection is, as the lock shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum Security {
    /// https with a valid certificate.
    Secure,
    /// http, or nothing loaded yet.
    NotSecure,
    /// The certificate was not valid: the browser's error page shows instead
    /// of the site.
    Error,
}

/// One tab as the chrome shows it. The title and address are the page's
/// words: the chrome shows them as text, never as markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct TabView {
    pub id: u32,
    pub title: String,
    /// The address of what the tab shows ("" before anything is opened).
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

/// The `browser_state` event, and the reply to `BrowserReady`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserState {
    /// The window these tabs are in (each window's chrome is sent its own).
    pub window: u32,
    pub tabs: Vec<TabView>,
    /// The id of the tab in front.
    pub front: u32,
    /// The sandbox check failed: no page is ever loaded, and the chrome shows
    /// "This computer can't run web pages safely."
    pub refused: bool,
}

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserUpdate {
    pub restart: bool,
    /// Why a restart the person asked for did not happen, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// `{"event": "browser_state", "data": state}`, as the chrome reads it.
pub fn browser_state_event(state: &BrowserState) -> String {
    serde_json::json!({ "event": "browser_state", "data": state }).to_string()
}

/// The browser's size limits: what was typed (an address bar's worth, in
/// bytes: 45b counted bytes and 45c characters, and bytes is the stricter),
/// where the page goes, and an engine id that is only lower-case letters.
pub(crate) fn check_browser(call: &AppCall) -> Result<(), AppError> {
    let bad = |why: &str| Err(AppError::Malformed(why.into()));
    match call {
        AppCall::BrowserNavigate { input: text } | AppCall::BrowserSuggest { text }
            if text.len() > MAX_BROWSER_INPUT_BYTES =>
        {
            bad("text too long")
        }
        AppCall::BrowserFirstRun { engine }
            if engine.is_empty()
                || engine.len() > MAX_ENGINE_ID_CHARS
                || !engine.bytes().all(|b| b.is_ascii_lowercase()) =>
        {
            bad("no such engine")
        }
        AppCall::BrowserPageArea { rect } if !area_fits(rect) => bad("page area out of range"),
        _ => Ok(()),
    }
}

fn area_fits(r: &Rect) -> bool {
    r.width <= MAX_PAGE_AREA_PX
        && r.height <= MAX_PAGE_AREA_PX
        && r.x.unsigned_abs() <= MAX_PAGE_AREA_PX
        && r.y.unsigned_abs() <= MAX_PAGE_AREA_PX
}
