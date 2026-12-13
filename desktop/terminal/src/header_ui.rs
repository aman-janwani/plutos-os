//! The header row of a block: its command, folder, branch, time and how it went, with a
//! fold button, a copy button and a save button.
//!
//! The words (folder, branch, time, status) are chips drawn on the command's row by the layer
//! (`blocks_ui.rs`). The buttons are real widgets in the gutter left of the terminal, one set
//! per block on screen, so they never sit over the text and the terminal keeps every click and
//! key. Each button has a name and a tooltip with its key; the same actions have keys of their
//! own (Ctrl+Shift+K copy, Ctrl+Shift+S save, Ctrl+Shift+H fold) and a row in the block's
//! action bar, so nothing needs the pointer.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use pikko_apps_core::term::blocks::{Header, header};
use pikko_apps_core::term::saved::suggested_name;
use vte4::prelude::*;

use crate::pane::Pane;

pub struct HeaderRow {
    pub root: gtk4::Box,
    fold: gtk4::Button,
    y: Cell<i32>,
    key: RefCell<String>,
}

fn icon_button(icon: &str) -> gtk4::Button {
    let b = gtk4::Button::from_icon_name(icon);
    b.add_css_class("flat");
    b.add_css_class("pikko-hdr-btn");
    b.set_focus_on_click(false);
    b
}

impl HeaderRow {
    fn new(pane: Weak<Pane>, id: u64) -> HeaderRow {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        root.add_css_class("pikko-hdr");
        let fold = icon_button("pan-down-symbolic");
        let copy = icon_button("edit-copy-symbolic");
        let save = icon_button("bookmark-new-symbolic");
        copy.set_tooltip_text(Some("Copy the command (Ctrl+Shift+K)"));
        save.set_tooltip_text(Some("Save the command with a name (Ctrl+Shift+S)"));
        let on = |b: &gtk4::Button, f: fn(&Rc<Pane>, u64)| {
            let weak = pane.clone();
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    f(&p, id);
                    p.term.grab_focus();
                }
            });
        };
        on(&fold, |p, id| p.fold_block(id));
        on(&copy, |p, id| {
            p.select_block_id(id);
            p.copy_block_command();
        });
        on(&save, |p, id| {
            p.select_block_id(id);
            p.save_block_command();
        });
        root.append(&fold);
        root.append(&copy);
        root.append(&save);
        HeaderRow {
            root,
            fold,
            y: Cell::new(i32::MIN),
            key: RefCell::new(String::new()),
        }
    }

    fn update(&self, hdr: &Header, collapsed: bool, foldable: bool) {
        let key = format!("{}|{collapsed}|{foldable}", hdr.spoken());
        if *self.key.borrow() == key {
            return;
        }
        let word = if collapsed { "Show" } else { "Hide" };
        self.fold.set_icon_name(if collapsed {
            "pan-end-symbolic"
        } else {
            "pan-down-symbolic"
        });
        self.fold.set_sensitive(foldable);
        self.fold.set_tooltip_text(Some(&if foldable {
            format!("{word} the output (Ctrl+Shift+H)")
        } else {
            "No output to hide".to_string()
        }));
        self.fold
            .update_property(&[gtk4::accessible::Property::Label(&format!(
                "{word} the output of {}",
                hdr.command
            ))]);
        self.root
            .update_property(&[gtk4::accessible::Property::Label(&format!(
                "Header of the block: {}",
                hdr.spoken()
            ))]);
        *self.key.borrow_mut() = key;
    }

    /// The words the header carries, for the test hooks.
    #[cfg(feature = "test-hooks")]
    pub fn spoken(&self) -> String {
        self.key
            .borrow()
            .split('|')
            .next()
            .unwrap_or("")
            .to_string()
    }
}

impl Pane {
    /// Puts each visible command block's buttons beside its row, and drops the rest.
    pub fn sync_headers(&self) {
        let m = &self.marks;
        if !m.spacer.is_visible() {
            return;
        }
        let Some(adj) = self.term.vadjustment() else {
            return;
        };
        let ch = self.term.char_height() as f64;
        if ch <= 0.0 {
            return;
        }
        let me = self.me.borrow().clone();
        let top = adj.value();
        let height = f64::from(m.spacer.height());
        let home = gtk4::glib::home_dir();
        let home = home.to_string_lossy().into_owned();
        let book = m.book.borrow();
        let mut rows = m.header_rows.borrow_mut();
        let mut live: Vec<u64> = Vec::new();
        for (i, b) in book.blocks().iter().enumerate() {
            if !b.is_command() {
                continue;
            }
            let y = ((b.prompt as f64 - top) * ch).round();
            if y < -ch || y > height {
                continue;
            }
            live.push(b.id);
            let hdr = header(b, Some(&home));
            let row = rows.entry(b.id).or_insert_with(|| {
                let r = HeaderRow::new(me.clone(), b.id);
                m.header_fixed.put(&r.root, 2.0, y);
                r.y.set(y as i32);
                r
            });
            row.update(&hdr, b.collapsed, book.output_lines(i) > 0);
            if row.y.get() != y as i32 {
                m.header_fixed.move_(&row.root, 2.0, y);
                row.y.set(y as i32);
            }
        }
        rows.retain(|id, r| {
            let keep = live.contains(id);
            if !keep {
                m.header_fixed.remove(&r.root);
            }
            keep
        });
    }

    /// Selects the block with this id (it stays selected until Done).
    pub fn select_block_id(&self, id: u64) {
        {
            let mut book = self.marks.book.borrow_mut();
            let i = book.blocks().iter().position(|b| b.id == id);
            book.select(i);
        }
        self.marks.layer.queue_draw();
        self.sync_toolbar();
    }

    /// The fold button of a block's header.
    pub fn fold_block(self: &Rc<Self>, id: u64) {
        self.select_block_id(id);
        self.toggle_fold();
    }

    /// Ctrl+Shift+H and the buttons: hides or shows the selected block's output. The terminal
    /// keeps the text (and a search still finds it); the layer covers the rows.
    pub fn toggle_fold(self: &Rc<Self>) {
        let m = &self.marks;
        let target = m.book.borrow().target();
        let Some(i) = target else {
            self.say("There is no block to hide the output of.");
            return;
        };
        let (now, lines) = {
            let mut book = m.book.borrow_mut();
            let lines = book.output_lines(i);
            (book.toggle_collapsed(i), lines)
        };
        if lines == 0 {
            self.say("That command has no output to hide.");
        } else if now {
            self.say(&format!("Output hidden ({lines} lines)."));
        } else {
            self.say("Output shown.");
        }
        m.layer.queue_draw();
        self.sync_toolbar();
    }

    /// Ctrl+Shift+S and the buttons: asks for a name, then keeps the block's command.
    pub fn save_block_command(self: &Rc<Self>) {
        let cmd = {
            let book = self.marks.book.borrow();
            book.target().map(|i| book.blocks()[i].command.clone())
        };
        let Some(cmd) = cmd.filter(|c| !c.is_empty()) else {
            self.say("There is no command to save.");
            return;
        };
        let Some(win) = self
            .term
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok())
        else {
            return;
        };
        let weak = self.me.borrow().clone();
        crate::saved_ui::edit_dialog(
            &self.ctx,
            &win,
            None,
            &suggested_name(&cmd),
            &cmd,
            move || {
                if let Some(p) = weak.upgrade() {
                    p.term.grab_focus();
                }
            },
        );
    }

    /// The headers' words in block order, for the test hooks.
    #[cfg(feature = "test-hooks")]
    pub fn header_words(&self) -> Vec<(u64, String)> {
        let mut v: Vec<(u64, String)> = self
            .marks
            .header_rows
            .borrow()
            .iter()
            .map(|(id, r)| (*id, r.spoken()))
            .collect();
        v.sort_by_key(|(id, _)| *id);
        v
    }
}
