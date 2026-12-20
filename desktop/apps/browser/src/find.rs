//! Find in page (Task 45d), with WebKit's `FindController`: the matches are
//! highlighted by WebKit (drawn by the browser, not written into the page),
//! and the find bar shows how many there are.

use std::cell::RefCell;
use std::rc::Rc;

use pikko_app_bridge::FindView;
use webkit6::FindOptions;
use webkit6::prelude::*;

use crate::window::Browser;

/// At most this many matches are counted and highlighted.
const MAX_MATCHES: u32 = 1000;

#[derive(Default)]
pub struct Find {
    bar: RefCell<Option<FindView>>,
}

impl Find {
    pub fn view(&self) -> Option<FindView> {
        self.bar.borrow().clone()
    }
}

fn options(backwards: bool) -> u32 {
    let mut o = FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND;
    if backwards {
        o |= FindOptions::BACKWARDS;
    }
    o.bits()
}

/// Watches one tab's find controller (every tab's view gets one; only the
/// front tab is ever searched).
pub fn attach(b: &Rc<Browser>, view: &webkit6::WebView) {
    let Some(fc) = view.find_controller() else {
        return;
    };
    let weak = Rc::downgrade(b);
    fc.connect_counted_matches(move |_, n| {
        if let Some(b) = weak.upgrade() {
            if let Some(bar) = b.find.bar.borrow_mut().as_mut() {
                bar.count = n;
            }
            b.emit_state();
        }
    });
    let weak = Rc::downgrade(b);
    fc.connect_found_text(move |_, _| {
        if let Some(b) = weak.upgrade() {
            if let Some(bar) = b.find.bar.borrow_mut().as_mut() {
                bar.found = true;
            }
            b.emit_state();
        }
    });
    let weak = Rc::downgrade(b);
    fc.connect_failed_to_find_text(move |_| {
        if let Some(b) = weak.upgrade() {
            if let Some(bar) = b.find.bar.borrow_mut().as_mut() {
                bar.found = false;
                bar.count = 0;
            }
            b.emit_state();
        }
    });
}

/// Opens the find bar (empty).
pub fn open(b: &Rc<Browser>) {
    let mut bar = b.find.bar.borrow_mut();
    if bar.is_none() {
        *bar = Some(FindView {
            text: String::new(),
            count: 0,
            found: true,
        });
    }
}

/// Finds `text`: the same text again goes to the next match (or the one
/// before); new text starts a new search and counts the matches. Empty text
/// closes the bar and takes the highlights away.
pub fn search(b: &Rc<Browser>, text: &str, backwards: bool) {
    let Some(fc) = b.page().and_then(|p| p.find_controller()) else {
        return;
    };
    if text.is_empty() {
        close(b);
        b.emit_state();
        return;
    }
    let same = b.find.view().is_some_and(|v| v.text == text) && fc.search_text().is_some();
    if same {
        if backwards {
            fc.search_previous();
        } else {
            fc.search_next();
        }
        return;
    }
    *b.find.bar.borrow_mut() = Some(FindView {
        text: text.to_owned(),
        count: 0,
        found: true,
    });
    fc.count_matches(text, options(false), MAX_MATCHES);
    fc.search(text, options(backwards), MAX_MATCHES);
    b.emit_state();
}

/// Closes the find bar (a new page, or the person closed it).
pub fn close(b: &Rc<Browser>) {
    if b.find.bar.borrow_mut().take().is_some()
        && let Some(fc) = b.page().and_then(|p| p.find_controller())
    {
        fc.search_finish();
    }
}
