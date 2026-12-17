//! The window's tabs: one WebKit view per tab, kept in step with
//! `pikko_browser_core::tabs::Tabs`, the browser's own record.
//!
//! - Every tab change and every page a tab commits saves the session file
//!   (shortly after, once for a burst), so a crash loses at most a moment.
//! - A link with a target (WebKit's `create` signal) opens a tab after its
//!   opener's tab, never a new window.
//! - History records each page a tab finishes loading; suggestions read it
//!   and the bookmarks, and nothing else.
//!
//! Where the front tab's view is shown is the window's business
//! ([`PageHost`]): Task 45b's page area, or the plain stack of the stand-in
//! window until then.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk4::glib;
use pikko_app_bridge::{BrowserFirstRun, BrowserState, EngineView, Security, Suggestion, TabView};
use pikko_browser_core::bookmarks::Bookmarks;
use pikko_browser_core::history::History;
use pikko_browser_core::omnibox::{self, Input, Omnibox};
use pikko_browser_core::search::{self, ENGINES, read_choice, search_url, write_choice};
use pikko_browser_core::session::{SavedSession, SessionFile};
use pikko_browser_core::tabs::{TabId, TabState, Tabs};
use webkit6::prelude::*;
use webkit6::{LoadEvent, WebView};

use crate::restore::{restore_view, session_bytes, show_restored};
use crate::views::{PageViews, Profile};

/// How long after a change the session file is written.
const SAVE_DELAY: Duration = Duration::from_millis(250);

/// Where the window shows the tabs' views, and how it hears of changes.
pub trait PageHost {
    /// A tab's view exists (it is not shown yet).
    fn add(&self, view: &WebView);
    /// A tab's view is gone.
    fn remove(&self, view: &WebView);
    /// This view is the front tab's now.
    fn show(&self, view: &WebView);
    /// Something the chrome shows changed (`browser_state`).
    fn changed(&self);
}

pub struct PageTabs {
    views: PageViews,
    host: Rc<dyn PageHost>,
    tabs: RefCell<Tabs>,
    pages: RefCell<HashMap<TabId, WebView>>,
    history: Option<History>,
    bookmarks: Option<Bookmarks>,
    session_path: PathBuf,
    engine_path: PathBuf,
    started: Instant,
    last_input: Cell<Instant>,
    save_queued: Cell<bool>,
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(i64::MAX as u128) as i64)
}

impl PageTabs {
    pub fn new(views: PageViews, profile: &Profile, host: Rc<dyn PageHost>) -> Rc<PageTabs> {
        let open = |name: &str| profile.data.join(name);
        let history = History::open(&open("history.sqlite"))
            .map_err(|e| eprintln!("pikko-browser: history is off: {e}"))
            .ok();
        let bookmarks = Bookmarks::open(&open("bookmarks.sqlite"))
            .map_err(|e| eprintln!("pikko-browser: bookmarks are off: {e}"))
            .ok();
        Rc::new(PageTabs {
            views,
            host,
            tabs: RefCell::new(Tabs::new()),
            pages: RefCell::new(HashMap::new()),
            history,
            bookmarks,
            session_path: open("session.json"),
            engine_path: open("search-engine"),
            started: Instant::now(),
            last_input: Cell::new(Instant::now()),
            save_queued: Cell::new(false),
        })
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    /// Brings back the last session's tabs, or opens one new tab.
    pub fn start(self: &Rc<Self>) {
        // One window for now; a session's other windows open with Task 45n's
        // second window.
        let Some(saved) =
            SessionFile::load(&self.session_path).and_then(|s| s.windows.into_iter().next())
        else {
            self.open_tab("", None, true);
            return;
        };
        let restored = Tabs::restore(&saved);
        let list: Vec<TabState> = restored.list().to_vec();
        let pages: Vec<_> = list
            .iter()
            .map(|s| restored.page(s.id).cloned().unwrap_or_default())
            .collect();
        *self.tabs.borrow_mut() = restored;
        self.tabs.borrow_mut().set_now(self.now_ms());
        for (s, page) in list.iter().zip(pages) {
            let view = self.views.create();
            self.attach(s.id, &view);
            restore_view(&view, &page.state, &page.url, s.front);
            if s.front {
                self.host.show(&view);
            }
        }
        self.host.changed();
    }

    /// Opens a tab after `after` (or at the end) showing `url` (nothing for
    /// an empty one), in front if `front`.
    pub fn open_tab(self: &Rc<Self>, url: &str, after: Option<TabId>, front: bool) -> TabId {
        let id = self.tabs.borrow_mut().open(url, after);
        let view = self.views.create();
        self.attach(id, &view);
        if !url.is_empty() {
            view.load_uri(url);
        }
        if front || self.tabs.borrow().front() == id {
            self.switch(id);
        }
        self.changed();
        id
    }

    /// Puts a tab in front; a restored tab loads now, the first time it shows.
    pub fn switch(self: &Rc<Self>, id: TabId) {
        let was_asleep = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.set_now(self.now_ms());
            let Some(i) = tabs.index_of(id) else { return };
            let asleep = !tabs.list()[i].awake;
            tabs.switch(id);
            asleep
        };
        let Some(view) = self.view(id) else { return };
        if was_asleep {
            let url = self
                .tabs
                .borrow()
                .page(id)
                .map(|p| p.url.clone())
                .unwrap_or_default();
            show_restored(&view, &url);
        }
        self.host.show(&view);
        self.changed();
    }

    /// Closes a tab; it can be reopened with its back list. The last tab's
    /// close leaves a new empty tab.
    pub fn close(self: &Rc<Self>, id: TabId) {
        self.capture(id);
        let closed = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.set_now(self.now_ms());
            tabs.close(id)
        };
        if closed.is_none() {
            return;
        }
        let removed = self.pages.borrow_mut().remove(&id);
        if let Some(view) = removed {
            self.host.remove(&view);
        }
        let front = self.tabs.borrow().front();
        if front == TabId(0) {
            self.open_tab("", None, true);
        } else {
            self.switch(front);
        }
        self.changed();
    }

    /// Brings back the last closed tab, where it was, with its back list.
    pub fn reopen(self: &Rc<Self>) -> Option<TabId> {
        let id = self.tabs.borrow_mut().reopen()?;
        let page = self.tabs.borrow().page(id).cloned().unwrap_or_default();
        let view = self.views.create();
        self.attach(id, &view);
        restore_view(&view, &page.state, &page.url, true);
        self.host.show(&view);
        self.changed();
        Some(id)
    }

    pub fn move_to(self: &Rc<Self>, id: TabId, to: usize) {
        self.tabs.borrow_mut().move_to(id, to);
        self.changed();
    }

    /// Opens what was typed in the front tab: an address, or a search with
    /// the chosen engine.
    pub fn navigate(self: &Rc<Self>, input: &str) -> Result<(), String> {
        let url = match omnibox::classify(input) {
            Input::Address(url) => url,
            Input::Words(words) if words.is_empty() => return Ok(()),
            Input::Words(words) => search_url(self.engine(), &words),
        };
        let front = self.tabs.borrow().front();
        let view = self.view(front).ok_or("There's no tab to open it in.")?;
        view.load_uri(&url);
        Ok(())
    }

    /// Suggestions for the address bar: this computer's history and bookmarks.
    pub fn suggest(&self, text: &str) -> Vec<Suggestion> {
        let found = match (&self.history, &self.bookmarks) {
            (Some(h), Some(b)) => Omnibox::new(h, b).suggest(text),
            _ if text.trim().is_empty() => Vec::new(),
            _ => vec![omnibox::Suggestion::Search {
                words: text.trim().to_string(),
            }],
        };
        found
            .into_iter()
            .map(|s| match s {
                omnibox::Suggestion::Open { url, title } => Suggestion::Open { url, title },
                omnibox::Suggestion::Search { words } => Suggestion::Search { words },
            })
            .collect()
    }

    /// The engine chosen at first run, else the default.
    pub fn engine(&self) -> &'static search::SearchEngine {
        read_choice(&self.engine_path).unwrap_or_else(search::default_engine)
    }

    /// No engine was chosen yet: the chrome asks (`browser_first_run`).
    pub fn first_run(&self) -> Option<BrowserFirstRun> {
        read_choice(&self.engine_path)
            .is_none()
            .then(|| BrowserFirstRun {
                engines: ENGINES
                    .iter()
                    .map(|e| EngineView {
                        id: e.id.into(),
                        name: e.name.into(),
                    })
                    .collect(),
            })
    }

    pub fn choose_engine(&self, id: &str) -> Result<(), String> {
        write_choice(&self.engine_path, id)
            .map_err(|_| "That search engine isn't on the list.".to_string())
    }

    /// Clears history: the visits, closed tabs, and every tab's back list
    /// (each tab is given a fresh view on the page it shows).
    pub fn clear_history(self: &Rc<Self>) -> Result<(), String> {
        if let Some(h) = &self.history {
            h.clear()
                .map_err(|e| format!("History could not be cleared: {e}"))?;
        }
        self.tabs.borrow_mut().forget_history();
        let ids: Vec<TabId> = self.tabs.borrow().list().iter().map(|s| s.id).collect();
        let front = self.tabs.borrow().front();
        for id in ids {
            let url = self
                .tabs
                .borrow()
                .page(id)
                .map(|p| p.url.clone())
                .unwrap_or_default();
            let old = self.pages.borrow_mut().remove(&id);
            if let Some(old) = old {
                self.host.remove(&old);
            }
            let view = self.views.create();
            self.attach(id, &view);
            if id == front && !url.is_empty() {
                view.load_uri(&url);
                self.host.show(&view);
            }
        }
        self.save_now();
        self.host.changed();
        Ok(())
    }

    /// What the chrome shows.
    pub fn state(&self) -> BrowserState {
        let tabs = self.tabs.borrow();
        let pages = self.pages.borrow();
        BrowserState {
            tabs: tabs
                .list()
                .iter()
                .map(|s| {
                    let page = tabs.page(s.id).cloned().unwrap_or_default();
                    let view = pages.get(&s.id);
                    TabView {
                        id: s.id.0,
                        pinned: page.pinned,
                        muted: page.muted,
                        group: page.group,
                        security: security(&page.url, view),
                        title: page.title,
                        url: page.url,
                        loading: view.is_some_and(|v| v.is_loading()),
                        can_back: view.is_some_and(|v| v.can_go_back()),
                        can_forward: view.is_some_and(|v| v.can_go_forward()),
                    }
                })
                .collect(),
            window: tabs.window().0,
            front: tabs.front().0,
            refused: false,
        }
    }

    /// The tabs' flags, for the restart rule and tab sleep.
    pub fn states(&self) -> Vec<TabState> {
        self.tabs.borrow().list().to_vec()
    }

    pub fn front(&self) -> TabId {
        self.tabs.borrow().front()
    }

    pub fn view(&self, id: TabId) -> Option<WebView> {
        self.pages.borrow().get(&id).cloned()
    }

    /// The addresses in a tab's back list, oldest first.
    pub fn back_urls(&self, id: TabId) -> Vec<String> {
        let Some(list) = self.view(id).and_then(|v| v.back_forward_list()) else {
            return Vec::new();
        };
        let mut urls = Vec::new();
        let mut n = 1;
        while let Some(item) = list.nth_item(-n) {
            urls.push(item.uri().map(|u| u.to_string()).unwrap_or_default());
            n += 1;
        }
        urls.reverse();
        urls
    }

    /// The person used the browser (idle time starts again).
    pub fn note_input(&self) {
        self.last_input.set(Instant::now());
    }

    pub fn idle_ms(&self) -> u64 {
        self.last_input
            .get()
            .elapsed()
            .as_millis()
            .min(u64::MAX as u128) as u64
    }

    /// Writes the session file now.
    pub fn save_now(&self) {
        self.save_queued.set(false);
        let ids: Vec<TabId> = self
            .tabs
            .borrow()
            .list()
            .iter()
            .filter(|s| s.awake)
            .map(|s| s.id)
            .collect();
        for id in ids {
            self.capture(id);
        }
        let saved = SavedSession {
            windows: vec![self.tabs.borrow().saved()],
        };
        if let Err(e) = SessionFile::save(&self.session_path, &saved) {
            eprintln!("pikko-browser: the session file could not be written: {e}");
        }
    }

    /// Tells the chrome, and saves the session shortly.
    fn changed(self: &Rc<Self>) {
        self.host.changed();
        if !self.save_queued.replace(true) {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(SAVE_DELAY, move || {
                if let Some(t) = weak.upgrade() {
                    t.save_now();
                }
            });
        }
    }

    /// A tab's view's back list into the record (an awake view only: a
    /// restored one that never loaded keeps the saved list).
    fn capture(&self, id: TabId) {
        let awake = self
            .tabs
            .borrow()
            .list()
            .iter()
            .any(|s| s.id == id && s.awake);
        if !awake {
            return;
        }
        if let Some(view) = self.view(id) {
            self.tabs
                .borrow_mut()
                .set_back_list(id, session_bytes(&view));
        }
    }

    /// Keeps a tab's record in step with its view.
    fn attach(self: &Rc<Self>, id: TabId, view: &WebView) {
        self.pages.borrow_mut().insert(id, view.clone());
        self.host.add(view);
        let weak: Weak<PageTabs> = Rc::downgrade(self);

        let w = weak.clone();
        let page_changed = move |v: &WebView| {
            let Some(t) = w.upgrade() else { return };
            let url = v.uri().map(|u| u.to_string());
            let title = v.title().map(|u| u.to_string()).unwrap_or_default();
            {
                let mut tabs = t.tabs.borrow_mut();
                let old = tabs.page(id).cloned().unwrap_or_default();
                // A view that has not loaded yet has no address: keep the tab's.
                tabs.set_page(id, url.as_deref().unwrap_or(&old.url), &title);
            }
            t.changed();
        };
        view.connect_uri_notify(page_changed.clone());
        view.connect_title_notify(page_changed);

        let w = weak.clone();
        view.connect_is_loading_notify(move |_| {
            if let Some(t) = w.upgrade() {
                t.host.changed();
            }
        });

        let w = weak.clone();
        view.connect_load_changed(move |v, event| {
            let Some(t) = w.upgrade() else { return };
            if event == LoadEvent::Finished {
                if let (Some(h), Some(url)) = (&t.history, v.uri()) {
                    let title = v.title().map(|s| s.to_string()).unwrap_or_default();
                    if let Err(e) = h.visit(&url, &title, unix_ms()) {
                        eprintln!("pikko-browser: history: {e}");
                    }
                }
            }
            if matches!(event, LoadEvent::Committed | LoadEvent::Finished) {
                t.changed();
            }
        });

        let w = weak.clone();
        view.connect_is_playing_audio_notify(move |v| {
            if let Some(t) = w.upgrade() {
                if let Some(s) = t.tabs.borrow_mut().state_mut(id) {
                    s.playing = v.is_playing_audio();
                }
            }
        });

        // A link with a target, or window.open from a click: a tab after this
        // one, in front. Never a window.
        let w = weak.clone();
        view.connect_create(move |opener, action| {
            let t = w.upgrade()?;
            let url = action
                .request()
                .and_then(|r| r.uri())
                .map(|u| u.to_string())
                .unwrap_or_default();
            let child = t.views.create_related(opener);
            let new = t.tabs.borrow_mut().open(&url, Some(id));
            t.attach(new, &child);
            t.switch(new);
            Some(child.upcast())
        });

        // The page closed itself (window.close()).
        let w = weak;
        view.connect_close(move |_| {
            if let Some(t) = w.upgrade() {
                t.close(id);
            }
        });
    }
}

fn security(url: &str, view: Option<&WebView>) -> Security {
    if url.starts_with("http://") {
        return Security::NotSecure;
    }
    if url.starts_with("https://") {
        if let Some((_, flags)) = view.and_then(|v| v.tls_info()) {
            if !flags.is_empty() {
                return Security::Error;
            }
        }
    }
    Security::Secure
}
