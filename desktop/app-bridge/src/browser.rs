//! Plutos Browser's chrome: what the browser tells its own buttons, and the
//! limits on what they may ask. The chrome is a Plutos web app
//! (`pikko://app/browser/`); the page itself is a native WebKit view beside
//! it, which this bridge never reaches.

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
}

/// The `browser_state` event, and the reply to `BrowserReady`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserState {
    pub tabs: Vec<TabView>,
    /// The id of the tab in front.
    pub front: u32,
    /// The sandbox check failed: no page is ever loaded, and the chrome shows
    /// "This computer can't run web pages safely."
    pub refused: bool,
}

/// `{"event": "browser_state", "data": state}`, as the chrome reads it.
pub fn browser_state_event(state: &BrowserState) -> String {
    serde_json::json!({ "event": "browser_state", "data": state }).to_string()
}

/// The browser's size limits: what was typed, and where the page goes.
pub(crate) fn check_browser(call: &AppCall) -> Result<(), AppError> {
    let bad = |why: &str| Err(AppError::Malformed(why.into()));
    match call {
        AppCall::BrowserNavigate { input } if input.len() > MAX_BROWSER_INPUT_BYTES => {
            bad("address too long")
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
