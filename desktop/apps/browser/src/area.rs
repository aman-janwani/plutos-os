//! The page area: the front tab's view, placed over the chrome at the
//! rectangle the chrome reports (its page area), clamped into the window
//! every time the window is laid out. The chrome only says where; it never
//! reaches the page.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use pikko_bridge::Rect;
use pikko_web_host::slots::clamp;

#[derive(Default)]
struct Inner {
    view: Option<gtk4::Widget>,
    /// What the chrome asked for (before clamping); `None` until it says.
    want: Option<Rect>,
}

/// The one page shown over one overlay. Cheap to clone.
#[derive(Clone)]
pub struct PageArea {
    overlay: gtk4::Overlay,
    inner: Rc<RefCell<Inner>>,
}

impl PageArea {
    /// Takes over placing the overlay's overlay children (the chrome is the
    /// overlay's main child).
    pub fn new(overlay: &gtk4::Overlay) -> PageArea {
        let inner: Rc<RefCell<Inner>> = Rc::default();
        let i = inner.clone();
        overlay.connect_get_child_position(move |overlay, child| {
            let inner = i.borrow();
            if inner.view.as_ref() != Some(child) {
                return None;
            }
            let r = clamp(inner.want?, overlay.width(), overlay.height());
            Some(gdk::Rectangle::new(
                r.x,
                r.y,
                r.width.try_into().unwrap_or(1),
                r.height.try_into().unwrap_or(1),
            ))
        });
        PageArea {
            overlay: overlay.clone(),
            inner,
        }
    }

    /// Shows `view` in the page area, in place of the one shown before. It
    /// stays hidden until the chrome has said where the area is.
    pub fn show(&self, view: &impl IsA<gtk4::Widget>) {
        let view = view.as_ref().clone();
        let mut inner = self.inner.borrow_mut();
        if inner.view.as_ref() == Some(&view) {
            return;
        }
        if let Some(old) = inner.view.take() {
            self.overlay.remove_overlay(&old);
        }
        view.set_halign(gtk4::Align::Fill);
        view.set_valign(gtk4::Align::Fill);
        view.set_visible(inner.want.is_some());
        self.overlay.add_overlay(&view);
        inner.view = Some(view);
        drop(inner);
        self.overlay.queue_resize();
    }

    /// Takes the page away (it stays alive in the caller).
    pub fn clear(&self) {
        if let Some(old) = self.inner.borrow_mut().view.take() {
            self.overlay.remove_overlay(&old);
        }
    }

    /// The chrome's page area moved or changed size.
    pub fn set_rect(&self, rect: Rect) {
        let mut inner = self.inner.borrow_mut();
        inner.want = Some(rect);
        if let Some(v) = &inner.view {
            v.set_visible(true);
        }
        drop(inner);
        self.overlay.queue_resize();
    }

    /// What the chrome last asked for.
    pub fn wanted(&self) -> Option<Rect> {
        self.inner.borrow().want
    }

    /// Where the page is now, in the window's pixels, after clamping; `None`
    /// while nothing is shown.
    pub fn placed(&self) -> Option<Rect> {
        let inner = self.inner.borrow();
        let view = inner.view.as_ref().filter(|v| v.is_visible())?;
        let b = view.compute_bounds(&self.overlay)?;
        Some(Rect {
            x: b.x().round() as i32,
            y: b.y().round() as i32,
            width: b.width().round().max(0.0) as u32,
            height: b.height().round().max(0.0) as u32,
        })
    }
}
