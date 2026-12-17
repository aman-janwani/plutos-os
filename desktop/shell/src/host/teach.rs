//! The teach layer's side of the host (PAP Task 31): the marks the input
//! helper sent (`TeachMarks`), one layer per screen while there are any,
//! and hiding them for each picture the helper takes (`TeachHide`). The
//! surface is `crate::surfaces::teach`; parsing the marks and choosing each
//! screen's is `pikko_shell_core::teach`.
//!
//! Hiding: `TeachHide` unmaps every teach layer that is on screen and closes
//! any whose page is still loading (it would show itself when loaded), then
//! answers when the layer comes back ([`HIDE_FOR`] from now, in Unix
//! milliseconds). The helper waits one frame and copies the screen well
//! before then. Marks sent meanwhile are kept, and drawn when it is over.

use std::rc::Rc;
use std::time::{Instant, SystemTime};

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use pikko_bridge::{Event, Surface, TeachMark, TeachRect};
use pikko_shell_core::teach::{HIDE_FOR, for_screen, unix_ms};

use super::{Host, current_monitors, layer};
use crate::surfaces::teach;

/// What the teach layer shows now.
#[derive(Default)]
pub struct TeachState {
    marks: Vec<TeachMark>,
    /// Hidden for a picture until then; the timer that shows it again.
    hidden: Option<(Instant, glib::SourceId)>,
    /// The layers hidden for the picture, shown again after it.
    parked: Vec<glib::WeakRef<gtk4::Window>>,
}

impl TeachState {
    fn hidden_now(&self) -> bool {
        self.hidden
            .as_ref()
            .is_some_and(|(until, _)| Instant::now() < *until)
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
    /// `TeachMarks`: these marks replace the ones drawn; none clears them.
    pub fn teach_marks(self: &Rc<Self>, marks: Vec<TeachMark>) {
        self.teach.borrow_mut().marks = marks;
        self.teach_sync(&current_monitors());
    }

    /// The teach layers follow the marks and the screens: none without
    /// marks; otherwise one per screen in `current`, each told the marks
    /// that touch its screen. While a picture hides the layer, only the
    /// marks are passed on; the layers open and show when it is over.
    pub(super) fn teach_sync(self: &Rc<Self>, current: &[gdk::Monitor]) {
        if self.teach.borrow().marks.is_empty() {
            self.close_all(Surface::Teach);
            return;
        }
        let gone: Vec<gtk4::Window> = self
            .teach_windows()
            .into_iter()
            .filter(|w| !layer::layer_monitor(w).is_some_and(|m| current.contains(&m)))
            .collect();
        for w in gone {
            w.close();
        }
        let hidden = self.teach.borrow().hidden_now();
        if !hidden {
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
        for w in self.teach_windows() {
            self.teach_send(&w);
        }
        if !hidden {
            let parked = std::mem::take(&mut self.teach.borrow_mut().parked);
            for w in parked.iter().filter_map(glib::WeakRef::upgrade) {
                w.set_visible(true);
            }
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
        let marks = for_screen(&self.teach.borrow().marks, screen_of(&monitor));
        self.emit_to_window(window, &Event::TeachMarks { marks });
    }

    fn teach_windows(&self) -> Vec<gtk4::Window> {
        self.open
            .borrow()
            .iter()
            .filter(|o| o.surface == Surface::Teach)
            .map(|o| o.window.clone())
            .collect()
    }

    /// `TeachHide`: hides every teach layer for one picture and says until
    /// when (Unix milliseconds), or 0 when nothing is drawn. Asked again
    /// while hidden, the time is pushed back.
    pub fn teach_hide(self: &Rc<Self>) -> u64 {
        let windows = self.teach_windows();
        if self.teach.borrow().marks.is_empty() && windows.is_empty() {
            return 0;
        }
        for w in windows {
            if w.is_mapped() {
                w.set_visible(false);
                self.teach.borrow_mut().parked.push(w.downgrade());
            } else if !self
                .teach
                .borrow()
                .parked
                .iter()
                .any(|p| p.upgrade().as_ref() == Some(&w))
            {
                // Still loading: it would show itself once loaded.
                w.close();
            }
        }
        // The compositor has the unmap before the helper hears back.
        if let Some(d) = gdk::Display::default() {
            d.flush();
        }
        let until = Instant::now() + HIDE_FOR;
        let host = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(HIDE_FOR, move || {
            if let Some(host) = host.upgrade() {
                // This timer is done; forget it rather than remove it.
                host.teach.borrow_mut().hidden = None;
                host.teach_sync(&current_monitors());
            }
        });
        if let Some((_, old)) = self.teach.borrow_mut().hidden.replace((until, timer)) {
            old.remove();
        }
        unix_ms(SystemTime::now() + HIDE_FOR)
    }

    /// The session's bar went away: its marks go with it (nothing follows
    /// their nodes any more).
    pub(super) fn teach_session_over(self: &Rc<Self>) {
        if !self.teach.borrow().marks.is_empty() {
            self.teach_marks(Vec::new());
        }
    }
}
