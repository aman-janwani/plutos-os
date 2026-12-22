//! Restoring tabs (after a crash, a restart or a closed tab) and the restart
//! that finishes an update (design 3.2).
//!
//! The session file keeps each tab's address, title and scroll
//! ([`crate::tabs::PageTabs`]); a restored tab loads its address with a GET,
//! the front one at once and the others when first shown. WebKit's
//! `session_state` (which can hold what a form sent) is never kept: a
//! reopened tab loads its address with a GET too.
//!
//! The restart after an update waits until nobody has used the browser for
//! ten minutes and no awake page plays sound or asks before closing, then
//! asks every page ([`PageTabs::close_check`]): a page that asks before it
//! is closed keeps the browser from restarting, and the bar stays.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::glib;
use pikko_browser_core::update::{UpdateWatch, library_from_maps, may_restart};

use crate::tabs::PageTabs;

/// How often the library file is checked.
pub const UPDATE_POLL: Duration = Duration::from_secs(60);

/// The WebKitGTK library this process loaded, from `/proc/self/maps`. With
/// test hooks, `PIKKO_BROWSER_TEST_LIBRARY` names a file to watch instead.
pub fn webkit_library() -> Option<PathBuf> {
    #[cfg(feature = "test-hooks")]
    if let Some(p) = std::env::var_os("PIKKO_BROWSER_TEST_LIBRARY") {
        return Some(PathBuf::from(p));
    }
    library_from_maps(&std::fs::read_to_string("/proc/self/maps").ok()?)
}

/// Set for the program that [`restart`] starts: a ready-made web app then
/// opens on the pages it had, not on its start page.
const RESUME: &str = "PIKKO_BROWSER_RESUME";

/// Whether this program was started by [`restart`].
pub fn resumed() -> bool {
    std::env::var_os(RESUME).is_some()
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
            } else if may_restart(idle_for_rule(tabs.idle_ms()), &tabs.states()) {
                let weak = Rc::downgrade(&tabs);
                tabs.close_check(true, move |all_may_close| {
                    if all_may_close && let Some(t) = weak.upgrade() {
                        restart(&t);
                    }
                });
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

/// The idle time the restart rule sees. With test hooks,
/// `PIKKO_BROWSER_TEST_IDLE_MS` makes that many milliseconds count as the
/// full ten minutes.
fn idle_for_rule(idle_ms: u64) -> u64 {
    #[cfg(feature = "test-hooks")]
    if let Some(test) = std::env::var("PIKKO_BROWSER_TEST_IDLE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        return if idle_ms >= test {
            pikko_browser_core::update::IDLE_BEFORE_RESTART_MS
        } else {
            0
        };
    }
    idle_ms
}

/// The restart the person asked for (the bar's "Restart"): every page is
/// asked first, and WebKit asks the person about a page that asks before
/// closing.
pub fn restart_when_pages_allow(tabs: &Rc<PageTabs>) {
    let weak = Rc::downgrade(tabs);
    tabs.close_check(false, move |all_may_close| {
        let Some(t) = weak.upgrade() else { return };
        if all_may_close {
            restart(&t);
        } else {
            t.tell_chrome(
                "browser_update",
                serde_json::json!({
                    "restart": true,
                    "note": "Plutos Browser didn't restart: a page asked to stay open. Restart when you're done with it.",
                }),
            );
        }
    });
}

/// Saves the session and starts this program again in this process: the new
/// one loads the new library and brings the tabs back.
pub fn restart(tabs: &Rc<PageTabs>) {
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
            let err = std::process::Command::new(&exe)
                .args(args)
                .env(RESUME, "1")
                .exec();
            eprintln!(
                "pikko-browser: could not restart ({}): {err}",
                exe.display()
            );
        }
        Err(e) => eprintln!("pikko-browser: could not restart: {e}"),
    }
}
