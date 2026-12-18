//! The browser's window: the chrome (a Plutos web app, `pikko://app/browser/`)
//! fills it, and the front tab's page view sits over the chrome's page area.
//!
//! Until Task 45c there is one tab. The chrome's calls arrive through
//! [`crate::bridge`]; the browser tells the chrome what changed with one
//! event, `browser_state`.
//!
//! "No sandbox, no web pages", in two steps. First, before any web view
//! exists, the window runs `--doctor`'s check in a child process
//! ([`doctor::probe_in_child`]): when Ubuntu's user-namespace limit blocks
//! bubblewrap, WebKit aborts the whole process instead of running without
//! the sandbox, so only a child can find that out. If the child dies or says
//! anything but "on", the window is plain GTK with the refusal and no web
//! view at all. Then the window loads `about:blank` in a
//! check view of the pages' own context, session and settings, and probes
//! every web process below it as `--doctor` does ([`doctor::probe_all`]).
//! Until that says the sandbox is on, no page loads (an address typed
//! meanwhile waits); if it is off, the pages' context and session are let go,
//! no page view is ever made, and the chrome shows the refusal.

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::OsString;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use pikko_app_bridge::{
    AppCall, AppId, BrowserState, MAX_TITLE_CHARS, Reply, Security, TabView, browser_state_event,
};
use pikko_browser_core::{Origin, Profile, full_web_address};
use pikko_web_host::scheme::{self, Dynamic};
use pikko_web_host::view::{self, ShellViews, bridge_attach_raw};
use serde_json::{Value, json};
use webkit6::prelude::*;
use webkit6::{LoadEvent, WebView};

use crate::PageGate;
use crate::area::PageArea;
use crate::assets;
use crate::bridge::{
    self, CHECKING, Command, FULL_ADDRESS, NO_FIREFOX, NOT_UNDERSTOOD, OPEN_FIREFOX, REFUSED,
    REFUSED_WHY,
};
use crate::doctor;
use crate::errors::{LoadError, error_page};
use crate::views::PageViews;

const GONE: &str = "This window is closing.";
const TITLE: &str = "Plutos Browser";
/// The one tab's id until Task 45c brings tabs.
const FIRST_TAB: u32 = 1;
/// The world the test hooks count a page's controls in (never the page's own).
#[cfg(feature = "test-hooks")]
const TEST_WORLD: &str = "pikko-test";

/// A test hook's value: always `None` in a build without test hooks.
fn test_hook(name: &str) -> Option<OsString> {
    if cfg!(feature = "test-hooks") {
        std::env::var_os(name)
    } else {
        None
    }
}

/// How long the start-up check waits for its web process.
const CHECK_WAIT: Duration = Duration::from_secs(20);

/// Test hooks only: `PIKKO_BROWSER_TEST_SANDBOX=off` makes the window's own
/// check say the sandbox is off (the check itself still runs), without
/// breaking the sandbox.
fn sandbox_off_by_test_hook() -> bool {
    test_hook("PIKKO_BROWSER_TEST_SANDBOX").is_some_and(|v| v == "off")
}

/// Test hooks only: `PIKKO_BROWSER_TEST_CHECK_DELAY_MS` holds the window's
/// own check that long, so a test can type while it runs.
fn check_delay_by_test_hook() -> Duration {
    test_hook("PIKKO_BROWSER_TEST_CHECK_DELAY_MS")
        .and_then(|v| v.to_str()?.parse().ok())
        .map_or(Duration::ZERO, Duration::from_millis)
}

/// Where the page gate stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// The start-up check is running: nothing loads yet.
    Checking,
    Open,
    Refused,
}

/// One tab: its view and what the browser knows about what it shows.
struct Tab {
    id: u32,
    view: WebView,
    /// The address whose certificate failed, while its error page shows.
    failed: RefCell<Option<String>>,
    /// The load just started is the browser's own error page.
    alternate: Cell<bool>,
    /// Test hooks: the links, buttons and fields on the page, counted in a
    /// world of the test's own once it has loaded, with the document's own
    /// address (kept for the test's log).
    controls: RefCell<Option<(String, i32)>>,
    /// Counts the loads started, so a count from an older document (a failed
    /// load finishes on the old one) is dropped.
    loads: Cell<u64>,
    /// The address and lock of the page on screen, taken when it committed.
    /// A load that has not committed (a page sending the tab elsewhere, to a
    /// server that may never answer) never changes them.
    committed: RefCell<(String, Security)>,
    /// What the person typed, while its load has not committed: shown not
    /// secure until it does.
    typed: RefCell<Option<String>>,
    /// A load has started and has neither committed nor finished.
    provisional: Cell<bool>,
}

impl Tab {
    fn new(id: u32, view: WebView) -> Tab {
        Tab {
            id,
            view,
            failed: RefCell::new(None),
            alternate: Cell::new(false),
            controls: RefCell::new(None),
            loads: Cell::new(0),
            committed: RefCell::new((String::new(), Security::NotSecure)),
            typed: RefCell::new(None),
            provisional: Cell::new(false),
        }
    }
}

/// The browser's one window.
pub struct Browser {
    window: gtk4::ApplicationWindow,
    chrome: WebView,
    /// The chrome's context and session (pikko-web-host's), kept alive.
    _chrome_views: ShellViews,
    /// The pages' context and lasting session; `None` when pages are refused.
    pages: RefCell<Option<PageViews>>,
    gate: Cell<Gate>,
    /// What was typed in the address bar while the check ran.
    pending: RefCell<Option<String>>,
    area: PageArea,
    /// Made only once the check has said the sandbox is on.
    tab: OnceCell<Tab>,
    /// Check views made (test hooks report it).
    check_views: Cell<u32>,
    shown: Cell<bool>,
    emit_pending: Cell<bool>,
}

/// The browser application (`org.pikkoos.Browser`).
pub fn build() -> gtk4::Application {
    let app = gtk4::Application::builder()
        .application_id(AppId::Browser.app_id())
        .build();
    let browser: Rc<OnceCell<Rc<Browser>>> = Rc::new(OnceCell::new());

    let cell = browser.clone();
    app.connect_startup(move |app| {
        // Before any web view: the sandbox check in a child, which WebKit
        // may abort without taking this process with it.
        let report = doctor::probe_in_child();
        if PageGate::from(&report) == PageGate::Refuse {
            glib::g_warning!(
                "pikko-browser",
                "the web sandbox can't start, so no page will load: {report:?}"
            );
            plain_refusal(app);
            return;
        }
        let views = match ShellViews::new() {
            Ok(v) => v,
            // pikko-web-host has logged why (an inspector variable is set).
            Err(_) => std::process::exit(1),
        };
        let dynamic: Dynamic = Rc::new(|_| None);
        scheme::register_with_csp(views.context(), assets::ASSETS, dynamic, scheme::CSP);
        let _ = cell.set(Browser::new(app, views));
    });

    app.connect_activate(move |app| {
        match browser.get() {
            Some(b) if b.shown.get() => b.window.present(),
            Some(_) => {}
            // The plain refusal window.
            None => {
                if let Some(w) = app.windows().first() {
                    w.present();
                }
            }
        }
    });
    app
}

impl Browser {
    fn new(app: &gtk4::Application, mut views: ShellViews) -> Rc<Browser> {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title(TITLE)
            .decorated(false)
            .default_width(1200)
            .default_height(800)
            .build();
        let prefix = scheme::app_prefix("browser");
        let chrome = views.create_in(prefix.clone());
        chrome.set_hexpand(true);
        chrome.set_vexpand(true);
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&chrome));
        window.set_child(Some(&overlay));
        let area = PageArea::new(&overlay);

        let b = Rc::new(Browser {
            window,
            chrome,
            _chrome_views: views,
            pages: RefCell::new(None),
            gate: Cell::new(Gate::Checking),
            pending: RefCell::new(None),
            area,
            tab: OnceCell::new(),
            check_views: Cell::new(0),
            shown: Cell::new(false),
            emit_pending: Cell::new(false),
        });
        b.attach_chrome();
        b.keys();
        b.chrome.load_uri(&format!("{prefix}index.html"));
        b.check_sandbox();
        b
    }

    // ----- the sandbox check -----

    /// Loads `about:blank` in a check view of the pages' own context,
    /// session and settings, then probes every web process below the browser
    /// with `--doctor`'s check. Never the doctor's result: this process's own.
    fn check_sandbox(self: &Rc<Self>) {
        let pages = PageViews::new(&Profile::default_dirs());
        let view = pages.create();
        *self.pages.borrow_mut() = Some(pages);
        self.check_views.set(self.check_views.get() + 1);
        let finished = Rc::new(Cell::new(false));
        let f = finished.clone();
        view.connect_load_changed(move |_, event| {
            if event == LoadEvent::Finished {
                f.set(true);
            }
        });
        view.load_uri("about:blank");
        let earliest = Instant::now() + check_delay_by_test_hook();
        let deadline = earliest + CHECK_WAIT;
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(b) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if Instant::now() < earliest {
                return glib::ControlFlow::Continue;
            }
            let reports = doctor::probe_all(std::process::id(), Path::new("/proc"));
            // The chrome's web process and the check view's, both seen.
            let both = finished.get() && reports.len() >= 2;
            if !both && Instant::now() < deadline {
                return glib::ControlFlow::Continue;
            }
            let gate = if sandbox_off_by_test_hook() {
                PageGate::Refuse
            } else if both {
                PageGate::from_all(&reports)
            } else {
                PageGate::Refuse
            };
            view.terminate_web_process();
            b.checked(gate, &reports);
            glib::ControlFlow::Break
        });
    }

    /// The check is done: open the first tab, or let every page thing go.
    fn checked(self: &Rc<Self>, gate: PageGate, reports: &[doctor::SandboxReport]) {
        match gate {
            PageGate::Allow => {
                let Some(view) = self.pages.borrow().as_ref().map(PageViews::create) else {
                    return;
                };
                let _ = self.tab.set(Tab::new(FIRST_TAB, view));
                self.gate.set(Gate::Open);
                if let Some(tab) = self.tab.get() {
                    self.watch(&tab.view);
                }
                if let Some(input) = self.pending.borrow_mut().take() {
                    let _ = self.run(Command::Navigate(input));
                }
            }
            PageGate::Refuse => {
                glib::g_warning!(
                    "pikko-browser",
                    "the web sandbox is off, so no page will load: {reports:?}"
                );
                self.gate.set(Gate::Refused);
                self.pending.replace(None);
                self.pages.replace(None);
            }
        }
        self.changed();
    }

    // ----- the chrome -----

    fn attach_chrome(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        bridge_attach_raw(
            &self.chrome,
            Rc::new(move |raw| {
                let weak = weak.clone();
                async move {
                    match weak.upgrade() {
                        Some(b) => b.message(raw.as_deref()),
                        None => Reply::err(0, GONE.to_owned()),
                    }
                }
                .boxed_local()
            }),
        );
        let weak = Rc::downgrade(self);
        self.chrome.connect_load_changed(move |v, event| {
            if event == LoadEvent::Finished
                && let Some(b) = weak.upgrade()
            {
                // Shown only once the chrome has drawn: no white flash.
                if !b.shown.replace(true) {
                    b.window.present();
                }
                v.grab_focus();
            }
        });
    }

    fn message(self: &Rc<Self>, raw: Option<&str>) -> Reply {
        let (id, cmd) = match bridge::command(raw) {
            Ok(c) => c,
            Err(refused) => return refused,
        };
        match self.run(cmd) {
            Ok(v) => Reply::ok(id, v),
            Err(message) => Reply::err(id, message),
        }
    }

    fn run(self: &Rc<Self>, cmd: Command) -> Result<Value, String> {
        match cmd {
            Command::Ready => {
                let state = self.state();
                self.dump(&state);
                serde_json::to_value(state).map_err(|_| NOT_UNDERSTOOD.to_owned())
            }
            Command::Navigate(input) => {
                if self.gate.get() == Gate::Checking {
                    // Opened as soon as the check says the sandbox is on.
                    full_web_address(&input).ok_or_else(|| FULL_ADDRESS.to_owned())?;
                    self.pending.replace(Some(input));
                    return Ok(Value::Null);
                }
                let tab = self.page()?;
                let address = full_web_address(&input).ok_or_else(|| FULL_ADDRESS.to_owned())?;
                self.area.show(&tab.view);
                tab.typed.replace(Some(address.clone()));
                tab.view.load_uri(&address);
                tab.view.grab_focus();
                Ok(Value::Null)
            }
            Command::Back => {
                self.page()?.view.go_back();
                Ok(Value::Null)
            }
            Command::Forward => {
                self.page()?.view.go_forward();
                Ok(Value::Null)
            }
            Command::Reload => {
                self.page()?.view.reload();
                Ok(Value::Null)
            }
            Command::Stop => {
                self.page()?.view.stop_loading();
                Ok(Value::Null)
            }
            Command::PageArea(rect) => {
                if self.gate.get() != Gate::Refused {
                    self.area.set_rect(rect);
                    self.changed_later();
                }
                Ok(Value::Null)
            }
            // Only the refusal screen offers it (45j brings the menu item).
            Command::OpenFirefox if self.gate.get() == Gate::Refused => open_firefox(),
            Command::OpenFirefox => Err(NOT_UNDERSTOOD.to_owned()),
            Command::App(call) => self.app_call(call),
        }
    }

    /// The app frame's own calls.
    fn app_call(&self, call: AppCall) -> Result<Value, String> {
        match call {
            AppCall::AppReady => Ok(json!({ "state": null })),
            // The window's title follows the page (see `emit`), not the chrome.
            AppCall::AppSetTitle { .. } | AppCall::AppSaveState { .. } => Ok(Value::Null),
            AppCall::AppRequestClose => {
                let window = self.window.clone();
                glib::idle_add_local_once(move || window.close());
                Ok(Value::Null)
            }
            _ => Err(NOT_UNDERSTOOD.to_owned()),
        }
    }

    /// The front tab, or why there is none yet.
    fn page(&self) -> Result<&Tab, String> {
        self.tab.get().ok_or_else(|| match self.gate.get() {
            Gate::Refused => REFUSED.to_owned(),
            _ => CHECKING.to_owned(),
        })
    }

    /// The window's own keys, ahead of the chrome and the page: the address
    /// bar, back, forward and reload work wherever the focus is.
    fn keys(self: &Rc<Self>) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(b) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let mods = mods & gtk4::accelerator_get_default_mod_mask();
            let ctrl = mods == gdk::ModifierType::CONTROL_MASK;
            let alt = mods == gdk::ModifierType::ALT_MASK;
            let none = mods.is_empty();
            let cmd = match key {
                gdk::Key::l | gdk::Key::L if ctrl => None,
                gdk::Key::d | gdk::Key::D if alt => None,
                gdk::Key::F6 if none => None,
                gdk::Key::Left if alt => Some(Command::Back),
                gdk::Key::Right if alt => Some(Command::Forward),
                gdk::Key::r | gdk::Key::R if ctrl => Some(Command::Reload),
                gdk::Key::F5 if none => Some(Command::Reload),
                _ => return glib::Propagation::Proceed,
            };
            match cmd {
                Some(cmd) => {
                    let _ = b.run(cmd);
                }
                None => b.focus_address(),
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
    }

    fn focus_address(&self) {
        self.chrome.grab_focus();
        view::emit_json(&self.chrome, r#"{"event":"browser_focus_address"}"#);
    }

    // ----- the page -----

    fn watch(self: &Rc<Self>, page: &WebView) {
        let weak = Rc::downgrade(self);
        page.connect_load_changed(move |v, event| {
            let Some(b) = weak.upgrade() else { return };
            let Some(tab) = b.tab.get() else { return };
            if event == LoadEvent::Started {
                // A new load forgets the last error, unless it is the
                // browser's own error page for it.
                if !tab.alternate.replace(false) {
                    tab.failed.replace(None);
                }
                tab.controls.replace(None);
                tab.loads.set(tab.loads.get() + 1);
                tab.provisional.set(true);
                // A load other than the typed one (the page's own move)
                // replaces it: the typed address is not coming.
                let started = shown_uri(v);
                let mut typed = tab.typed.borrow_mut();
                if typed.as_deref().is_some_and(|t| t != started) {
                    *typed = None;
                }
            }
            if event == LoadEvent::Committed {
                // The page on screen changed: its own address and lock.
                let url = shown_uri(v);
                let lock = security(tab, &url);
                tab.committed.replace((url, lock));
                tab.typed.replace(None);
                tab.provisional.set(false);
            }
            if event == LoadEvent::Finished {
                // Finished without committing (stopped, or failed before any
                // page): what was typed is not on screen.
                tab.typed.replace(None);
                tab.provisional.set(false);
                b.count_controls(v);
            }
            b.changed();
        });
        let weak = Rc::downgrade(self);
        page.connect_insecure_content_detected(move |_, _| {
            if let Some(b) = weak.upgrade()
                && let Some(tab) = b.tab.get()
            {
                let mut committed = tab.committed.borrow_mut();
                if committed.1 == Security::Secure {
                    committed.1 = Security::NotSecure;
                }
                drop(committed);
                b.changed();
            }
        });
        let weak = Rc::downgrade(self);
        page.connect_load_failed_with_tls_errors(move |v, uri, _certificate, _errors| {
            if let Some(b) = weak.upgrade()
                && let Some(tab) = b.tab.get()
            {
                tab.failed.replace(Some(uri.to_owned()));
                tab.alternate.set(true);
                v.load_alternate_html(&error_page(LoadError::Tls, uri), uri, None);
                b.changed();
            }
            // Handled: the site never loads, and nothing offers to go on.
            true
        });
        // A load that fails before committing: the typed address goes, and
        // the committed page's shows again.
        let weak = Rc::downgrade(self);
        page.connect_load_failed(move |_, _, _, _| {
            if let Some(b) = weak.upgrade()
                && let Some(tab) = b.tab.get()
            {
                tab.typed.replace(None);
                b.changed();
            }
            false
        });
        // A same-page navigation (pushState, a hash, back or forward between
        // such entries) loads nothing: the address changes with no load in
        // progress. Taken only on the committed page's own site; the lock
        // stays as committed. Read after the signal settles, so a real load's
        // first address is never taken this way.
        // Back or forward between such entries marks the view as loading for
        // a moment with no load started, so the address is read again when
        // loading stops too.
        for property in ["uri", "is-loading"] {
            let weak = Rc::downgrade(self);
            page.connect_notify_local(Some(property), move |_, _| {
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(b) = weak.upgrade()
                        && let Some(tab) = b.tab.get()
                    {
                        b.same_page(tab);
                    }
                });
            });
        }
        for property in ["title", "uri", "is-loading"] {
            let weak = Rc::downgrade(self);
            page.connect_notify_local(Some(property), move |_, _| {
                if let Some(b) = weak.upgrade() {
                    b.changed();
                }
            });
        }
        let weak = Rc::downgrade(self);
        page.connect_web_process_terminated(move |_, _| {
            if let Some(b) = weak.upgrade() {
                b.changed();
            }
        });
    }

    /// The address after a same-page navigation, when no load is in progress
    /// and the site is the committed page's.
    fn same_page(self: &Rc<Self>, tab: &Tab) {
        if tab.provisional.get() || tab.view.is_loading() || tab.typed.borrow().is_some() {
            return;
        }
        let now = shown_uri(&tab.view);
        let mut committed = tab.committed.borrow_mut();
        let same_site = matches!(
            (Origin::from_url(&now), Origin::from_url(&committed.0)),
            (Some(a), Some(b)) if a == b
        );
        if same_site && committed.0 != now {
            committed.0 = now;
            drop(committed);
            self.changed();
        }
    }

    /// Test hooks only: counts the page's links, buttons and fields in a
    /// script world of the test's own (never the page's).
    #[cfg(feature = "test-hooks")]
    fn count_controls(self: &Rc<Self>, page: &WebView) {
        if test_hook("PIKKO_BROWSER_TEST_STATE").is_none() {
            return;
        }
        let weak = Rc::downgrade(self);
        let load = self.tab.get().map(|t| t.loads.get());
        page.evaluate_javascript(
            "JSON.stringify([location.href, document.querySelectorAll('a, button, input, select, textarea, form, [onclick], [role=button], [role=link]').length])",
            Some(TEST_WORLD),
            None,
            gio::Cancellable::NONE,
            move |result| {
                if let (Ok(v), Some(b)) = (result, weak.upgrade())
                    && let Some(tab) = b.tab.get()
                    && Some(tab.loads.get()) == load
                    && let Ok((href, n)) = serde_json::from_str::<(String, i32)>(&v.to_str())
                {
                    tab.controls.replace(Some((href, n)));
                    b.changed();
                }
            },
        );
    }

    #[cfg(not(feature = "test-hooks"))]
    fn count_controls(self: &Rc<Self>, _page: &WebView) {}

    // ----- the state -----

    fn state(&self) -> BrowserState {
        match self.tab.get() {
            None => BrowserState {
                tabs: Vec::new(),
                front: 0,
                refused: self.gate.get() == Gate::Refused,
            },
            Some(tab) => BrowserState {
                tabs: vec![tab_view(tab)],
                front: tab.id,
                refused: false,
            },
        }
    }

    /// Something about the page changed: one `browser_state` on the next
    /// turn of the main loop, however many signals came.
    fn changed(self: &Rc<Self>) {
        if self.emit_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(b) = weak.upgrade() {
                b.emit_pending.set(false);
                b.emit();
            }
        });
    }

    /// [`Browser::changed`] once the window has been laid out again.
    fn changed_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            if let Some(b) = weak.upgrade() {
                b.changed();
            }
        });
    }

    fn emit(&self) {
        let state = self.state();
        // The window's title names the site from the browser's own record of
        // the page on screen, never the page's words, so no page can dress
        // its window up as something else.
        let title = self
            .tab
            .get()
            .and_then(|t| Origin::from_url(&t.committed.borrow().0))
            .map_or_else(
                || TITLE.to_owned(),
                |o| {
                    let host: String = o.host().chars().take(MAX_TITLE_CHARS).collect();
                    format!("{host} – {TITLE}")
                },
            );
        self.window.set_title(Some(&title));
        view::emit_json(&self.chrome, &browser_state_event(&state));
        self.dump(&state);
    }

    /// Test hooks only: every state sent, with what a rig test needs, as one
    /// JSON line appended to `$PIKKO_BROWSER_TEST_STATE`.
    fn dump(&self, state: &BrowserState) {
        let Some(path) = test_hook("PIKKO_BROWSER_TEST_STATE") else {
            return;
        };
        let rect = self
            .area
            .placed()
            .map(|r| json!([r.x, r.y, r.width, r.height]));
        let line = json!({
            "page_views": usize::from(self.tab.get().is_some()),
            "page_rect": rect,
            // Counted on the document the tab now shows, once it has loaded.
            "controls": self.tab.get().zip(state.tabs.first()).and_then(|(t, v)| {
                let counted = t.controls.borrow();
                (!v.loading).then(|| counted.as_ref().map(|(_, n)| *n)).flatten()
            }),
            "controls_href": self.tab.get().and_then(|t| t.controls.borrow().as_ref().map(|(h, _)| h.clone())),
            "gate": match self.gate.get() {
                Gate::Checking => "checking",
                Gate::Open => "open",
                Gate::Refused => "refused",
            },
            "check_views": self.check_views.get(),
            "state": state,
        });
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| {
                use std::io::Write as _;
                writeln!(f, "{line}")
            });
        if let Err(e) = written {
            glib::g_warning!("pikko-browser", "test state not written: {e}");
        }
    }
}

/// The window when WebKit's sandbox can't start: plain GTK, no web view and
/// so no web process, with the refusal and the way to Firefox.
fn plain_refusal(app: &gtk4::Application) -> gtk4::ApplicationWindow {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title(TITLE)
        .decorated(false)
        .default_width(720)
        .default_height(420)
        .build();
    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    column.set_halign(gtk4::Align::Center);
    column.set_valign(gtk4::Align::Center);
    column.set_margin_start(32);
    column.set_margin_end(32);
    let heading = gtk4::Label::new(Some(REFUSED));
    heading.add_css_class("title-2");
    heading.set_wrap(true);
    heading.set_xalign(0.0);
    let why = gtk4::Label::new(Some(REFUSED_WHY));
    why.set_wrap(true);
    why.set_max_width_chars(60);
    why.set_xalign(0.0);
    let button = gtk4::Button::with_label(OPEN_FIREFOX);
    button.add_css_class("suggested-action");
    button.set_halign(gtk4::Align::Start);
    let note = gtk4::Label::new(None);
    note.set_xalign(0.0);
    let n = note.clone();
    button.connect_clicked(move |_| match open_firefox() {
        Ok(_) => n.set_text(""),
        Err(words) => n.set_text(&words),
    });
    column.append(&heading);
    column.append(&why);
    column.append(&button);
    column.append(&note);
    window.set_child(Some(&column));
    window.present();
    button.grab_focus();
    if let Some(path) = test_hook("PIKKO_BROWSER_TEST_STATE") {
        let state = BrowserState {
            tabs: Vec::new(),
            front: 0,
            refused: true,
        };
        let line = json!({ "plain_refusal": true, "page_views": 0, "state": state });
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| {
                use std::io::Write as _;
                writeln!(f, "{line}")
            });
        if let Err(e) = written {
            glib::g_warning!("pikko-browser", "test state not written: {e}");
        }
    }
    window
}

/// The view's address as the bar would show it ("" for about:blank).
fn shown_uri(view: &WebView) -> String {
    view.uri()
        .map(|u| u.to_string())
        .filter(|u| u != "about:blank")
        .unwrap_or_default()
}

/// What the chrome shows of one tab: the committed page's address and lock,
/// or, while a typed address loads, that address marked not secure. Never
/// the address of a load the page started and that has not committed.
fn tab_view(tab: &Tab) -> TabView {
    let v = &tab.view;
    let (url, security) = match tab.typed.borrow().clone() {
        Some(typed) => (typed, Security::NotSecure),
        None => tab.committed.borrow().clone(),
    };
    TabView {
        id: tab.id,
        title: v.title().map(|t| t.to_string()).unwrap_or_default(),
        security,
        url,
        loading: v.is_loading(),
        can_back: v.can_go_back(),
        can_forward: v.can_go_forward(),
    }
}

/// The lock: an error while the browser's error page shows for `url`;
/// secure only for https with a certificate WebKit found valid.
fn security(tab: &Tab, url: &str) -> Security {
    if !url.is_empty() && tab.failed.borrow().as_deref() == Some(url) {
        return Security::Error;
    }
    if !url.starts_with("https:") {
        return Security::NotSecure;
    }
    match tab.view.tls_info() {
        Some((_, errors)) if errors.is_empty() => Security::Secure,
        // Test hooks only: the rig's own certificate, trusted for one host.
        Some((_, errors))
            if errors == gio::TlsCertificateFlags::UNKNOWN_CA
                && crate::views::trusted_by_test_hook(url) =>
        {
            Security::Secure
        }
        Some(_) => Security::Error,
        None => Security::NotSecure,
    }
}

/// Starts Firefox on its own; nothing of the browser's goes with it.
fn open_firefox() -> Result<Value, String> {
    gio::Subprocess::newv(
        &[std::ffi::OsStr::new("firefox")],
        gio::SubprocessFlags::NONE,
    )
    .map(|_| Value::Null)
    .map_err(|_| NO_FIREFOX.to_owned())
}
