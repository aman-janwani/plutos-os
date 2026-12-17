//! Plutos Browser's pure core: everything that decides, kept apart from GTK
//! and WebKit so it tests without a display and builds on every platform
//! (a Mac port later is mostly a new view layer).
//!
//! - [`tabs`]: the tab list, the front tab, closing and reopening.
//! - [`history`] and [`bookmarks`]: SQLite files in the profile, on this
//!   computer only.
//! - [`omnibox`]: what was typed is an address or words, and suggestions
//!   from history and bookmarks only (nothing is sent while typing).
//! - [`search`]: the fixed list of search engines (D4).
//! - [`session`]: the session file that brings tabs back after a crash.
//! - [`update`]: seeing that WebKitGTK was replaced, and when a restart may
//!   happen by itself.

pub mod bookmarks;
pub mod history;
pub mod omnibox;
pub mod search;
pub mod session;
pub mod tabs;
pub mod update;

mod text;

pub use bookmarks::{Bookmark, BookmarkId, Bookmarks};
pub use history::{History, Visit};
pub use omnibox::{Input, Omnibox, Suggestion, classify};
pub use search::{DEFAULT_ENGINE, ENGINES, SearchEngine, search_url};
pub use session::{SavedSession, SavedTab, SavedWindow, SessionFile};
pub use tabs::{ClosedTab, TabId, TabPage, TabState, Tabs, WindowId};
pub use update::{UpdateWatch, may_restart};
