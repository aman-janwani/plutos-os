//! The browser's window: the chrome (a Plutos web app, `pikko://app/browser/`)
//! fills it, and the front tab's page view sits over the chrome's page area.
//!
//! Until Task 45c there is one tab. The chrome's calls arrive through
//! [`crate::bridge`]; the browser tells the chrome what changed with one
//! event, `browser_state`. When the sandbox check refuses ([`PageGate`]), no
//! page view, page context or page session is ever made, and the chrome shows
//! the refusal.

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use futures_util::FutureExt;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use pikko_app_bridge::{
    AppCall, AppId, BrowserState, MAX_TITLE_CHARS, Reply, Security, TabView, browser_state_event,
};
use pikko_browser_core::{Profile, full_web_address};
use pikko_web_host::scheme::{self, Dynamic};
use pikko_web_host::view::{self, ShellViews, bridge_attach_raw};
use serde_json::{Value, json};
use webkit6::prelude::*;
use webkit6::{LoadEvent, WebView};

use crate::PageGate;
use crate::area::PageArea;
use crate::bridge::{self, Command, FULL_ADDRESS, NO_FIREFOX, NOT_UNDERSTOOD, REFUSED};
use crate::errors::{LoadError, error_page};
use crate::views::PageViews;

mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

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

/// Whether pages may load. Task 45a's check of the first web process
/// decides it when the two branches meet; until then only the test hook
/// `PIKKO_BROWSER_TEST_SANDBOX=off` refuses.
fn page_gate() -> PageGate {
    if test_hook("PIKKO_BROWSER_TEST_SANDBOX").is_some_and(|v| v == "off") {
        PageGate::Refuse
    } else {
        PageGate::Allow
    }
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
    /// world of the test's own once it has loaded.
    controls: Cell<Option<i32>>,
}

/// The browser's one window.
pub struct Browser {
    window: gtk4::ApplicationWindow,
    chrome: WebView,
    /// The chrome's context and session (pikko-web-host's), kept alive.
    _chrome_views: ShellViews,
    /// The pages' context and lasting session; `None` when pages are refused.
    _pages: Option<PageViews>,
    area: PageArea,
    tab: Option<Tab>,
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
        let views = match ShellViews::new() {
            Ok(v) => v,
            // pikko-web-host has logged why (an inspector variable is set).
            Err(_) => std::process::exit(1),
        };
        let dynamic: Dynamic = Rc::new(|_| None);
        scheme::register_with_csp(views.context(), assets::ASSETS, dynamic, scheme::CSP);
        let _ = cell.set(Browser::new(app, views, page_gate()));
    });

    app.connect_activate(move |_| {
        if let Some(b) = browser.get()
            && b.shown.get()
        {
            b.window.present();
        }
    });
    app
}

impl Browser {
    fn new(app: &gtk4::Application, mut views: ShellViews, gate: PageGate) -> Rc<Browser> {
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

        // No sandbox, no web pages: when refused, nothing of the pages'
        // (context, session, view, web process) is ever made.
        let (pages, tab) = match gate {
            PageGate::Allow => {
                let pages = PageViews::new(&Profile::default_dirs());
                let view = pages.create();
                let tab = Tab {
                    id: FIRST_TAB,
                    view,
                    failed: RefCell::new(None),
                    alternate: Cell::new(false),
                    controls: Cell::new(None),
                };
                (Some(pages), Some(tab))
            }
            PageGate::Refuse => (None, None),
        };

        let b = Rc::new(Browser {
            window,
            chrome,
            _chrome_views: views,
            _pages: pages,
            area,
            tab,
            shown: Cell::new(false),
            emit_pending: Cell::new(false),
        });
        b.attach_chrome();
        if let Some(tab) = &b.tab {
            b.watch(&tab.view);
        }
        b.keys();
        b.chrome.load_uri(&format!("{prefix}index.html"));
        b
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
                let tab = self.page()?;
                let address = full_web_address(&input).ok_or_else(|| FULL_ADDRESS.to_owned())?;
                self.area.show(&tab.view);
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
                if self.tab.is_some() {
                    self.area.set_rect(rect);
                    self.changed_later();
                }
                Ok(Value::Null)
            }
            Command::OpenFirefox => open_firefox(),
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

    /// The front tab, or the refusal when pages may not load.
    fn page(&self) -> Result<&Tab, String> {
        self.tab.as_ref().ok_or_else(|| REFUSED.to_owned())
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
            let Some(tab) = &b.tab else { return };
            if event == LoadEvent::Started {
                // A new load forgets the last error, unless it is the
                // browser's own error page for it.
                if !tab.alternate.replace(false) {
                    tab.failed.replace(None);
                }
                tab.controls.set(None);
            }
            if event == LoadEvent::Finished {
                b.count_controls(v);
            }
            b.changed();
        });
        let weak = Rc::downgrade(self);
        page.connect_load_failed_with_tls_errors(move |v, uri, _certificate, _errors| {
            if let Some(b) = weak.upgrade()
                && let Some(tab) = &b.tab
            {
                tab.failed.replace(Some(uri.to_owned()));
                tab.alternate.set(true);
                v.load_alternate_html(&error_page(LoadError::Tls, uri), uri, None);
                b.changed();
            }
            // Handled: the site never loads, and nothing offers to go on.
            true
        });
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

    /// Test hooks only: counts the page's links, buttons and fields in a
    /// script world of the test's own (never the page's).
    #[cfg(feature = "test-hooks")]
    fn count_controls(self: &Rc<Self>, page: &WebView) {
        if test_hook("PIKKO_BROWSER_TEST_STATE").is_none() {
            return;
        }
        let weak = Rc::downgrade(self);
        page.evaluate_javascript(
            "document.querySelectorAll('a, button, input, select, textarea, form, [onclick], [role=button], [role=link]').length",
            Some(TEST_WORLD),
            None,
            gio::Cancellable::NONE,
            move |result| {
                if let (Ok(n), Some(b)) = (result, weak.upgrade())
                    && let Some(tab) = &b.tab
                {
                    tab.controls.set(Some(n.to_int32()));
                    b.changed();
                }
            },
        );
    }

    #[cfg(not(feature = "test-hooks"))]
    fn count_controls(self: &Rc<Self>, _page: &WebView) {}

    // ----- the state -----

    fn state(&self) -> BrowserState {
        match &self.tab {
            None => BrowserState {
                tabs: Vec::new(),
                front: 0,
                refused: true,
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
        let title: String = state
            .tabs
            .first()
            .map(|t| t.title.trim())
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(MAX_TITLE_CHARS).collect())
            .map_or_else(|| TITLE.to_owned(), |t: String| format!("{t} – {TITLE}"));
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
            "page_views": usize::from(self.tab.is_some()),
            "page_rect": rect,
            "controls": self.tab.as_ref().and_then(|t| t.controls.get()),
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

/// What the chrome shows of one tab.
fn tab_view(tab: &Tab) -> TabView {
    let v = &tab.view;
    let url = v
        .uri()
        .map(|u| u.to_string())
        .filter(|u| u != "about:blank")
        .unwrap_or_default();
    TabView {
        id: tab.id,
        title: v.title().map(|t| t.to_string()).unwrap_or_default(),
        security: security(tab, &url),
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
