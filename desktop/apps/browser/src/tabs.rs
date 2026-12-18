//! The window's tabs: one WebKit view per tab, kept in step with
//! `pikko_browser_core::tabs::Tabs`, the browser's own record.
//!
//! - Every tab change and every page a tab commits saves the session file
//!   (shortly after, once for a burst), so a crash loses at most a moment.
//! - A link with a target (WebKit's `create` signal) opens a tab after its
//!   opener's tab, never a new window.
//! - History records each page a tab finishes loading (not one that
//!   failed); suggestions read it and the bookmarks, and nothing else.
//! - The session file keeps each tab's address, title and scroll, never
//!   WebKit's saved state; a restored tab loads its address with a GET.
//! - A load that would send a form again (a reload or a step back to a page
//!   a form made) waits for the person's answer (`browser_resend`). A
//!   reopened tab loads its address with a GET.
//! - A load that failed after a newer one began never shows its error page
//!   over the newer page.
//! - A page that asks before it is closed (`beforeunload`) is noted, and the
//!   restart after an update first asks every page ([`PageTabs::close_check`]).
//!
//! Where the front tab's view is shown is the window's business
//! ([`PageHost`]): Task 45b's page area, or the plain stack of the stand-in
//! window until then.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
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
use serde_json::{Value, json};
use webkit6::prelude::*;
use webkit6::{
    LoadEvent, NavigationPolicyDecision, NavigationType, PolicyDecision, PolicyDecisionType,
    ScriptDialogType, WebView,
};

use crate::views::{PageViews, Profile};

/// How long after a change the session file is written.
const SAVE_DELAY: Duration = Duration::from_millis(250);
/// The script world our own small scripts (scroll) run in: never the page's.
const SESSION_WORLD: &str = "plutos-session";
/// How long the restart after an update waits for every page to answer.
const AUTO_CLOSE_CHECK: Duration = Duration::from_secs(3);
/// How long a restart the person asked for waits (a page may ask them).
const ASKED_CLOSE_CHECK: Duration = Duration::from_secs(120);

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
    /// Another event for the chrome (`browser_resend`).
    fn event(&self, name: &str, data: Value);
}

/// Asking every page whether it may close, before a restart.
struct CloseCheck {
    waiting: HashSet<TabId>,
    /// The browser asks by itself (after an update): a page that asks is
    /// answered "stay" and the restart waits. Otherwise the person asked,
    /// and WebKit asks them about such a page.
    auto: bool,
    blocked: bool,
    done: Option<Box<dyn FnOnce(bool)>>,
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
    /// The address each tab was last asked to load (by us or by the page).
    requested: RefCell<HashMap<TabId, String>>,
    /// Tabs whose last load failed (kept out of history).
    failed: RefCell<HashSet<TabId>>,
    /// Scroll to put back once a restored page has loaded.
    pending_scroll: RefCell<HashMap<TabId, u32>>,
    /// A load that would send a form again, waiting for the person.
    resend: RefCell<Option<(TabId, PolicyDecision)>>,
    close_check: RefCell<Option<CloseCheck>>,
    close_check_round: Cell<u32>,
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
            requested: RefCell::new(HashMap::new()),
            failed: RefCell::new(HashSet::new()),
            pending_scroll: RefCell::new(HashMap::new()),
            resend: RefCell::new(None),
            close_check: RefCell::new(None),
            close_check_round: Cell::new(0),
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
            if s.front {
                self.load_restored(s.id, &view, &page.url, page.scroll);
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
            self.load(id, &view, url);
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
            let page = self.tabs.borrow().page(id).cloned().unwrap_or_default();
            self.load_restored(id, &view, &page.url, page.scroll);
        }
        self.host.show(&view);
        self.changed();
    }

    /// Closes a tab; it can be reopened with its back list. The last tab's
    /// close leaves a new empty tab.
    pub fn close(self: &Rc<Self>, id: TabId) {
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

    /// Brings back the last closed tab, where it was, on its address.
    pub fn reopen(self: &Rc<Self>) -> Option<TabId> {
        let id = self.tabs.borrow_mut().reopen()?;
        let page = self.tabs.borrow().page(id).cloned().unwrap_or_default();
        let view = self.views.create();
        self.attach(id, &view);
        // Its address, loaded with a GET. Its back list is not given back:
        // an item in it may be a page a form made, and WebKit can send that
        // form again without asking when the item is loaded.
        self.load_restored(id, &view, &page.url, page.scroll);
        self.host.show(&view);
        self.changed();
        Some(id)
    }

    /// Loads an address in a tab (a GET).
    fn load(&self, id: TabId, view: &WebView, url: &str) {
        self.requested.borrow_mut().insert(id, url.to_string());
        self.failed.borrow_mut().remove(&id);
        view.load_uri(url);
    }

    /// Loads a restored tab's address (a GET, web pages only) and puts its
    /// scroll back once it has loaded.
    fn load_restored(&self, id: TabId, view: &WebView, url: &str, scroll: u32) {
        if !is_web(url) {
            return;
        }
        if scroll > 0 {
            self.pending_scroll.borrow_mut().insert(id, scroll);
        }
        self.load(id, view, url);
    }

    /// The person's answer to "Send the form again?".
    pub fn resend(&self, send: bool) {
        let waiting = self.resend.borrow_mut().take();
        if let Some((_, decision)) = waiting {
            if send {
                decision.use_();
            } else {
                decision.ignore();
            }
        }
        self.host.changed();
    }

    /// Sends the chrome an event.
    pub fn tell_chrome(&self, name: &str, data: Value) {
        self.host.event(name, data);
    }

    /// The tab whose load waits for "Send the form again?" (0 for none).
    pub fn pending_resend(&self) -> u32 {
        self.resend.borrow().as_ref().map_or(0, |(id, _)| id.0)
    }

    /// Asks every awake page whether it may close (`try_close`), then calls
    /// `done(true)` if all may. With `auto` (the restart after an update)
    /// a page that asks before closing is answered "stay" and `done(false)`
    /// follows; otherwise WebKit asks the person about it. Nothing is
    /// closed either way.
    pub fn close_check(self: &Rc<Self>, auto: bool, done: impl FnOnce(bool) + 'static) {
        if self.close_check.borrow().is_some() {
            return;
        }
        let ids: Vec<TabId> = self
            .tabs
            .borrow()
            .list()
            .iter()
            .filter(|s| s.awake)
            .map(|s| s.id)
            .filter(|id| {
                self.view(*id)
                    .and_then(|v| v.uri())
                    .is_some_and(|u| !u.is_empty())
            })
            .collect();
        let round = self.close_check_round.get().wrapping_add(1);
        self.close_check_round.set(round);
        *self.close_check.borrow_mut() = Some(CloseCheck {
            waiting: ids.iter().copied().collect(),
            auto,
            blocked: false,
            done: Some(Box::new(done)),
        });
        for id in ids {
            if let Some(v) = self.view(id) {
                v.try_close();
            }
        }
        self.close_check_step();
        let weak = Rc::downgrade(self);
        let wait = if auto {
            AUTO_CLOSE_CHECK
        } else {
            ASKED_CLOSE_CHECK
        };
        glib::timeout_add_local_once(wait, move || {
            if let Some(t) = weak.upgrade()
                && t.close_check_round.get() == round
            {
                t.close_check_finish(false);
            }
        });
    }

    fn close_check_step(&self) {
        let all_answered = self
            .close_check
            .borrow()
            .as_ref()
            .is_some_and(|c| c.waiting.is_empty());
        if all_answered {
            self.close_check_finish(true);
        }
    }

    fn close_check_finish(&self, answered: bool) {
        let check = self.close_check.borrow_mut().take();
        if let Some(mut c) = check
            && let Some(done) = c.done.take()
        {
            done(answered && !c.blocked);
        }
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
        self.load(front, &view, &url);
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
            if id == front {
                self.load_restored(id, &view, &url, 0);
                self.host.show(&view);
            } else if let Some(s) = self.tabs.borrow_mut().state_mut(id) {
                // Loads when it is next shown.
                s.awake = false;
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

    /// Writes the session file now: addresses, titles and scroll. The scroll
    /// of each awake page is read for the next save (in our own script
    /// world, never the page's).
    pub fn save_now(self: &Rc<Self>) {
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
            let Some(view) = self.view(id) else { continue };
            let weak = Rc::downgrade(self);
            view.evaluate_javascript(
                "Math.max(0, Math.round(window.scrollY))",
                Some(SESSION_WORLD),
                None,
                None::<&gtk4::gio::Cancellable>,
                move |r| {
                    if let (Some(t), Ok(v)) = (weak.upgrade(), r) {
                        let y = v.to_int32().clamp(0, i32::MAX) as u32;
                        t.tabs.borrow_mut().set_scroll(id, y);
                    }
                },
            );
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
            match event {
                LoadEvent::Started => {
                    // A load the page began (a link, a form) is the newest too.
                    if let Some(uri) = v.uri() {
                        t.requested.borrow_mut().insert(id, uri.to_string());
                    }
                    t.failed.borrow_mut().remove(&id);
                }
                LoadEvent::Redirected => {
                    // The load now goes to its redirect's target.
                    if let Some(uri) = v.uri() {
                        t.requested.borrow_mut().insert(id, uri.to_string());
                    }
                }
                LoadEvent::Committed => {
                    // A new page: whether it asks before closing is not known yet.
                    if let Some(s) = t.tabs.borrow_mut().state_mut(id) {
                        s.asks_before_close = false;
                    }
                }
                LoadEvent::Finished => {
                    let failed = t.failed.borrow().contains(&id);
                    if !failed && let (Some(h), Some(url)) = (&t.history, v.uri()) {
                        let title = v.title().map(|s| s.to_string()).unwrap_or_default();
                        if let Err(e) = h.visit(&url, &title, unix_ms()) {
                            eprintln!("pikko-browser: history: {e}");
                        }
                    }
                    let scroll = t.pending_scroll.borrow_mut().remove(&id);
                    if let Some(y) = scroll
                        && !failed
                    {
                        v.evaluate_javascript(
                            &format!("window.scrollTo(0, {y})"),
                            Some(SESSION_WORLD),
                            None,
                            None::<&gtk4::gio::Cancellable>,
                            |_| {},
                        );
                    }
                }
                _ => {}
            }
            if matches!(event, LoadEvent::Committed | LoadEvent::Finished) {
                t.changed();
            }
        });

        // A load that failed after a newer one began (the person typed an
        // address while a restored page was still failing) never puts
        // WebKit's error page over the newer page.
        let w = weak.clone();
        view.connect_load_failed(move |_, _, failing_uri, _| {
            let Some(t) = w.upgrade() else { return false };
            let replaced = t
                .requested
                .borrow()
                .get(&id)
                .is_some_and(|wanted| wanted != failing_uri);
            // Only the tab's current load counts as failed: a late failure
            // of a replaced one says nothing about the page now loading.
            if !replaced {
                t.failed.borrow_mut().insert(id);
            }
            // True: handled, no error page for a load that was replaced.
            replaced
        });

        // Sending a form again (a reload or a step back to a page a form
        // made) waits for the person: "Send the form again?".
        let w = weak.clone();
        view.connect_decide_policy(move |_, decision, kind| {
            if kind != PolicyDecisionType::NavigationAction {
                return false;
            }
            let Some(action) = decision
                .downcast_ref::<NavigationPolicyDecision>()
                .and_then(|d| d.navigation_action())
            else {
                return false;
            };
            // WebKit tags some replays of a form as a reload or a step back,
            // not as FormResubmitted: hold those too when they would POST.
            let posts = action
                .request()
                .and_then(|r| r.http_method())
                .is_some_and(|m| m.eq_ignore_ascii_case("POST"));
            let resend = match action.navigation_type() {
                NavigationType::FormResubmitted => true,
                NavigationType::Reload | NavigationType::BackForward => posts,
                _ => false,
            };
            if !resend {
                return false;
            }
            let Some(t) = w.upgrade() else {
                decision.ignore();
                return true;
            };
            let site = action
                .request()
                .and_then(|r| r.uri())
                .map(|u| host_of(&u))
                .unwrap_or_default();
            let older = t.resend.borrow_mut().replace((id, decision.clone()));
            if let Some((_, older)) = older {
                older.ignore();
            }
            t.host
                .event("browser_resend", json!({ "tab": id.0, "site": site }));
            t.host.changed();
            true
        });

        // A page that asks before it is closed.
        let w = weak.clone();
        view.connect_script_dialog(move |_, dialog| {
            if dialog.dialog_type() != ScriptDialogType::BeforeUnloadConfirm {
                return false;
            }
            let Some(t) = w.upgrade() else { return false };
            if let Some(s) = t.tabs.borrow_mut().state_mut(id) {
                s.asks_before_close = true;
            }
            t.host.changed();
            let auto = {
                let mut check = t.close_check.borrow_mut();
                match check.as_mut() {
                    Some(c) if c.auto => {
                        c.blocked = true;
                        c.waiting.remove(&id);
                        true
                    }
                    _ => false,
                }
            };
            if auto {
                // The browser asked by itself: the page stays, and so does
                // what the person typed.
                dialog.confirm_set_confirmed(false);
                t.close_check_step();
                return true;
            }
            false
        });

        let w = weak.clone();
        view.connect_is_playing_audio_notify(move |v| {
            if let Some(t) = w.upgrade()
                && let Some(s) = t.tabs.borrow_mut().state_mut(id)
            {
                s.playing = v.is_playing_audio();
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
            let new = t.tabs.borrow_mut().open_related(&url, id);
            t.attach(new, &child);
            t.switch(new);
            Some(child.upcast())
        });

        // The page may close: during a close check that is its answer;
        // otherwise the page closed itself (window.close()).
        let w = weak;
        view.connect_close(move |_| {
            let Some(t) = w.upgrade() else { return };
            let checking = {
                let mut check = t.close_check.borrow_mut();
                // Only a page the check is waiting on answers it; any other
                // close is the page's own (window.close()).
                check.as_mut().is_some_and(|c| c.waiting.remove(&id))
            };
            if checking {
                t.close_check_step();
            } else {
                t.close(id);
            }
        });
    }
}

/// Secure only for https with a good certificate; anything else is not.
fn security(url: &str, view: Option<&WebView>) -> Security {
    if !url.starts_with("https://") {
        return Security::NotSecure;
    }
    match view.and_then(|v| v.tls_info()) {
        Some((_, flags)) if !flags.is_empty() => Security::Error,
        _ => Security::Secure,
    }
}

/// An address's host, for a question to the person.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit_once('@').map_or(host, |(_, h)| h).to_string()
}

fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}
