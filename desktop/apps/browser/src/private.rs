//! Private windows (Task 45e, design section 3.5): "Nothing is stored, and
//! the assistant can never see them."
//!
//! - Their pages have a web context and a throwaway network session of
//!   their own ([`PageViews::private`]), one per window: nothing reaches
//!   the disk, and nothing is shared with any other window, private or not.
//!   Closing the window ends its session, cookies and all.
//! - History, the session file, the downloads list, bookmark suggestions and
//!   saved passwords stay off ([`PageViews::is_private`]).
//! - The toplevel's Wayland app id is [`PRIVATE_APP_ID`], set before the
//!   window is mapped. That id is on the built-in never-show list, so the
//!   helper hides the window whole, in any language, and a click into it is
//!   refused. The browser runs in one process, so the compositor can't give
//!   the window rights of its own; the app id is what tells it apart.
//! - No PAP source and no ring (`WaylandCarrier`) is ever made for it
//!   (Task 45g checks that).
//! - Its title is always [`PRIVATE_TITLE`], never the page's: a page title
//!   never leaves the process, not even to the compositor's window list.
//!   The title is locked ([`lock_title`]): anything that changes it is
//!   undone at once. The title is load-bearing too. All the browser's windows are one app on
//!   the accessibility bus, and the helper checks each accessibility window
//!   it walks under that app by its title, not its app id: with an ordinary
//!   window open, the private one stays unread because its title holds the
//!   never-show title word "Private". Until the helper matches
//!   accessibility windows to compositor windows by app id (a ticket that
//!   must land before Tasks 45b and 45i merge), the title must never be
//!   translated and never follow the page.
//! - It is dark, with "Private" above the page. Task 45b's chrome takes the
//!   bar's place and shows the same (`pikko://app/browser/?private=1`).

use gtk4::gdk;
use gtk4::prelude::*;
use webkit6::prelude::*;

use crate::filters;
use crate::views::PageViews;

/// The private window's toplevel app id (on `NeverShow::default`).
pub const PRIVATE_APP_ID: &str = "org.pikkoos.Browser.Private";
/// A private window's title, whatever page it shows. It must keep the
/// never-show title word "Private" (see the module's notes), so it is
/// never translated: no gettext call may ever wrap it.
pub const PRIVATE_TITLE: &str = "Private window";
/// The words above a private window's page.
pub const PRIVATE_LABEL: &str = "Private";

const CSS: &str = "
window.pikko-private, window.pikko-private .pikko-private-bar {
  background-color: #1b1b1f;
  color: #f2f2f5;
}
window.pikko-private .pikko-private-bar {
  padding: 6px 12px;
  font-weight: 600;
}
";

/// Opens a new private window in `app`, showing `url` (an http or https
/// address; `about:blank` when `None`) once the tracker list is on.
pub fn open_private_window_at(
    app: &gtk4::Application,
    url: Option<&str>,
) -> gtk4::ApplicationWindow {
    // A browser whose first window is private never opens the profile,
    // not even for the tracker list.
    filters::start_private();
    let views = PageViews::private();
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title(PRIVATE_TITLE)
        .default_width(1200)
        .default_height(800)
        .build();
    window.add_css_class("pikko-private");
    style_once(&window);
    lock_title(&window);

    // The app id goes on the toplevel before the compositor maps it. GDK
    // makes the Wayland toplevel when the window is presented, with the
    // application's id, and keeps no id given earlier (realize is too
    // soon). The widget's map handler runs right after that, before the
    // first frame is drawn and committed, so the compositor lists the
    // window under the private id from the start (t_browser_private.sh
    // checks every window update). It runs again whenever the window is
    // shown again, on its new toplevel.
    window.connect_map(|w| {
        let toplevel = w
            .surface()
            .and_then(|s| s.downcast::<gdk4_wayland::WaylandToplevel>().ok());
        match toplevel {
            Some(t) => t.set_application_id(PRIVATE_APP_ID),
            // Plutos is Wayland only; elsewhere the window can't be hidden
            // by its id, so it shows no page (see below).
            None => eprintln!("pikko-browser: a private window needs a Wayland session"),
        }
    });

    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let bar = gtk4::Label::new(Some(PRIVATE_LABEL));
    bar.set_xalign(0.0);
    bar.add_css_class("pikko-private-bar");
    column.append(&bar);
    column.append(&filters::notice());

    let wayland = gdk::Display::default().is_some_and(|d| d.is::<gdk4_wayland::WaylandDisplay>());
    if wayland {
        let view = views.create();
        view.set_hexpand(true);
        view.set_vexpand(true);
        view.set_background_color(&gdk::RGBA::new(0.106, 0.106, 0.122, 1.0));
        // Test rig only: plays a chrome that copies the page's title into
        // the window's (which Task 45b's chrome must never do), so
        // t_browser_private.sh can check the title stays locked.
        #[cfg(feature = "test-hooks")]
        if std::env::var_os("PIKKO_BROWSER_TEST_COPY_TITLE").is_some() {
            let w = window.downgrade();
            view.connect_title_notify(move |v| {
                if let (Some(w), Some(t)) = (w.upgrade(), v.title()) {
                    eprintln!("pikko-browser: test hook copied the page title into the window's");
                    w.set_title(Some(t.as_str()));
                }
            });
        }
        column.append(&view);
        let url = url
            .filter(|u| is_web_address(u))
            .unwrap_or("about:blank")
            .to_owned();
        let weak = view.downgrade();
        filters::when_ready(move || {
            if let Some(v) = weak.upgrade() {
                v.load_uri(&url);
            }
        });
    }
    window.set_child(Some(&column));

    // The window holds its pages' context and session until it closes;
    // then the last reference goes, and the session with it.
    let held = std::cell::RefCell::new(Some(views));
    window.connect_destroy(move |_| {
        held.borrow_mut().take();
    });
    window.present();
    if cfg!(feature = "test-hooks") {
        eprintln!("pikko-browser: private window up");
    }
    window
}

/// Keeps `window`'s title [`PRIVATE_TITLE`]: a change is undone in the same
/// call, before the main loop can answer an accessibility read. (GTK sends
/// the changed title to the compositor before it says the title changed,
/// so the window list may see it for a moment; the chrome must still never
/// set it.)
pub fn lock_title(window: &gtk4::ApplicationWindow) {
    window.connect_title_notify(|w| {
        if w.title().as_deref() != Some(PRIVATE_TITLE) {
            w.set_title(Some(PRIVATE_TITLE));
        }
    });
}

/// Task 45e's interface: a new private window with an empty page. The menu
/// item (`MenuItem::NewPrivateWindow`) and the `app.new-private-window`
/// action open it.
pub fn open_private_window(app: &gtk4::Application) -> gtk4::ApplicationWindow {
    open_private_window_at(app, None)
}

/// Only http and https addresses are opened from outside the window.
pub fn is_web_address(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn style_once(window: &gtk4::ApplicationWindow) {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(
        &WidgetExt::display(window),
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_title_holds_the_never_show_word() {
        // `NeverShow::default().title_words` in pikko-agent.
        assert!(PRIVATE_TITLE.contains("Private"));
        assert_eq!(PRIVATE_APP_ID, "org.pikkoos.Browser.Private");
    }

    #[test]
    fn only_web_addresses_open() {
        assert!(is_web_address("https://example.com/"));
        assert!(is_web_address("HTTP://example.com/"));
        assert!(!is_web_address("file:///etc/passwd"));
        assert!(!is_web_address("javascript:alert(1)"));
        assert!(!is_web_address("http:"));
    }
}
