//! The browser window: the chrome (a Plutos web page in a chrome-context
//! view) above the page area, where the tab's own WebKit view sits, and the
//! small chrome view for menus over the page (`popover.rs`).
//!
//! Stub of Task 45b's `window.rs`, cut to one tab and a chrome of fixed
//! rows, so 45d's tools run on their own branch. 45b's window (and 45c's
//! tabs) replace the layout; 45d's calls into it are `Browser::page()`,
//! `Browser::emit_state()`, `Browser::chrome_views` and the `tools` part of
//! the state.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_app_bridge::{
    AppId, BookmarkItem, BrowserState, BrowserTools, Popover, Security, TabView,
};
use pikko_browser_core::Origin;
use pikko_browser_core::bookmarks::Bookmarks;
use pikko_browser_core::zoom::ZoomStore;
use pikko_web_host::scheme::{self, Dynamic};
use pikko_web_host::view::{self, ShellViews};
use webkit6::prelude::*;
use webkit6::{LoadEvent, WebView};

use crate::views::{PageViews, Profile};
use crate::{assets, bridge, downloads, find, permissions, popover, reader};

/// The chrome's rows: the address bar, and the find and permission bars
/// when they are open.
const ADDRESS_ROW: i32 = 52;
const FIND_ROW: i32 = 44;
const ASK_ROW: i32 = 52;

pub struct Browser {
    pub window: gtk4::ApplicationWindow,
    /// The chrome's context (the chrome and the popover), never a page's.
    pub chrome_views: RefCell<ShellViews>,
    pub chrome: WebView,
    pub overlay: gtk4::Overlay,
    pub pages: PageViews,
    page: WebView,
    pub profile: Profile,
    pub zoom: Option<ZoomStore>,
    pub bookmarks: Option<Bookmarks>,
    pub downloads: downloads::DownloadList,
    pub find: find::Find,
    pub permissions: permissions::SitePermissions,
    pub reader: reader::Reader,
    pub popover: popover::PopoverView,
    pub popover_kind: Cell<Option<Popover>>,
    /// The last `browser_state` sent (test hooks read it).
    pub last_state: RefCell<String>,
    /// The site of the page the tab has committed; `None` from the moment a
    /// navigation starts until the next page commits. Site permissions are
    /// decided by this, never by the address the tab is going to.
    committed: RefCell<Option<Origin>>,
    /// The page the tab last left (what a download it led to is named by).
    departed: RefCell<Option<Origin>>,
}

pub fn build() -> gtk4::Application {
    let app = gtk4::Application::builder()
        .application_id(AppId::Browser.app_id())
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let cell: Rc<std::cell::OnceCell<Rc<Browser>>> = Rc::new(std::cell::OnceCell::new());

    let c = cell.clone();
    app.connect_startup(move |app| {
        let views = match ShellViews::new() {
            Ok(v) => v,
            // pikko-web-host has logged why (an inspector variable is set).
            Err(_) => std::process::exit(1),
        };
        let dynamic: Dynamic = Rc::new(|_| None);
        scheme::register_with_csp(views.context(), assets::ASSETS, dynamic, scheme::CSP);
        // `--private-window` (Task 45e's flag): this stub has one window, so
        // the whole browser is private then.
        let private = std::env::args().skip(1).any(|a| a == "--private-window");
        let b = Browser::new(app, views, private);
        #[cfg(feature = "test-hooks")]
        if let Some(conn) = app.dbus_connection()
            && let Err(e) = crate::test_hooks::register(&b, &conn)
        {
            glib::g_warning!("pikko-browser", "test hooks: {e}");
        }
        let _ = c.set(b);
    });

    app.connect_command_line(move |_, line| {
        if let Some(b) = cell.get() {
            // Only a full web address is opened from the command line (45c
            // brings the address bar's rules).
            let args = line.arguments();
            if let Some(url) = args
                .iter()
                .skip(1)
                .filter_map(|a| a.to_str())
                .find(|a| Origin::from_url(a).is_some())
            {
                b.downloads.approve(url);
                b.page().load_uri(url);
            }
            b.window.present();
        }
        glib::ExitCode::SUCCESS
    });
    app
}

impl Browser {
    fn new(app: &gtk4::Application, views: ShellViews, private: bool) -> Rc<Browser> {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Plutos Browser")
            .default_width(1200)
            .default_height(800)
            .build();
        let profile = Profile::default_dirs();
        // A private window's pages have a throwaway session, and it opens no
        // store in the profile (Task 45e's `PageViews::private`).
        let pages = if private {
            PageViews::private()
        } else {
            PageViews::new(&profile)
        };
        let page = pages.create();
        page.set_vexpand(true);
        page.set_hexpand(true);

        let mut views = views;
        let chrome = views.create_in(scheme::app_prefix("browser"));
        chrome.set_size_request(-1, ADDRESS_ROW);
        chrome.set_vexpand(false);

        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&page));
        overlay.set_vexpand(true);
        let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        column.append(&chrome);
        column.append(&overlay);
        window.set_child(Some(&column));

        let sites = (!pages.is_private()).then(|| profile.data.join("sites.sqlite"));
        let zoom = sites.as_deref().and_then(|s| {
            ZoomStore::open(s)
                .inspect_err(|e| glib::g_warning!("pikko-browser", "zoom: {e}"))
                .ok()
        });
        let bookmarks = (!pages.is_private())
            .then(|| profile.data.join("bookmarks.sqlite"))
            .and_then(|p| {
                Bookmarks::open(&p)
                    .inspect_err(|e| glib::g_warning!("pikko-browser", "bookmarks: {e}"))
                    .ok()
            });

        let b = Rc::new(Browser {
            window,
            chrome_views: RefCell::new(views),
            chrome,
            overlay,
            page,
            zoom,
            bookmarks,
            downloads: downloads::DownloadList::new(),
            find: find::Find::default(),
            permissions: permissions::SitePermissions::open(sites.as_deref()),
            reader: reader::Reader::default(),
            popover: popover::PopoverView::default(),
            popover_kind: Cell::new(None),
            last_state: RefCell::new(String::new()),
            committed: RefCell::new(None),
            departed: RefCell::new(None),
            pages,
            profile,
        });
        bridge::attach(&b, &b.chrome);
        b.chrome
            .load_uri(&format!("{}index.html", scheme::app_prefix("browser")));
        b.watch_page();
        downloads::attach(&b);
        find::attach(&b);
        permissions::attach(&b);
        #[cfg(feature = "test-hooks")]
        crate::test_hooks::mock_position(&b);
        b.page.load_uri("about:blank");
        b.window.present();
        b
    }

    /// The front tab's view.
    pub fn page(&self) -> &WebView {
        &self.page
    }

    /// The site of the page the tab has committed (`None` while it is
    /// between pages).
    pub fn committed_origin(&self) -> Option<Origin> {
        self.committed.borrow().clone()
    }

    /// The page a download was led to from: the committed one, or the one
    /// the tab is leaving.
    pub fn leading_origin(&self) -> Option<Origin> {
        self.committed_origin()
            .or_else(|| self.departed.borrow().clone())
    }

    /// The front tab's site, from the view's own address (never the page's word).
    pub fn page_origin(&self) -> Option<Origin> {
        self.page.uri().and_then(|u| Origin::from_url(&u))
    }

    fn watch_page(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.page.connect_load_changed(move |v, event| {
            let Some(b) = weak.upgrade() else { return };
            reader::load_changed(&b, event);
            match event {
                LoadEvent::Started => {
                    // The page that asked is going: its questions go too,
                    // and nothing is decided until the next page commits.
                    if let Some(o) = b.committed.borrow_mut().take() {
                        *b.departed.borrow_mut() = Some(o);
                    }
                    permissions::page_left(&b);
                    find::close(&b);
                }
                LoadEvent::Committed => {
                    *b.committed.borrow_mut() = b.page_origin();
                    let level = match (&b.zoom, b.page_origin()) {
                        (Some(z), Some(o)) => z.get(&o),
                        _ => 1.0,
                    };
                    v.set_zoom_level(level);
                }
                _ => {}
            }
            b.emit_state();
        });
        for prop in ["title", "uri", "is-loading"] {
            let weak = Rc::downgrade(self);
            self.page.connect_notify_local(Some(prop), move |_, _| {
                if let Some(b) = weak.upgrade() {
                    b.emit_state();
                }
            });
        }
        // The person's clicks on the page: a download within 5 seconds of
        // one is theirs (`downloads.rs`). Watched, never taken.
        let click = gtk4::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, _, _| {
            if let Some(b) = weak.upgrade() {
                b.downloads.clicked();
            }
        });
        self.page.add_controller(click);
        // A page's own menus and dialogs stay WebKit's; a page never opens a
        // window (45c turns a link with a target into a tab).
        self.page.connect_create(|_, _| None);
    }

    pub fn tools(&self) -> BrowserTools {
        let url = self.page.uri().map(|u| u.to_string()).unwrap_or_default();
        let bookmarks: Vec<BookmarkItem> = self
            .bookmarks
            .as_ref()
            .map(|s| {
                s.list()
                    .into_iter()
                    .map(|b| BookmarkItem {
                        id: b.id.0,
                        title: b.title,
                        url: b.url,
                    })
                    .collect()
            })
            .unwrap_or_default();
        BrowserTools {
            zoom: self.page.zoom_level(),
            find: self.find.view(),
            ask: self.permissions.ask(),
            popover: self.popover_kind.get(),
            downloads: self.downloads.items(),
            bookmarked: !url.is_empty() && bookmarks.iter().any(|b| b.url == url),
            bookmarks,
            reader: self.reader.showing(),
        }
    }

    pub fn state(&self) -> BrowserState {
        let p = &self.page;
        let url = p.uri().map(|u| u.to_string()).unwrap_or_default();
        let security = if url.starts_with("https://") {
            Security::Secure
        } else {
            Security::NotSecure
        };
        BrowserState {
            tabs: vec![TabView {
                id: 1,
                title: p.title().map(|t| t.to_string()).unwrap_or_default(),
                url,
                loading: p.is_loading(),
                security,
                can_back: p.can_go_back(),
                can_forward: p.can_go_forward(),
            }],
            front: 1,
            refused: false,
            tools: self.tools(),
        }
    }

    /// Sends `browser_state` to the chrome and the popover, and sizes the
    /// chrome to the bars it shows.
    pub fn emit_state(&self) {
        let state = self.state();
        let rows = ADDRESS_ROW
            + if state.tools.find.is_some() {
                FIND_ROW
            } else {
                0
            }
            + if state.tools.ask.is_some() {
                ASK_ROW
            } else {
                0
            };
        self.chrome.set_size_request(-1, rows);
        let json = serde_json::json!({ "event": "browser_state", "data": state }).to_string();
        view::emit_json(&self.chrome, &json);
        if let Some(p) = self.popover.view() {
            view::emit_json(&p, &json);
        }
        *self.last_state.borrow_mut() = json;
    }
}
