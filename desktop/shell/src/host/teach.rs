//! The teach layer's side of the host (PAP Task 31): the marks the input
//! helper sent (`TeachMarks`), one layer per screen while there are any,
//! and hiding them for each picture the helper takes (`TeachHide`). The
//! surface is `crate::surfaces::teach`; parsing the marks and choosing each
//! screen's is `pikko_shell_core::teach`.
//!
//! - **Only in a session.** Marks are taken only while a session shows its
//!   bar or a look its dot, and go when both are gone (the bar's `hidden`,
//!   the watchdog's too), so they never outlive the helper.
//! - **Never over Plutos's own surfaces.** While a system prompt is open
//!   (a polkit or keyring card, the Wi-Fi password card) every teach layer
//!   is off screen, and a mark that would draw over a protected rectangle
//!   (an approval card, the bar, a banner) is left out.
//! - **Hidden for pictures.** `TeachHide` unmaps every teach layer that is
//!   on screen and closes any whose page is still loading (it would show
//!   itself when loaded); the compositor has the change before the answer
//!   goes (a round trip). It answers when the layer comes back at the
//!   latest ([`HIDE_FOR`](pikko_shell_core::teach::HIDE_FOR), in Unix
//!   milliseconds). The helper waits one frame, copies the screen, and says
//!   `TeachShow`, which brings the marks back at once. Marks sent meanwhile
//!   are kept, and drawn when it is over.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Instant, SystemTime};

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use pikko_bridge::{Event, Surface, TeachMark, TeachRect};
use pikko_shell_core::teach::{
    HideAction, TeachError, for_screen, hold_until, marks_allowed, on_hide, show_ends, unix_ms,
};

use super::{Host, current_monitors, layer};
use crate::surfaces::teach;

thread_local! {
    /// The host, for the prompts' hook (they have no host of their own).
    static HOST: RefCell<Weak<Host>> = const { RefCell::new(Weak::new()) };
}

/// A system prompt opened or closed: the teach layers follow (off screen
/// while any is open). Called by the prompts; does nothing without marks.
pub fn prompts_changed() {
    let Some(host) = HOST.with(|h| h.borrow().upgrade()) else {
        return;
    };
    // At once, so no mark stays over a prompt that just mapped; on the next
    // turn of the main loop only if the host is in the middle of something.
    let free = host.teach.try_borrow_mut().is_ok() && host.open.try_borrow_mut().is_ok();
    if free {
        host.teach_sync(&current_monitors());
    } else {
        glib::idle_add_local_once(|| {
            if let Some(host) = HOST.with(|h| h.borrow().upgrade()) {
                host.teach_sync(&current_monitors());
            }
        });
    }
}

/// Whether a system prompt is open now.
fn prompt_open() -> bool {
    crate::dbus_shell::system_prompt_open()
        || crate::native::secret_prompt::current().is_some_and(|w| w.is_mapped())
        || crate::native::prompt::current().is_some_and(|w| w.is_mapped())
}

/// What the teach layer shows now.
#[derive(Default)]
pub struct TeachState {
    marks: Vec<TeachMark>,
    /// Hidden for a picture until then; the timer that shows it again.
    /// (Its end as `TeachHide` said it, in Unix milliseconds: `TeachShow`
    /// names the hold it ends.)
    hidden: Option<(Instant, u64, glib::SourceId)>,
    /// The layers taken off screen (for a picture or a prompt), shown again
    /// after it.
    parked: Vec<glib::WeakRef<gtk4::Window>>,
}

impl TeachState {
    fn hidden_now(&self) -> bool {
        self.hidden
            .as_ref()
            .is_some_and(|(until, _, _)| Instant::now() < *until)
    }

    fn is_parked(&self, w: &gtk4::Window) -> bool {
        self.parked.iter().any(|p| p.upgrade().as_ref() == Some(w))
    }
}

/// `monitor`'s place in layout points.
fn screen_of(monitor: &gdk::Monitor) -> TeachRect {
    let g = monitor.geometry();
    TeachRect {
        x: f64::from(g.x()),
        y: f64::from(g.y()),
        w: f64::from(g.width()),
        h: f64::from(g.height()),
    }
}

impl Host {
    /// The marks held now, in screen points (test hooks, PAP Task 32).
    #[cfg(feature = "test-hooks")]
    pub fn teach_marks_now(&self) -> Vec<TeachMark> {
        self.teach.borrow().marks.clone()
    }

    /// `TeachMarks`: these marks replace the ones drawn; none clears them.
    /// Marks with no session or look on are refused.
    pub fn teach_marks(self: &Rc<Self>, marks: Vec<TeachMark>) -> Result<(), TeachError> {
        if !marks.is_empty() && !marks_allowed(self.cc.borrow().view()) {
            return Err(TeachError::NoSession);
        }
        HOST.with(|h| *h.borrow_mut() = Rc::downgrade(self));
        self.teach.borrow_mut().marks = marks;
        self.teach_sync(&current_monitors());
        Ok(())
    }

    /// The teach layers follow the marks, the screens and the prompts: none
    /// without marks; otherwise one per screen in `current`, each told the
    /// marks that touch its screen. While a picture or a prompt keeps the
    /// layer off screen, only the marks are passed on; the layers open and
    /// show when it is over.
    pub(super) fn teach_sync(self: &Rc<Self>, current: &[gdk::Monitor]) {
        if self.teach.borrow().marks.is_empty() {
            for w in self.teach_windows() {
                self.teach_drop(&w);
            }
            self.teach.borrow_mut().parked.clear();
            return;
        }
        let gone: Vec<gtk4::Window> = self
            .teach_windows()
            .into_iter()
            .filter(|w| !layer::layer_monitor(w).is_some_and(|m| current.contains(&m)))
            .collect();
        for w in gone {
            self.teach_drop(&w);
        }
        let prompt = prompt_open();
        if prompt {
            self.teach_park_all();
        }
        let off = prompt || self.teach.borrow().hidden_now();
        if !off {
            for monitor in current {
                let has = self
                    .teach_windows()
                    .iter()
                    .any(|w| layer::layer_monitor(w).as_ref() == Some(monitor));
                if has {
                    continue;
                }
                let g = monitor.geometry();
                let window = self.open_web(
                    Surface::Teach,
                    &teach::spec(monitor),
                    (g.width().max(1), g.height().max(1)),
                    "",
                );
                // Clicks pass through from the first frame, before the page
                // has loaded (until a window has input rectangles, the whole
                // of it takes clicks).
                layer::set_input_rects(&window, &[]);
            }
        }
        self.teach_refresh();
        if !off {
            let parked = std::mem::take(&mut self.teach.borrow_mut().parked);
            for w in parked.iter().filter_map(glib::WeakRef::upgrade) {
                w.set_visible(true);
            }
        }
    }

    /// Every teach layer gets its screen's marks again (the protected
    /// rectangles moved: a card came or went).
    pub(super) fn teach_refresh(&self) {
        if self.teach.borrow().marks.is_empty() {
            return;
        }
        for w in self.teach_windows() {
            self.teach_send(&w);
        }
    }

    /// A teach layer's page is ready: it gets its screen's marks.
    pub(super) fn teach_ready(&self, window: &gtk4::Window) {
        self.teach_send(window);
    }

    fn teach_send(&self, window: &gtk4::Window) {
        let Some(monitor) = layer::layer_monitor(window) else {
            return;
        };
        let protected: Vec<TeachRect> = self
            .protected_snapshot()
            .rects
            .iter()
            .map(|p| TeachRect {
                x: p.rect.x,
                y: p.rect.y,
                w: p.rect.w,
                h: p.rect.h,
            })
            .collect();
        let screen = screen_of(&monitor);
        let marks = for_screen(&self.teach.borrow().marks, screen, &protected);
        // The page measures each note it draws against these (its own
        // points) and hides one that would touch them.
        let keep_clear = protected
            .iter()
            .filter(|p| {
                p.x < screen.x + screen.w
                    && screen.x < p.x + p.w
                    && p.y < screen.y + screen.h
                    && screen.y < p.y + p.h
            })
            .map(|p| TeachRect {
                x: p.x - screen.x,
                y: p.y - screen.y,
                ..*p
            })
            .collect();
        self.emit_to_window(window, &Event::TeachMarks { marks, keep_clear });
    }

    /// Closes a teach layer for good, loaded or not. (`close()` does
    /// nothing to a window that was never shown, and its page would show it
    /// once loaded; so it is destroyed, and forgotten here.)
    fn teach_drop(&self, w: &gtk4::Window) {
        self.open.borrow_mut().retain(|o| &o.window != w);
        w.destroy();
    }

    fn teach_windows(&self) -> Vec<gtk4::Window> {
        self.open
            .borrow()
            .iter()
            .filter(|o| o.surface == Surface::Teach)
            .map(|o| o.window.clone())
            .collect()
    }

    /// Takes every teach layer off screen: one on screen is hidden (and
    /// shown again later), one still loading is closed (it would show
    /// itself once loaded; it is opened again later). Then a round trip to
    /// the compositor, so it has the change before anyone hears.
    fn teach_park_all(&self) {
        for w in self.teach_windows() {
            let parked = self.teach.borrow().is_parked(&w);
            match on_hide(w.is_mapped(), parked) {
                HideAction::Park => {
                    w.set_visible(false);
                    if !parked {
                        self.teach.borrow_mut().parked.push(w.downgrade());
                    }
                }
                HideAction::Close => self.teach_drop(&w),
                HideAction::Keep => {}
            }
        }
        if let Some(d) = gdk::Display::default() {
            d.sync();
        }
    }

    /// `TeachHide`: hides every teach layer for one picture and says until
    /// when (Unix milliseconds), or 0 when nothing is drawn. Asked again
    /// while hidden, the end is pushed back, never forward.
    pub fn teach_hide(self: &Rc<Self>) -> u64 {
        if self.teach.borrow().marks.is_empty() && self.teach_windows().is_empty() {
            return 0;
        }
        self.teach_park_all();
        let now = Instant::now();
        let prev = self.teach.borrow().hidden.as_ref().map(|(u, _, _)| *u);
        let until = hold_until(prev, now);
        let until_ms = unix_ms(SystemTime::now() + (until - now));
        let host = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(until - now, move || {
            if let Some(host) = host.upgrade() {
                // This timer is done; forget it rather than remove it.
                host.teach.borrow_mut().hidden = None;
                host.teach_sync(&current_monitors());
            }
        });
        let old = self
            .teach
            .borrow_mut()
            .hidden
            .replace((until, until_ms, timer));
        if let Some((_, _, old)) = old {
            old.remove();
        }
        until_ms
    }

    /// `TeachShow(until)`: the helper's picture is taken, so the hold that
    /// `TeachHide` answered `until` for ends now (the marks come back unless
    /// a prompt keeps them off screen). A later hide's hold (another
    /// picture) is left running.
    pub fn teach_show(self: &Rc<Self>, until_ms: u64) {
        let current = self.teach.borrow().hidden.as_ref().map(|(_, ms, _)| *ms);
        if !show_ends(current, until_ms) {
            return;
        }
        let hold = self.teach.borrow_mut().hidden.take();
        if let Some((_, _, timer)) = hold {
            timer.remove();
            self.teach_sync(&current_monitors());
        }
    }

    /// The session's bar and the look's dot are gone: the marks go with
    /// them (nothing follows their nodes any more).
    pub(super) fn teach_session_over(self: &Rc<Self>) {
        if !self.teach.borrow().marks.is_empty() {
            let _ = self.teach_marks(Vec::new());
        }
    }
}
