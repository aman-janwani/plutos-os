//! The tab list of one window: order, the front tab, closing and reopening.
//!
//! The list is the browser's own record; the web views follow it. Each tab
//! keeps its address, title and back list (`WebView::session_state`,
//! serialized) so a closed tab, a crash or a restart brings it back whole.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::session::{SavedTab, SavedWindow};
use crate::text::is_web;

/// How many closed tabs [`Tabs::reopen`] can bring back.
pub const CLOSED_KEPT: usize = 10;

/// A tab, for as long as it is open. A reopened tab gets a new id. Ids are
/// unique in the process, across windows (a tab can move to another window
/// and keep its id), and start at 1, so `TabId(0)` never names a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TabId(pub u32);

/// A browser window. Each window has its own [`Tabs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WindowId(pub u32);

impl Default for WindowId {
    /// The first window.
    fn default() -> WindowId {
        WindowId(1)
    }
}

static LAST_TAB_ID: AtomicU32 = AtomicU32::new(0);

fn next_tab_id() -> TabId {
    TabId(LAST_TAB_ID.fetch_add(1, Ordering::Relaxed) + 1)
}

/// What the rest of the browser needs to know about a tab: which is in
/// front, and what keeps it awake (tab sleep, Task 45f) or stops a restart
/// after an update ([`crate::update::may_restart`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabState {
    pub id: TabId,
    /// It has a live web view (not asleep).
    pub awake: bool,
    pub front: bool,
    /// When it was last shown (or opened), in the browser's milliseconds.
    pub last_shown_ms: u64,
    /// Its media plays, with sound or muted.
    pub playing: bool,
    /// The assistant works in it: invoked within the last 2 minutes (Task 45g
    /// sets this).
    pub assistant: bool,
    /// Its page asks before it is closed (`try_close` was answered no).
    pub asks_before_close: bool,
    /// Its camera, microphone or screen is in use (a call, even a silent one).
    pub capturing: bool,
    /// It is sending a body (a POST, PUT or PATCH not yet answered).
    pub uploading: bool,
    /// Text was entered in it (an input event on a text field or editable
    /// content), or the assistant set a value, since its page last loaded.
    pub typed: bool,
    /// The person pinned it (Task 45c sets this).
    pub pinned: bool,
    /// It opened a popup that is still open, or is that popup (a payment or a
    /// sign-in waits on the other; Task 45c sets this).
    pub paired: bool,
}

/// What a tab shows, how it got there, and how the person marked it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TabPage {
    /// The address, or empty for a new tab that shows nothing yet.
    pub url: String,
    pub title: String,
    /// The back and forward list: `WebView::session_state`, serialized. Kept
    /// in memory only (a closed tab, a sleeping one), never in the session
    /// file: it can hold what a form sent.
    pub state: Vec<u8>,
    /// How far down the page was scrolled, in CSS pixels.
    pub scroll: u32,
    /// Pinned to the start of the strip (the tab menu arrives later).
    pub pinned: bool,
    /// Its sound is off.
    pub muted: bool,
    /// The tab group it is in (tab groups arrive later).
    pub group: Option<u32>,
    /// The tab whose page opened this one with a target (`window.open`, or
    /// a link with `target` and no `noopener`): WebKit runs both pages in one
    /// web process, so ending this tab's process ends that one's page too.
    pub shares_process_with: Option<TabId>,
}

/// A tab that was closed, as [`Tabs::reopen`] brings it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedTab {
    /// Where it was in the strip.
    pub index: usize,
    /// What it showed, with its back list and flags.
    pub page: TabPage,
}

/// The tabs of one window, in strip order.
#[derive(Debug, Default)]
pub struct Tabs {
    window: WindowId,
    list: Vec<TabState>,
    pages: HashMap<TabId, TabPage>,
    /// Newest first, at most [`CLOSED_KEPT`].
    closed: VecDeque<ClosedTab>,
    now_ms: u64,
}

impl Tabs {
    /// The first window's tabs.
    pub fn new() -> Tabs {
        Tabs::default()
    }

    /// A given window's tabs.
    pub fn for_window(window: WindowId) -> Tabs {
        Tabs {
            window,
            ..Tabs::default()
        }
    }

    /// The window these tabs are in.
    pub fn window(&self) -> WindowId {
        self.window
    }

    /// A saved window's tabs, the saved front tab in front. Only the front
    /// tab is awake: the others load when they are first shown.
    pub fn restore(saved: &SavedWindow) -> Tabs {
        let mut tabs = Tabs::for_window(WindowId(saved.id.max(1)));
        for t in &saved.tabs {
            let id = tabs.open(&t.url, None);
            let page = tabs.pages.get_mut(&id).expect("just opened");
            page.title = t.title.clone();
            page.scroll = t.scroll;
            page.pinned = t.pinned;
            page.muted = t.muted;
            page.group = t.group;
        }
        let front = tabs.list.get(saved.front).map(|s| s.id);
        if let Some(front) = front {
            tabs.switch(front);
        }
        for s in &mut tabs.list {
            s.awake = s.front;
        }
        tabs
    }

    /// The browser's clock, in milliseconds, for `last_shown_ms`.
    pub fn set_now(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
    }

    /// Opens a tab after `after` (or at the end), showing `url`. The first
    /// tab of a window is its front tab; any other is opened behind, and the
    /// caller switches to it when it should show.
    pub fn open(&mut self, url: &str, after: Option<TabId>) -> TabId {
        let id = next_tab_id();
        let at = after
            .and_then(|a| self.index_of(a))
            .map_or(self.list.len(), |i| i + 1);
        let first = self.list.is_empty();
        self.list.insert(
            at,
            TabState {
                id,
                awake: true,
                front: first,
                last_shown_ms: self.now_ms,
                playing: false,
                assistant: false,
                asks_before_close: false,
                capturing: false,
                uploading: false,
                typed: false,
                pinned: false,
                paired: false,
            },
        );
        self.pages.insert(
            id,
            TabPage {
                url: url.to_string(),
                ..TabPage::default()
            },
        );
        id
    }

    /// Opens the tab a page opened with a target, right after its opener's
    /// tab, marked as sharing the opener's web process.
    pub fn open_related(&mut self, url: &str, opener: TabId) -> TabId {
        let id = self.open(url, Some(opener));
        if self.index_of(opener).is_some()
            && let Some(p) = self.pages.get_mut(&id)
        {
            p.shares_process_with = Some(opener);
        }
        id
    }

    /// Every tab's state for tab sleep (Task 45f): `pinned` and `paired`
    /// filled from the tabs' own records ([`Tabs::pinned`] and
    /// [`Tabs::shares_process`]), so a pinned tab and a tab paired with its
    /// popup (a payment or a sign-in) stay awake.
    pub fn states(&self) -> Vec<TabState> {
        self.list
            .iter()
            .map(|s| TabState {
                pinned: self.pinned(s.id),
                paired: self.shares_process(s.id),
                ..s.clone()
            })
            .collect()
    }

    /// The person pinned the tab. Tab sleep (Task 45f) skips pinned tabs.
    pub fn pinned(&self, id: TabId) -> bool {
        self.pages.get(&id).is_some_and(|p| p.pinned)
    }

    /// The tab's web process also runs another open tab's page (it opened
    /// it, or was opened by it), so tab sleep must not end that process.
    pub fn shares_process(&self, id: TabId) -> bool {
        let open = |t: TabId| self.index_of(t).is_some();
        if !open(id) {
            return false;
        }
        let opener = self.pages.get(&id).and_then(|p| p.shares_process_with);
        opener.is_some_and(open)
            || self
                .pages
                .iter()
                .any(|(other, p)| *other != id && p.shares_process_with == Some(id) && open(*other))
    }

    /// Closes a tab. If it was in front, the tab to its right comes to the
    /// front (or to its left, for the last tab). A tab that showed a page can
    /// be reopened.
    pub fn close(&mut self, id: TabId) -> Option<ClosedTab> {
        let at = self.index_of(id)?;
        let state = self.list.remove(at);
        let page = self.pages.remove(&id).unwrap_or_default();
        let closed = ClosedTab { index: at, page };
        if !closed.page.url.is_empty() {
            self.closed.push_front(closed.clone());
            self.closed.truncate(CLOSED_KEPT);
        }
        if state.front && !self.list.is_empty() {
            let next = self.list[at.min(self.list.len() - 1)].id;
            self.switch(next);
        }
        Some(closed)
    }

    /// Brings the last closed tab back where it was, with its back list, and
    /// puts it in front.
    pub fn reopen(&mut self) -> Option<TabId> {
        let c = self.closed.pop_front()?;
        let after = c
            .index
            .checked_sub(1)
            .and_then(|i| self.list.get(i))
            .map(|s| s.id);
        let id = if c.index == 0 {
            let id = self.open(&c.page.url, None);
            self.move_to(id, 0);
            id
        } else {
            self.open(&c.page.url, after)
        };
        // A fresh view: it shares no process with the tab that opened it.
        self.pages.insert(
            id,
            TabPage {
                shares_process_with: None,
                ..c.page
            },
        );
        self.switch(id);
        Some(id)
    }

    /// Puts a tab in front. An id that names no tab changes nothing.
    pub fn switch(&mut self, id: TabId) {
        if self.index_of(id).is_none() {
            return;
        }
        let now = self.now_ms;
        for s in &mut self.list {
            if s.front || s.id == id {
                // Shown until now, or from now.
                s.last_shown_ms = now;
            }
            s.front = s.id == id;
            if s.front {
                s.awake = true;
            }
        }
    }

    /// Moves a tab to `to` in the strip (past the end means last).
    pub fn move_to(&mut self, id: TabId, to: usize) {
        if let Some(at) = self.index_of(id) {
            let s = self.list.remove(at);
            let to = to.min(self.list.len());
            self.list.insert(to, s);
        }
    }

    /// The front tab, or `TabId(0)` when the window has none.
    pub fn front(&self) -> TabId {
        self.list
            .iter()
            .find(|s| s.front)
            .map_or(TabId(0), |s| s.id)
    }

    /// The tabs in strip order.
    pub fn list(&self) -> &[TabState] {
        &self.list
    }

    /// Where a tab is in the strip.
    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|s| s.id == id)
    }

    /// A tab's flags, to change (sound, asking before close, sleep).
    pub fn state_mut(&mut self, id: TabId) -> Option<&mut TabState> {
        self.list.iter_mut().find(|s| s.id == id)
    }

    /// What a tab shows.
    pub fn page(&self, id: TabId) -> Option<&TabPage> {
        self.pages.get(&id)
    }

    /// A tab moved to another page or its title changed.
    pub fn set_page(&mut self, id: TabId, url: &str, title: &str) {
        if let Some(p) = self.pages.get_mut(&id) {
            p.url = url.to_string();
            p.title = title.to_string();
        }
    }

    /// A tab's page record, to change its flags (pinned, muted, group).
    pub fn page_mut(&mut self, id: TabId) -> Option<&mut TabPage> {
        self.pages.get_mut(&id)
    }

    /// How far down a tab's page is scrolled.
    pub fn set_scroll(&mut self, id: TabId, scroll: u32) {
        if let Some(p) = self.pages.get_mut(&id) {
            p.scroll = scroll;
        }
    }

    /// A tab's back and forward list (`WebView::session_state`, serialized).
    pub fn set_back_list(&mut self, id: TabId, state: Vec<u8>) {
        if let Some(p) = self.pages.get_mut(&id) {
            p.state = state;
        }
    }

    /// Clearing history: closed tabs are forgotten and every open tab loses
    /// its back and forward list (it keeps the page it shows).
    pub fn forget_history(&mut self) {
        self.closed.clear();
        for p in self.pages.values_mut() {
            p.state.clear();
        }
    }

    /// The window's tabs as the session file keeps them.
    pub fn saved(&self) -> SavedWindow {
        SavedWindow {
            id: self.window.0,
            tabs: self
                .list
                .iter()
                .map(|s| {
                    let p = self.pages.get(&s.id).cloned().unwrap_or_default();
                    SavedTab {
                        // Only web pages are kept; anything else comes back blank.
                        url: if is_web(&p.url) { p.url } else { String::new() },
                        title: p.title,
                        scroll: p.scroll,
                        pinned: p.pinned,
                        muted: p.muted,
                        group: p.group,
                    }
                })
                .collect(),
            front: self.list.iter().position(|s| s.front).unwrap_or(0),
        }
    }
}
