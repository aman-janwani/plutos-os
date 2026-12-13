//! Commands as blocks, drawn around VTE.
//!
//! VTE owns the text. A block is not a widget with its own text view: it is the run of
//! rows from one prompt to the next, known from the shell's marks (see
//! `pikko_apps_core::term::blocks`). A transparent layer above the terminal draws what
//! makes those rows read as a block: a line between blocks, an edge down the side (red
//! when the command failed), the folder, branch and status chips on the command's row,
//! and a tint on the selected block. The layer never takes a click or a key.
//!
//! The selected block gets a row of actions under the terminal (copy the command, copy the output, run it
//! again, done). A failed block gets the fix card (`fix_card.rs`) under the terminal.

use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use pikko_apps_core::term::ask::validate_suggestion;
use pikko_apps_core::term::blocks::{
    Block, BlockBook, Status, accessible_name, duration_text, folder_label, status_text,
};
use pikko_apps_core::term::fixhint::{fix_question, local_hint};
use vte4::prelude::*;

use crate::ask;
use crate::fix_card::FixActions;
use crate::input_bar::InputMode;
use crate::marks_ui::{GUTTER_WIDTH, Phase};
use crate::pane::Pane;

/// What a button in the action bar does to the pane.
type BarAction = Rc<dyn Fn(&Rc<Pane>)>;

const RED: (f64, f64, f64) = (0.89, 0.29, 0.29);
const GREEN: (f64, f64, f64) = (0.31, 0.72, 0.5);
const BLUE: (f64, f64, f64) = (0.45, 0.65, 0.95);
/// Output sent to the local hint reader (never anywhere else): the end of it.
const HINT_OUTPUT_CHARS: usize = 4000;

fn high_contrast() -> bool {
    gtk4::Settings::default()
        .and_then(|s| s.gtk_theme_name())
        .is_some_and(|n| n.to_lowercase().contains("contrast"))
}

/// The line a block ends on (exclusive): the next block's prompt, else where it finished,
/// else the end of the scrollback.
fn end_line(book: &BlockBook, i: usize, upper: i64) -> i64 {
    let b = &book.blocks()[i];
    book.end_of(i, b.done_line.map_or(upper, |d| d + 1))
}

fn round_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(h / 2.0).min(w / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(
        x + r,
        y + h - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}

/// One chip, right edge at `right`; returns its left edge. Nothing is drawn when it would
/// pass `min_left`.
#[allow(clippy::too_many_arguments)]
fn draw_chip(
    cr: &gtk4::cairo::Context,
    right: f64,
    min_left: f64,
    y: f64,
    h: f64,
    text: &str,
    ink: (f64, f64, f64, f64),
    fill: (f64, f64, f64, f64),
) -> f64 {
    let Ok(ext) = cr.text_extents(text) else {
        return right;
    };
    let w = ext.x_advance() + 14.0;
    let left = right - w;
    if left < min_left {
        return right;
    }
    cr.set_source_rgba(fill.0, fill.1, fill.2, fill.3);
    round_rect(cr, left, y, w, h, h / 2.0);
    let _ = cr.fill();
    cr.set_source_rgba(ink.0, ink.1, ink.2, ink.3);
    cr.move_to(left + 7.0, y + h * 0.5 + ext.height() / 2.0 - 0.5);
    let _ = cr.show_text(text);
    left - 6.0
}

impl Pane {
    /// Builds the action row and wires the layer, the gutter click and the scroll watchers.
    pub fn wire_blocks(self: &Rc<Self>, integration: bool) {
        let m = &self.marks;
        self.input.root.set_visible(integration);

        let weak = Rc::downgrade(self);
        m.layer.set_draw_func(move |da, cr, w, h| {
            if let Some(p) = weak.upgrade() {
                p.draw_layer(da, cr, w, h);
            }
        });
        if let Some(adj) = self.term.vadjustment() {
            for connect in [0, 1] {
                let weak = Rc::downgrade(self);
                let f = move |_: &gtk4::Adjustment| {
                    if let Some(p) = weak.upgrade() {
                        p.marks.layer.queue_draw();
                        p.sync_toolbar();
                    }
                };
                if connect == 0 {
                    adj.connect_value_changed(f);
                } else {
                    adj.connect_changed(f);
                }
            }
        }

        // A click in the left column selects the block on that row.
        m.spacer.set_vexpand(true);
        let click = gtk4::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, _, y| {
            if let Some(p) = weak.upgrade() {
                p.select_at_y(y);
            }
        });
        m.spacer.add_controller(click);

        // The action bar.
        let tb = &m.toolbar;
        tb.set_margin_start(8);
        tb.set_margin_end(8);
        tb.set_margin_top(2);
        tb.set_margin_bottom(2);
        tb.add_css_class("pikko-block-bar");
        tb.set_visible(false);
        tb.set_widget_name("pikko-block-bar");
        m.toolbar_name.add_css_class("caption");
        m.toolbar_name
            .set_ellipsize(gtk4::pango::EllipsizeMode::End);
        m.toolbar_name.set_xalign(0.0);
        m.toolbar_name.set_hexpand(true);
        m.toolbar_name.set_max_width_chars(60);
        m.toolbar_name.set_margin_start(8);
        m.toolbar_name.set_margin_end(4);
        tb.append(&m.toolbar_name);
        let mk = |label: &str, tip: &str, f: BarAction| {
            let b = gtk4::Button::with_label(label);
            b.add_css_class("flat");
            b.set_tooltip_text(Some(tip));
            b.set_focus_on_click(false);
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                    p.term.grab_focus();
                }
            });
            tb.append(&b);
        };
        mk(
            "Copy command",
            "Copy the command (Ctrl+Shift+K)",
            Rc::new(|p: &Rc<Pane>| p.copy_block_command()),
        );
        mk(
            "Copy output",
            "Copy the output (Ctrl+Shift+Y)",
            Rc::new(|p: &Rc<Pane>| p.copy_last_output()),
        );
        mk(
            "Run again",
            "Run the command again (Ctrl+Shift+R)",
            Rc::new(|p: &Rc<Pane>| p.rerun_block()),
        );
        mk(
            "Save",
            "Save the command with a name (Ctrl+Shift+S)",
            Rc::new(|p: &Rc<Pane>| p.save_block_command()),
        );
        mk(
            "Hide / show output",
            "Hide or show the output (Ctrl+Shift+H)",
            Rc::new(|p: &Rc<Pane>| p.toggle_fold()),
        );
        mk(
            "Done",
            "Let go of this block",
            Rc::new(|p: &Rc<Pane>| p.deselect_block()),
        );

        // The fix card and the Command/Ask switch hand the keyboard back to the terminal.
        let term = self.term.clone();
        self.fix.set_on_dismiss(move || {
            term.grab_focus();
        });
        let term = self.term.clone();
        self.input.set_on_mode(move |_| {
            term.grab_focus();
        });
    }

    /// The text the input bar shows: where the shell is, and its branch.
    pub fn refresh_context(&self) {
        let m = &self.marks;
        let home = gtk4::glib::home_dir();
        let home = home.to_string_lossy();
        let folder = m
            .shell_cwd
            .borrow()
            .as_deref()
            .map(|c| folder_label(c, Some(&home)));
        let branch = m.shell_branch.borrow().clone();
        self.input.set_context(folder.as_deref(), branch.as_deref());
        self.input.set_ask_available(ask::assistant_available());
    }

    fn select_at_y(&self, y: f64) {
        let Some(adj) = self.term.vadjustment() else {
            return;
        };
        let ch = self.term.char_height() as f64;
        if ch <= 0.0 {
            return;
        }
        self.select_block_at((adj.value() + y / ch).floor() as i64);
    }

    /// Selects the block that owns `line` (nothing when it did not run a command).
    pub fn select_block_at(&self, line: i64) {
        {
            let mut book = self.marks.book.borrow_mut();
            let i = book
                .index_at(line)
                .filter(|&i| book.blocks()[i].is_command());
            book.select(i);
        }
        self.marks.layer.queue_draw();
        self.sync_toolbar();
    }

    pub fn deselect_block(&self) {
        self.marks.book.borrow_mut().clear_selection();
        self.marks.layer.queue_draw();
        self.sync_toolbar();
    }

    /// Shows the action row for the selected block (or hides it).
    pub fn sync_toolbar(&self) {
        let m = &self.marks;
        self.sync_headers();
        let book = m.book.borrow();
        let Some(b) = book.selected() else {
            m.toolbar.set_visible(false);
            return;
        };
        let name = accessible_name(b);
        m.toolbar_name.set_text(&if b.command.is_empty() {
            "Command".to_string()
        } else {
            b.command.clone()
        });
        m.toolbar
            .update_property(&[gtk4::accessible::Property::Label(&format!(
                "Actions for the block: {name}"
            ))]);
        m.toolbar.set_visible(true);
    }

    fn draw_layer(&self, da: &gtk4::DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32) {
        let Some(adj) = self.term.vadjustment() else {
            return;
        };
        let ch = self.term.char_height() as f64;
        let cw = self.term.char_width() as f64;
        if ch <= 0.0 || cw <= 0.0 {
            return;
        }
        let (w, h) = (f64::from(w), f64::from(h));
        let top = adj.value();
        let upper = adj.upper().round() as i64;
        let cols = self.term.column_count();
        let fg = da.color();
        let (fr, fgc, fb) = (
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
        );
        let hc = high_contrast();
        let gw = f64::from(GUTTER_WIDTH);
        let home = gtk4::glib::home_dir();
        let home = home.to_string_lossy().into_owned();

        cr.select_font_face(
            "sans-serif",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        let book = self.marks.book.borrow();
        let selected = book.selected().map(|b| b.id);
        for (i, b) in book.blocks().iter().enumerate() {
            if !b.is_command() {
                continue;
            }
            let y0 = (b.prompt as f64 - top) * ch;
            let y1 = (end_line(&book, i, upper) as f64 - top) * ch;
            if y1 < 0.0 || y0 > h {
                continue;
            }
            let is_sel = selected == Some(b.id);
            let status = b.status();
            let (er, eg, eb) = match status {
                Status::Failed(_) => RED,
                Status::Running => BLUE,
                _ => GREEN,
            };

            // A line between blocks, a little above the prompt row.
            if i > 0 {
                let a = if hc { 0.9 } else { 0.22 };
                cr.set_source_rgba(fr, fgc, fb, a);
                cr.set_line_width(1.0);
                cr.move_to(gw, y0.floor() + 0.5);
                cr.line_to(w, y0.floor() + 0.5);
                let _ = cr.stroke();
            }
            // The tint of the selected block, and a failed block's faint red wash.
            if is_sel {
                cr.set_source_rgba(fr, fgc, fb, if hc { 0.18 } else { 0.08 });
                cr.rectangle(gw, y0, w - gw, y1 - y0);
                let _ = cr.fill();
            } else if b.failed() {
                cr.set_source_rgba(RED.0, RED.1, RED.2, 0.05);
                cr.rectangle(gw, y0, w - gw, y1 - y0);
                let _ = cr.fill();
            }
            // The edge down the side: red for a failure, wider and solid when selected or in
            // high contrast. Failure is also written (the code, the chip), never colour alone.
            let edge = if is_sel || hc { 5.0 } else { 3.0 };
            let alpha = if b.failed() || is_sel || hc {
                1.0
            } else {
                0.55
            };
            cr.set_source_rgba(er, eg, eb, alpha);
            cr.rectangle(gw - edge - 1.0, y0, edge, (y1 - y0).max(1.0));
            let _ = cr.fill();

            // The gutter text on the command's row, right of the header buttons: the code of
            // a failure (the chips say the rest, and the header names all of it).
            let row_y = y0;
            cr.set_font_size((ch * 0.72).max(8.0));
            if let Status::Failed(code) = status {
                let x = 80.0;
                cr.set_source_rgb(RED.0, RED.1, RED.2);
                cr.arc(x + 4.0, row_y + ch / 2.0, 3.5, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                let text = code.to_string();
                cr.move_to(x + 12.0, row_y + ch * 0.75);
                let _ = cr.show_text(&text);
            }

            // The chips, right-aligned on the command's row, only where the command leaves room.
            let typed = b.command.chars().count() as i64;
            if b.prompt_col + typed < cols - 2 {
                let min_left = gw + (b.prompt_col + typed) as f64 * cw + 16.0;
                cr.set_font_size((ch * 0.62).max(9.0));
                let chip_h = (ch * 0.82).min(22.0);
                let cy = row_y + (ch - chip_h) / 2.0;
                let ink = (fr, fgc, fb, if hc { 1.0 } else { 0.85 });
                let fill = (fr, fgc, fb, if hc { 0.3 } else { 0.12 });
                let mut right = w - 8.0;
                let words = status_text(status);
                if !words.is_empty() {
                    let (c, f) = match status {
                        Status::Failed(_) => (
                            (RED.0, RED.1, RED.2, 1.0),
                            (RED.0, RED.1, RED.2, if hc { 0.35 } else { 0.18 }),
                        ),
                        _ => ((er, eg, eb, 1.0), (er, eg, eb, 0.16)),
                    };
                    right = draw_chip(cr, right, min_left, cy, chip_h, &words, c, f);
                }
                if b.exit.is_some() {
                    right = draw_chip(
                        cr,
                        right,
                        min_left,
                        cy,
                        chip_h,
                        &duration_text(b.millis),
                        ink,
                        fill,
                    );
                }
                if let Some(br) = &b.branch {
                    right = draw_chip(cr, right, min_left, cy, chip_h, br, ink, fill);
                }
                if let Some(c) = &b.cwd {
                    let _ = draw_chip(
                        cr,
                        right,
                        min_left,
                        cy,
                        chip_h,
                        &folder_label(c, Some(&home)),
                        ink,
                        fill,
                    );
                }
            }

            // A folded block: its output rows are covered with the terminal's own background
            // and one line says how much is hidden. The text is still in the terminal.
            if b.collapsed
                && let Some((first, last)) = book.output_range(i)
            {
                let fy0 = (first as f64 - top) * ch;
                let fy1 = (last as f64 + 1.0 - top) * ch;
                let (br, bg, bb) = self.marks.bg.get();
                cr.set_source_rgb(br, bg, bb);
                cr.rectangle(gw, fy0, w - gw, fy1 - fy0);
                let _ = cr.fill();
                cr.set_source_rgba(fr, fgc, fb, if hc { 1.0 } else { 0.7 });
                cr.set_font_size((ch * 0.78).max(9.0));
                cr.move_to(gw + 8.0, fy0 + ch * 0.75);
                let n = last - first + 1;
                let _ = cr.show_text(&format!(
                    "\u{25B8} {n} line{} hidden. Ctrl+Shift+H shows them.",
                    if n == 1 { "" } else { "s" }
                ));
            }
        }
        drop(book);
        self.draw_ghost(cr, (fr, fgc, fb), hc, top, ch, cw, gw, w);
    }

    /// The grey suggestion after the cursor, in the terminal's own font and cell width.
    #[allow(clippy::too_many_arguments)]
    fn draw_ghost(
        &self,
        cr: &gtk4::cairo::Context,
        fg: (f64, f64, f64),
        hc: bool,
        top: f64,
        ch: f64,
        cw: f64,
        gw: f64,
        w: f64,
    ) {
        let Some(g) = self.marks.ghost.borrow().clone() else {
            return;
        };
        let x = gw + g.col as f64 * cw;
        let y = (g.line as f64 - top) * ch;
        if x >= w || y + ch < 0.0 {
            return;
        }
        let family = self.ctx.profile(Some(self.profile_id())).font;
        let family = if family.trim().is_empty() {
            "monospace".to_string()
        } else {
            family
        };
        cr.select_font_face(
            &family,
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        // Sized so that one letter is exactly one terminal cell wide.
        cr.set_font_size(ch);
        let Ok(m) = cr.text_extents("M") else { return };
        if m.x_advance() <= 0.0 {
            return;
        }
        cr.set_font_size(ch * cw / m.x_advance());
        let Ok(fe) = cr.font_extents() else { return };
        // The cursor's cell is cleared and the cursor drawn as a thin bar at its left edge, so
        // the first letter of the suggestion is not lost under a block cursor.
        let (br, bg, bb) = self.marks.bg.get();
        cr.set_source_rgb(br, bg, bb);
        cr.rectangle(x, y, cw, ch);
        let _ = cr.fill();
        cr.set_source_rgb(fg.0, fg.1, fg.2);
        cr.rectangle(x, y, 2.0, ch);
        let _ = cr.fill();
        cr.set_source_rgba(fg.0, fg.1, fg.2, if hc { 0.85 } else { 0.55 });
        cr.move_to(
            x,
            y + (ch - (fe.ascent() + fe.descent())) / 2.0 + fe.ascent(),
        );
        let _ = cr.show_text(&g.text);
    }

    /// Ctrl+Shift+K and the action bar: the block's command to the clipboard.
    pub fn copy_block_command(self: &Rc<Self>) {
        let cmd = {
            let book = self.marks.book.borrow();
            book.target().map(|i| book.blocks()[i].command.clone())
        };
        match cmd.filter(|c| !c.is_empty()) {
            Some(c) => {
                self.term.display().clipboard().set_text(&c);
                self.say("Copied the command.");
            }
            None => self.say("There is no command to copy."),
        }
    }

    /// Ctrl+Shift+R and the action bar: the block's command at the prompt, then through the
    /// same Enter check as anything typed. Only at a prompt, only for one plain line, and
    /// from another folder it is put at the prompt for the person to run.
    pub fn rerun_block(self: &Rc<Self>) {
        let m = &self.marks;
        let block: Option<Block> = {
            let book = m.book.borrow();
            book.target().map(|i| book.blocks()[i].clone())
        };
        let Some(b) = block.filter(|b| !b.command.is_empty()) else {
            self.say("There is no command to run again.");
            return;
        };
        self.run_line(&b.command, b.cwd.as_deref());
    }

    /// Puts one plain line at the prompt and runs it through the same Enter check as anything
    /// typed. Only when the shell is waiting at a prompt. With `ran_in` set and the shell in
    /// another folder, the line is put at the prompt for the person to run there.
    pub fn run_line(self: &Rc<Self>, command: &str, ran_in: Option<&str>) {
        let m = &self.marks;
        if !m.active.get() || m.phase.get() != Phase::AtPrompt {
            self.say("A command can be run only when the shell is waiting at a prompt.");
            return;
        }
        let Ok(cmd) = validate_suggestion(command) else {
            self.say("That command can't be run from here.");
            return;
        };
        self.put_at_prompt(&cmd);
        let here = self.cwd();
        if let (Some(then), Some(now)) = (ran_in, here.as_deref())
            && then != now
        {
            self.say("It ran in another folder, so it is at your prompt for you to run here. Press Enter.");
            return;
        }
        // The danger check on Enter applies as for any line.
        let _ = self.guard_return();
    }

    /// Ctrl+Shift+Q and the switch: Command or Ask.
    pub fn toggle_mode(&self) {
        let next = match self.input.mode() {
            InputMode::Command => InputMode::Ask,
            InputMode::Ask => InputMode::Command,
        };
        if next == InputMode::Ask && !ask::assistant_available() {
            self.input.set_ask_available(false);
            return;
        }
        self.input.set_mode(next);
    }

    /// After a command failed: the card, only while the assistant is on.
    pub fn offer_fix(self: &Rc<Self>, b: &Block) {
        let Status::Failed(exit) = b.status() else {
            self.fix.hide();
            return;
        };
        if !b.wants_fix() || !ask::assistant_available() {
            self.fix.hide();
            return;
        }
        // The output is read here, on this device, for the local hint only.
        let idx = self.marks.book.borrow().blocks().len().saturating_sub(1);
        let out = self.block_output_text(idx).unwrap_or_default();
        let tail: String = {
            let n = out.chars().count();
            out.chars()
                .skip(n.saturating_sub(HINT_OUTPUT_CHARS))
                .collect()
        };
        let hint = local_hint(&b.command, exit, &tail);
        let question = fix_question(&b.command, exit);
        if hint.is_none() && question.is_none() {
            self.fix.hide();
            return;
        }
        let (put_w, ask_w) = (Rc::downgrade(self), Rc::downgrade(self));
        self.fix.show(
            exit,
            hint,
            question,
            FixActions {
                put: Rc::new(move |c: &str| {
                    if let Some(p) = put_w.upgrade() {
                        p.put_at_prompt(c);
                    }
                }),
                ask: Rc::new(move |q: String| {
                    if let Some(p) = ask_w.upgrade() {
                        p.start_ask(q);
                    }
                }),
            },
        );
    }
}
