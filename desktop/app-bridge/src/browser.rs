//! Plutos Browser (`pikko-browser`): what its chrome page and the browser
//! say to each other. The host sends one event, `browser_state`
//! ([`BrowserState`]); the page calls `AppCall::Browser*`.
//!
//! Task 45b owns this file. Until its branch lands, `BrowserState`, `TabView`
//! and `Security` here are the smallest copies 45d needs (45b's shapes, plus
//! the `tools` field 45d adds); the rest is 45d's: menus, bookmarks,
//! downloads, find, zoom and site permissions. No field ever carries a file
//! path: a download is named by its file name only.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The browser's whole state, sent as `browser_state` on every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserState {
    pub tabs: Vec<TabView>,
    pub front: u32,
    /// The sandbox check failed: no page is shown (Task 45a).
    pub refused: bool,
    /// Task 45d: find, zoom, the permission question, menus, downloads, bookmarks.
    pub tools: BrowserTools,
}

/// One tab as the chrome shows it.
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
}

/// The lock in the address bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum Security {
    Secure,
    NotSecure,
    Error,
}

/// Task 45d's part of the state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BrowserTools {
    /// The front tab's zoom (0.3 to 3.0; 1 is 100%).
    pub zoom: f64,
    /// The find bar, when it is open.
    pub find: Option<FindView>,
    /// A site's question, when one waits (the permission bar).
    pub ask: Option<PermissionAsk>,
    /// What the small view over the page shows, when it is open.
    pub popover: Option<Popover>,
    pub downloads: Vec<DownloadItem>,
    pub bookmarks: Vec<BookmarkItem>,
    /// The front tab's address is a bookmark (the star is filled).
    pub bookmarked: bool,
    /// The front tab shows its reader view.
    pub reader: bool,
}

/// The find bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct FindView {
    pub text: String,
    /// How many times the text is on the page (at most 1,000 are counted).
    pub count: u32,
    /// False when the text isn't on the page.
    pub found: bool,
}

/// A site asks for the camera, the microphone, the location or
/// notifications, or to download a file nobody clicked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct PermissionAsk {
    /// The whole question, e.g. "maps.example.com wants to know your location."
    pub text: String,
    /// "Remember for this site" is offered (never in a private window, nor
    /// for a download).
    pub can_remember: bool,
}

/// The small chrome view over the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum Popover {
    Menu,
    Downloads,
    Bookmarks,
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum DownloadState {
    Running,
    Done,
    Failed,
}

/// One download: its file name, never its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct DownloadItem {
    pub id: u32,
    pub name: String,
    pub state: DownloadState,
    // u64 in Rust; plain numbers on the wire (sizes fit in 2^53).
    #[ts(type = "number")]
    pub received: u64,
    #[ts(type = "number | null")]
    pub total: Option<u64>,
    /// Plain words on why it stopped or wasn't opened.
    pub note: Option<String>,
}

/// One bookmark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub struct BookmarkItem {
    #[ts(type = "number")]
    pub id: i64,
    pub title: String,
    pub url: String,
}

/// The browser menu's items (`AppCall::BrowserMenu`). `Show` opens the menu
/// over the page; `Close` closes whatever is open there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum MenuItem {
    Show,
    Close,
    Downloads,
    Bookmarks,
    Find,
    Print,
    Reader,
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

/// `AppCall::BrowserBookmark`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum BookmarkOp {
    /// Bookmark the front tab's page (the star). Again removes it.
    Toggle,
    Remove {
        #[ts(type = "number")]
        id: i64,
    },
    /// Open it in the front tab.
    Open {
        #[ts(type = "number")]
        id: i64,
    },
}

/// `AppCall::BrowserDownloads`. Nothing a download holds is ever run by the
/// browser itself: `Open` hands the file to the app the person set for its
/// type, and only on their click; a file that runs or installs something
/// opens its folder instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(export, export_to = "../../ui/src/gen/apps/")]
pub enum DownloadOp {
    Open {
        id: u32,
    },
    /// Open the folder it is in.
    Show {
        id: u32,
    },
    Cancel {
        id: u32,
    },
    /// Forget the finished and failed ones (the files stay).
    Clear,
}

/// The longest text the find bar sends.
pub const MAX_FIND_CHARS: usize = 500;
