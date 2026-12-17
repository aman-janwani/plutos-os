//! The tab list of one window: order, the front tab, closing and reopening.
//!
//! The list is the browser's own record; the web views follow it. Each tab
//! keeps its address, title and back list (`WebView::session_state`,
//! serialized) so a closed tab, a crash or a restart brings it back whole.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::session::{SavedSession, SavedTab};

/// How many closed tabs [`Tabs::reopen`] can bring back.
pub const CLOSED_KEPT: usize = 10;

/// A tab, for as long as it is open. A reopened tab gets a new id. Ids start
/// at 1, so `TabId(0)` never names a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TabId(pub u32);

/// What the rest of the browser needs to know about a tab: which is in
/// front, and what keeps it awake (tab sleep, Task 45f) or stops a restart
/// after an update ([`crate::update::may_restart`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabState {
    pub id: TabId,
    /// It has a live web view (a restored tab is asleep until it is shown).
    pub awake: bool,
    pub front: bool,
    /// When it was last shown (or opened), in the browser's milliseconds.
    pub last_shown_ms: u64,
    /// It plays sound.
    pub playing: bool,
    /// The assistant works in it (Task 45g sets this).
    pub assistant: bool,
    /// Its page asks before it is closed (`try_close` was answered no).
    pub asks_before_close: bool,
}

/// What a tab shows and how it got there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TabPage {
    /// The address, or empty for a new tab that shows nothing yet.
    pub url: String,
    pub title: String,
    /// The back and forward list: `WebView::session_state`, serialized.
    pub state: Vec<u8>,
}

/// A tab that was closed, as [`Tabs::reopen`] brings it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedTab {
    /// Where it was in the strip.
    pub index: usize,
    pub url: String,
    pub title: String,
    pub state: Vec<u8>,
}

/// The tabs of one window, in strip order.
#[derive(Debug, Default)]
pub struct Tabs {
    list: Vec<TabState>,
    pages: HashMap<TabId, TabPage>,
    /// Newest first, at most [`CLOSED_KEPT`].
    closed: VecDeque<ClosedTab>,
    last_id: u32,
    now_ms: u64,
}

impl Tabs {
    pub fn new() -> Tabs {
        Tabs::default()
    }

    /// The tabs of a saved session, the saved front tab in front. Only the
    /// front tab is awake: the others load when they are first shown.
    pub fn restore(saved: &SavedSession) -> Tabs {
        let mut tabs = Tabs::new();
        for t in &saved.tabs {
            let id = tabs.open(&t.url, None);
            let page = tabs.pages.get_mut(&id).expect("just opened");
            page.title = t.title.clone();
            page.state = t.state.clone();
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
        self.last_id += 1;
        let id = TabId(self.last_id);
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
            },
        );
        self.pages.insert(id, TabPage { url: url.to_string(), ..TabPage::default() });
        id
    }

    /// Closes a tab. If it was in front, the tab to its right comes to the
    /// front (or to its left, for the last tab). A tab that showed a page can
    /// be reopened.
    pub fn close(&mut self, id: TabId) -> Option<ClosedTab> {
        let at = self.index_of(id)?;
        let state = self.list.remove(at);
        let page = self.pages.remove(&id).unwrap_or_default();
        let closed = ClosedTab { index: at, url: page.url, title: page.title, state: page.state };
        if !closed.url.is_empty() {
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
        let after = c.index.checked_sub(1).and_then(|i| self.list.get(i)).map(|s| s.id);
        let id = if c.index == 0 {
            let id = self.open(&c.url, None);
            self.move_to(id, 0);
            id
        } else {
            self.open(&c.url, after)
        };
        let page = self.pages.get_mut(&id).expect("just opened");
        page.title = c.title;
        page.state = c.state;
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
        self.list.iter().find(|s| s.front).map_or(TabId(0), |s| s.id)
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
    pub fn saved(&self) -> SavedSession {
        SavedSession {
            tabs: self
                .list
                .iter()
                .map(|s| {
                    let p = self.pages.get(&s.id).cloned().unwrap_or_default();
                    SavedTab { url: p.url, title: p.title, state: p.state }
                })
                .collect(),
            front: self.list.iter().position(|s| s.front).unwrap_or(0),
        }
    }
}
