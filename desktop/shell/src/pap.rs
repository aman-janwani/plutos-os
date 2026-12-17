//! The shell's see-only PAP trees (Task 15): the dock, the menu bar, the
//! app grid and the home publish what they show so the agent can read it,
//! and never act on it (Question 4's default).
//!
//! - Which surfaces publish is one allowlist,
//!   [`pikko_bridge::pap_surface_name`]: the bridge refuses PAP calls from
//!   every other surface (the cc bar, banners, dialogs, cards, the lock
//!   screen, the greeter, first-run), and so does this module. The polkit
//!   and secret prompts are native windows with no page at all. A menu bar
//!   is on every screen; only the main screen's publishes, so there is one
//!   `shell.menubar`.
//! - One `PapSurface` and one ring carrier (both from `pikko-web-host`,
//!   F14) per layer surface, made when its page first opens its tree and
//!   dropped with the window (or the app grid's view): the helper then
//!   drops the tree.
//! - Every frame is held to the app bridge's PAP rules
//!   (`decode_pap_frame`), then made see-only ([`frames`]): no actions and
//!   no verbs. Where the surface is on the screen isn't the shell's to say:
//!   the helper hears it from the compositor, with the picture it belongs to
//!   (F15).
//! - A shell page never gets an invoke: the host answers each one refused
//!   itself, in Plutos's own words. The page learns only `pap_observed`
//!   and `pap_resync`.
//! - Secure fields stay unread: the page's provider never reads them, and
//!   the surface and the helper drop any value a secure node carries.
//! - What the pages leave out (lib/pap/nodes.ts): hover titles (window
//!   titles, app ids), a never-show app's dock item and its name in the menu
//!   bar (marked by the host, `pikko_shell_core::nevershow`), the home's
//!   thread, and the ask fields' drafts.
//! - A tree goes with its page: when the window closes, its view is freed,
//!   or the web process dies (the new page opens a fresh one); a menu bar's
//!   when its screen stops being the main one (the new main bar's page is
//!   asked to open its tree).

mod frames;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use pikko_app_bridge::{PapHostEvent, PapInvokeStatus, PapPageResult, decode_pap_frame};
use pikko_bridge::{Event, Surface, pap_surface_name};
use pikko_web_host::pap::{PapSurface, WaylandCarrier};
use pikko_web_host::view;
use serde_json::Value;

use crate::host::Host;
use frames::see_only;

/// What a PAP call from a surface that publishes no tree is told (the
/// bridge refuses them first).
pub const NO_TREE: &str = "This surface shares nothing with the assistant.";
/// What an invoke on a shell tree is answered (agentd's own words for
/// Plutos's surfaces).
pub const SEE_ONLY: &str = "That belongs to Plutos, so I didn't touch it.";
/// How often a surface ends what has run out of time, while it has any.
const TICK: Duration = Duration::from_millis(250);

/// One layer surface's tree.
struct Entry {
    window: glib::WeakRef<gtk4::Window>,
    /// Which shell surface it is.
    kind: Surface,
    surface: PapSurface,
    /// The page is held (test hooks only): what it sends is dropped and it
    /// hears nothing, so a test speaks for it.
    held: Rc<Cell<bool>>,
}

thread_local! {
    static TREES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    /// Windows whose tree goes when they are destroyed (hooked once each).
    static HOOKED: RefCell<Vec<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(Vec::new()) };
}

/// The page of `surface` in `window` (re)starts its tree (`pap_open`);
/// returns whether it is observed now.
pub fn open(host: &Rc<Host>, surface: Surface, window: &gtk4::Window) -> Result<bool, String> {
    open_tree(host, surface, window, true)
}

fn open_tree(
    host: &Rc<Host>,
    surface: Surface,
    window: &gtk4::Window,
    from_page: bool,
) -> Result<bool, String> {
    let name = publishing(host, surface, window)?;
    with_entry(host, surface, name, window, |e| {
        if from_page && e.held.get() {
            return Ok(false);
        }
        Ok(e.surface.page_open())
    })
}

/// One frame from the page of `surface` in `window`.
pub fn frame(
    host: &Rc<Host>,
    surface: Surface,
    window: &gtk4::Window,
    frame: &Value,
) -> Result<(), String> {
    frame_tree(host, surface, window, frame, true)
}

fn frame_tree(
    host: &Rc<Host>,
    surface: Surface,
    window: &gtk4::Window,
    frame: &Value,
    from_page: bool,
) -> Result<(), String> {
    let name = publishing(host, surface, window)?;
    let f = decode_pap_frame(frame).map_err(|e| e.words())?;
    with_entry(host, surface, name, window, |e| {
        if from_page && e.held.get() {
            return Ok(());
        }
        e.surface.page_frame(see_only(f)).map_err(|e| e.words())
    })
}

/// `window`'s tree goes (its window closed, or its view was freed): the
/// scene goes and the helper drops the tree.
pub fn release(window: &gtk4::Window) {
    let gone: Vec<Entry> = TREES.with(|t| {
        let mut t = t.borrow_mut();
        let (gone, kept) = std::mem::take(&mut *t)
            .into_iter()
            .partition(|e| e.window.upgrade().is_none_or(|w| &w == window));
        *t = kept;
        gone
    });
    // Dropped outside the borrow.
    drop(gone);
}

/// The screens changed: only the main screen's menu bar keeps a tree (any
/// other menu bar's goes), and the main bar's page, if it has none, is
/// asked to open one.
pub fn follow_main_menubar(host: &Rc<Host>) {
    let main = host.main_menubar_window();
    let stale: Vec<gtk4::Window> = TREES.with(|t| {
        t.borrow()
            .iter()
            .filter(|e| e.kind == Surface::MenuBar)
            .filter_map(|e| e.window.upgrade())
            .filter(|w| Some(w) != main.as_ref())
            .collect()
    });
    for w in &stale {
        release(w);
    }
    if let Some(w) = main
        && !has_tree(&w)
    {
        emit(&Rc::downgrade(host), &w.downgrade(), &Event::PapResync);
    }
}

/// Whether `window` has a tree now.
fn has_tree(window: &gtk4::Window) -> bool {
    TREES.with(|t| {
        t.borrow()
            .iter()
            .any(|e| e.window.upgrade().as_ref() == Some(window))
    })
}

/// Test hooks: holds the page of `surface` in `window` (it is told nobody
/// observes, and what it sends from now on is dropped) and sends `frame`
/// as if the page had, after opening the tree again. Its frames still pass
/// every check a page's do.
#[cfg(feature = "test-hooks")]
pub fn inject(
    host: &Rc<Host>,
    surface: Surface,
    window: &gtk4::Window,
    frame: &Value,
) -> Result<(), String> {
    let name = publishing(host, surface, window)?;
    with_entry(host, surface, name, window, |e| e.held.set(true));
    if let Some(v) = host.view_in(window) {
        view::emit(&v, &Event::PapObserved { on: false });
    }
    open_tree(host, surface, window, false)?;
    frame_tree(host, surface, window, frame, false)
}

/// The surface's name if `window` is the one of `surface` that publishes.
fn publishing(
    host: &Host,
    surface: Surface,
    window: &gtk4::Window,
) -> Result<&'static str, String> {
    match pap_surface_name(surface) {
        Some(name) if host.publishes_tree(surface, window) => Ok(name),
        _ => Err(NO_TREE.to_owned()),
    }
}

/// Runs `f` on `window`'s entry, made on first use.
fn with_entry<R>(
    host: &Rc<Host>,
    kind: Surface,
    name: &'static str,
    window: &gtk4::Window,
    f: impl FnOnce(&mut Entry) -> R,
) -> R {
    TREES.with(|t| {
        let mut t = t.borrow_mut();
        t.retain(|e| e.window.upgrade().is_some());
        let at = match t
            .iter()
            .position(|e| e.window.upgrade().as_ref() == Some(window))
        {
            Some(i) => i,
            None => {
                t.push(new_entry(host, kind, name, window));
                t.len() - 1
            }
        };
        f(&mut t[at])
    })
}

fn new_entry(host: &Rc<Host>, kind: Surface, name: &'static str, window: &gtk4::Window) -> Entry {
    let (h, w) = (Rc::downgrade(host), window.downgrade());
    let shown = {
        let (h, w) = (h.clone(), w.clone());
        move || h.upgrade()?.view_in(&w.upgrade()?)
    };
    let log_name = format!("shell {name}");
    let carrier = WaylandCarrier::new(&log_name, window, shown);
    let surface = PapSurface::new(&log_name, carrier);
    let held = Rc::new(Cell::new(false));
    let page_held = held.clone();
    surface.set_page_sink(move |_source, json| {
        // Only what a page may hear: observed and resync (nothing while it
        // is held). An invoke never reaches the page: it is refused here,
        // once the surface is free.
        match serde_json::from_str::<PapHostEvent>(json) {
            Ok(PapHostEvent::PapObserved { .. } | PapHostEvent::PapResync) if page_held.get() => {}
            Ok(PapHostEvent::PapObserved { on }) => emit(&h, &w, &Event::PapObserved { on }),
            Ok(PapHostEvent::PapResync) => emit(&h, &w, &Event::PapResync),
            Ok(PapHostEvent::PapInvoke(inv)) => {
                let w = w.clone();
                glib::idle_add_local_once(move || refuse(&w, inv.request_id));
            }
            Err(_) => {}
        }
    });
    // A timer only while something waits on time (an invoke being refused,
    // a split change): the surface asks for it, its tick says when to stop.
    let w = window.downgrade();
    surface.set_wake(move || {
        let w = w.clone();
        glib::timeout_add_local(TICK, move || {
            let Some(window) = w.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let more = TREES.with(|t| match t.try_borrow() {
                Ok(t) => t
                    .iter()
                    .find(|e| e.window.upgrade().as_ref() == Some(&window))
                    .is_some_and(|e| e.surface.tick()),
                // In use right now: try again on the next tick.
                Err(_) => true,
            });
            if more {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    });
    release_with(window);
    Entry {
        window: window.downgrade(),
        kind,
        surface,
        held,
    }
}

/// Sends `ev` to the page now in the window (a page made again after a web
/// process death is a new view in the same window).
fn emit(host: &std::rc::Weak<Host>, window: &glib::WeakRef<gtk4::Window>, ev: &Event) {
    if let (Some(host), Some(w)) = (host.upgrade(), window.upgrade())
        && let Some(v) = host.view_in(&w)
    {
        view::emit(&v, ev);
    }
}

/// Answers invoke `request_id` on `window`'s tree: refused.
fn refuse(window: &glib::WeakRef<gtk4::Window>, request_id: u64) {
    let Some(window) = window.upgrade() else {
        return;
    };
    TREES.with(|t| {
        let Ok(mut t) = t.try_borrow_mut() else {
            // In use: the invoke runs out of time and is answered FAILED.
            return;
        };
        if let Some(e) = t
            .iter_mut()
            .find(|e| e.window.upgrade().as_ref() == Some(&window))
        {
            e.surface.page_result(PapPageResult {
                request_id,
                status: PapInvokeStatus::Refused,
                result_seq: 0,
                undo_token: None,
                message: Some(SEE_ONLY.to_owned()),
            });
        }
    });
}

/// `window`'s tree goes when it is destroyed.
fn release_with(window: &gtk4::Window) {
    let new = HOOKED.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|w| w.upgrade().is_some());
        if f.iter().any(|w| w.upgrade().as_ref() == Some(window)) {
            return false;
        }
        f.push(window.downgrade());
        true
    });
    if new {
        window.connect_destroy(release);
    }
}
