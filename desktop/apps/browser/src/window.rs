//! The browser's window: a stand-in until Task 45b's window (the chrome view
//! above, the page area below) arrives. It shows the front tab's view in a
//! plain stack and builds the same parts 45b's will: the page views, the
//! tabs ([`PageTabs`], with the window as its [`PageHost`]), the chrome's
//! events, the update watch, and in test-hooks builds the rig's control
//! folder.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk4::glib;
use gtk4::prelude::*;
use pikko_app_bridge::{AppId, BrowserUpdate};
use webkit6::WebView;

use crate::bridge::Chrome;
use crate::restore::Updates;
use crate::tabs::{PageHost, PageTabs};
use crate::views::{PageViews, Profile};

struct StackHost {
    stack: gtk4::Stack,
    chrome: Rc<Chrome>,
    tabs: RefCell<Weak<PageTabs>>,
}

impl PageHost for StackHost {
    fn add(&self, view: &WebView) {
        view.set_hexpand(true);
        view.set_vexpand(true);
        self.stack.add_child(view);
    }

    fn remove(&self, view: &WebView) {
        if view.parent().is_some() {
            self.stack.remove(view);
        }
    }

    fn show(&self, view: &WebView) {
        self.stack.set_visible_child(view);
    }

    fn event(&self, name: &str, data: serde_json::Value) {
        self.chrome.emit(name, data);
    }

    fn changed(&self) {
        if let Some(tabs) = self.tabs.borrow().upgrade() {
            match serde_json::to_value(tabs.state()) {
                Ok(state) => self.chrome.emit("browser_state", state),
                Err(e) => eprintln!("pikko-browser: browser_state: {e}"),
            }
        }
    }
}

/// Runs the browser.
pub fn run() -> glib::ExitCode {
    let app = gtk4::Application::builder()
        .application_id(AppId::Browser.app_id())
        .build();
    app.connect_activate(|app| {
        if let Some(w) = app.active_window() {
            w.present();
            return;
        }
        build(app);
    });
    app.run_with_args::<&str>(&[])
}

fn build(app: &gtk4::Application) {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Plutos Browser")
        .default_width(1200)
        .default_height(800)
        .build();
    let stack = gtk4::Stack::new();
    window.set_child(Some(&stack));

    let profile = Profile::default_dirs();
    if let Err(e) = profile.ensure() {
        eprintln!("pikko-browser: the profile folder could not be made: {e}");
    }
    let chrome = Chrome::new();
    let host = Rc::new(StackHost {
        stack,
        chrome: chrome.clone(),
        tabs: RefCell::new(Weak::new()),
    });
    let tabs = PageTabs::new(PageViews::new(&profile), &profile, host.clone());
    *host.tabs.borrow_mut() = Rc::downgrade(&tabs);

    #[cfg(feature = "test-hooks")]
    if let Some(dir) = std::env::var_os("PIKKO_BROWSER_TEST_CONTROL") {
        crate::testctl::start(std::path::PathBuf::from(dir), app, &tabs, &chrome);
    }

    tabs.start();

    // Idle time, for the restart after an update: any key, click or pointer
    // move in the window (chrome or page) starts it again.
    let input = gtk4::EventControllerLegacy::new();
    input.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&tabs);
    input.connect_event(move |_, ev| {
        use gtk4::gdk::EventType as E;
        if matches!(
            ev.event_type(),
            E::KeyPress | E::ButtonPress | E::MotionNotify | E::Scroll | E::TouchBegin
        ) && let Some(t) = weak.upgrade()
        {
            t.note_input();
        }
        glib::Propagation::Proceed
    });
    window.add_controller(input);

    let c = chrome.clone();
    let updates = Updates::start(&tabs, move || {
        c.emit(
            "browser_update",
            serde_json::to_value(BrowserUpdate {
                restart: true,
                note: None,
            })
            .unwrap_or_default(),
        );
    });

    if let Some(first) = tabs.first_run() {
        chrome.emit(
            "browser_first_run",
            serde_json::to_value(first).unwrap_or_default(),
        );
    }

    // The window owns its parts.
    // A closure captures only the fields it uses, so the whole tuple is
    // named here: the update watch and the chrome's events live as long as
    // the window.
    let keep = (tabs.clone(), updates, chrome);
    window.connect_close_request(move |_| {
        let keep = &keep;
        keep.0.save_now();
        glib::Propagation::Proceed
    });
    window.present();
}
