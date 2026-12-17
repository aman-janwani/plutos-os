//! Restoring tabs (after a crash, a restart or a closed tab) and the restart
//! that finishes an update (design 3.2).
//!
//! A tab's back list is WebKit's `session_state`, serialized; it goes into
//! the session file on every tab change ([`crate::tabs::PageTabs`]) and back
//! into a fresh view with `restore_session_state`. A restored tab that is not
//! in front keeps its back list but loads only when it is first shown.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::glib;
use pikko_browser_core::update::{UpdateWatch, library_from_maps, may_restart};
use webkit6::prelude::*;
use webkit6::{WebView, WebViewSessionState};

use crate::tabs::PageTabs;

/// How often the library file is checked.
pub const UPDATE_POLL: Duration = Duration::from_secs(60);

/// A view's back and forward list, serialized (empty if it has none).
pub fn session_bytes(view: &WebView) -> Vec<u8> {
    view.session_state()
        .and_then(|s| s.serialize())
        .map(|b| b.to_vec())
        .unwrap_or_default()
}

/// Gives a fresh view a tab's back list, and with `load` shows the page the
/// list was on (or `url`, for a tab that had none).
pub fn restore_view(view: &WebView, state: &[u8], url: &str, load: bool) {
    if !state.is_empty() {
        let s = WebViewSessionState::new(&glib::Bytes::from(state));
        view.restore_session_state(&s);
    }
    if load {
        show_restored(view, url);
    }
}

/// Loads a restored view's current page.
pub fn show_restored(view: &WebView, url: &str) {
    match view.back_forward_list().and_then(|l| l.current_item()) {
        Some(item) => view.go_to_back_forward_list_item(&item),
        None if !url.is_empty() => view.load_uri(url),
        None => {}
    }
}

/// The WebKitGTK library this process loaded, from `/proc/self/maps`. With
/// test hooks, `PIKKO_BROWSER_TEST_LIBRARY` names a file to watch instead.
pub fn webkit_library() -> Option<PathBuf> {
    #[cfg(feature = "test-hooks")]
    if let Some(p) = std::env::var_os("PIKKO_BROWSER_TEST_LIBRARY") {
        return Some(PathBuf::from(p));
    }
    library_from_maps(&std::fs::read_to_string("/proc/self/maps").ok()?)
}

fn poll_time() -> Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("PIKKO_BROWSER_TEST_POLL_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    UPDATE_POLL
}

/// Whether WebKitGTK was replaced since start ("Restart to finish an
/// update"), and the restart that finishes it.
pub struct Updates {
    watch: Option<UpdateWatch>,
    pending: Cell<bool>,
}

impl Updates {
    /// Watches the library: when it changes, `on_update` runs once (the
    /// window shows the restart bar); from then on the browser restarts by
    /// itself as soon as [`may_restart`] allows.
    pub fn start(tabs: &Rc<PageTabs>, on_update: impl Fn() + 'static) -> Rc<Updates> {
        let updates = Rc::new(Updates {
            watch: webkit_library().map(UpdateWatch::new),
            pending: Cell::new(false),
        });
        if updates.watch.is_none() {
            eprintln!("pikko-browser: WebKitGTK's library was not found; updates are not watched");
            return updates;
        }
        let weak_updates = Rc::downgrade(&updates);
        let weak_tabs: Weak<PageTabs> = Rc::downgrade(tabs);
        glib::timeout_add_local(poll_time(), move || {
            let (Some(u), Some(tabs)) = (weak_updates.upgrade(), weak_tabs.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if !u.pending.get() {
                let watch = u.watch.as_ref().expect("watched");
                if watch.now().is_some_and(|now| watch.changed(now)) {
                    u.pending.set(true);
                    on_update();
                }
            } else if may_restart(tabs.idle_ms(), &tabs.states()) {
                restart(&tabs);
            }
            glib::ControlFlow::Continue
        });
        updates
    }

    /// The restart bar shows.
    pub fn pending(&self) -> bool {
        self.pending.get()
    }
}

/// Saves the session and starts this program again in this process: the new
/// one loads the new library and brings the tabs back.
pub fn restart(tabs: &PageTabs) {
    tabs.save_now();
    let exe = std::env::current_exe().map(|p| {
        // The program itself may have been replaced, too.
        let s = p.to_string_lossy();
        PathBuf::from(
            s.strip_suffix(" (deleted)")
                .unwrap_or(s.as_ref())
                .to_string(),
        )
    });
    match exe {
        Ok(exe) => {
            use std::os::unix::process::CommandExt;
            let args: Vec<_> = std::env::args_os().skip(1).collect();
            let err = std::process::Command::new(&exe).args(args).exec();
            eprintln!(
                "pikko-browser: could not restart ({}): {err}",
                exe.display()
            );
        }
        Err(e) => eprintln!("pikko-browser: could not restart: {e}"),
    }
}
