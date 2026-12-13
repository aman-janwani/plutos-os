//! Saved commands: the panel beside the tabs, and the dialog that names or edits one.
//!
//! The list lives in the Terminal's own config file (`Ctx::config`, saved with
//! `Ctx::save_config`), the same place as the profiles. It stays on this device. Run puts the
//! command at the prompt and runs it through the same Enter check as anything typed, only when
//! the shell is waiting at a prompt. Every control has a name and is reachable by keyboard.

use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_apps_core::term::saved::SavedCommand;

use crate::app::Ctx;
use crate::window::Window;

const WRITE_FAILED: &str =
    "Could not write the settings file, so this is kept only until you close the Terminal.";

fn persist(ctx: &Rc<Ctx>) -> Result<(), String> {
    let r = ctx.save_config();
    ctx.refresh_saved();
    r.map_err(|_| WRITE_FAILED.to_string())
}

/// Keeps a command under a name. The dialog's Save and the test hooks both come through here.
pub fn save_command(ctx: &Rc<Ctx>, name: &str, command: &str) -> Result<u64, String> {
    let id = ctx
        .config
        .borrow_mut()
        .add_saved(name, command)
        .map_err(|e| e.words().to_string())?;
    persist(ctx).map(|_| id)
}

pub fn update_command(ctx: &Rc<Ctx>, id: u64, name: &str, command: &str) -> Result<(), String> {
    ctx.config
        .borrow_mut()
        .update_saved(id, name, command)
        .map_err(|e| e.words().to_string())?;
    persist(ctx)
}

pub fn delete_command(ctx: &Rc<Ctx>, id: u64) -> Result<(), String> {
    ctx.config
        .borrow_mut()
        .delete_saved(id)
        .map_err(|e| e.words().to_string())?;
    persist(ctx)
}

pub struct SavedPanel {
    pub root: gtk4::Box,
    search: gtk4::SearchEntry,
    list: gtk4::ListBox,
    empty: gtk4::Label,
    close: gtk4::Button,
    add: gtk4::Button,
    ctx: Rc<Ctx>,
    window: Weak<Window>,
}

fn icon_button(icon: &str, tip: &str, name: &str) -> gtk4::Button {
    let b = gtk4::Button::from_icon_name(icon);
    b.add_css_class("flat");
    b.set_tooltip_text(Some(tip));
    b.update_property(&[gtk4::accessible::Property::Label(name)]);
    b
}

impl SavedPanel {
    pub fn new(window: &Rc<Window>) -> Rc<SavedPanel> {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        root.set_width_request(280);
        root.add_css_class("pikko-saved-panel");
        root.set_visible(false);
        root.set_widget_name("pikko-saved-panel");
        root.update_property(&[gtk4::accessible::Property::Label("Saved commands")]);

        let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let title = gtk4::Label::new(Some("Saved commands"));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        let close = icon_button(
            "window-close-symbolic",
            "Close the panel (Esc)",
            "Close saved commands",
        );
        head.append(&title);
        head.append(&close);

        let search = gtk4::SearchEntry::new();
        search.set_placeholder_text(Some("Search saved commands"));
        search.update_property(&[gtk4::accessible::Property::Label("Search saved commands")]);

        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        list.add_css_class("navigation-sidebar");
        list.update_property(&[gtk4::accessible::Property::Label("Saved commands")]);
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_vexpand(true);
        scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        scroll.set_child(Some(&list));

        let empty = gtk4::Label::new(None);
        empty.set_wrap(true);
        empty.set_xalign(0.0);
        empty.add_css_class("dim-label");

        let add = gtk4::Button::with_label("Add a command\u{2026}");
        add.set_tooltip_text(Some("Type a command and give it a name"));

        for w in [
            head.upcast_ref::<gtk4::Widget>(),
            search.upcast_ref(),
            scroll.upcast_ref(),
            empty.upcast_ref(),
            add.upcast_ref(),
        ] {
            w.set_margin_start(8);
            w.set_margin_end(8);
            root.append(w);
        }
        head.set_margin_top(6);
        add.set_margin_bottom(8);
        empty.set_margin_bottom(4);

        let panel = Rc::new(SavedPanel {
            root,
            search,
            list,
            empty,
            close,
            add,
            ctx: window.ctx.clone(),
            window: Rc::downgrade(window),
        });

        let p = Rc::downgrade(&panel);
        panel.search.connect_search_changed(move |_| {
            if let Some(p) = p.upgrade() {
                p.refresh();
            }
        });
        let w = Rc::downgrade(window);
        panel.add.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                let weak = Rc::downgrade(&w);
                edit_dialog(&w.ctx, &w.win, None, "", "", move || {
                    if let Some(w) = weak.upgrade() {
                        w.saved_panel_focus();
                    }
                });
            }
        });
        panel.refresh();
        panel
    }

    /// For the window: runs `f` when the close button or Esc asks the panel to go.
    pub fn connect_close(&self, f: impl Fn() + Clone + 'static) {
        let g = f.clone();
        self.close.connect_clicked(move |_| g());
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                f();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.root.add_controller(keys);
    }

    /// Types into the search box (the test hooks).
    #[cfg(feature = "test-hooks")]
    pub fn set_query(&self, text: &str) {
        self.search.set_text(text);
    }

    pub fn focus_search(&self) {
        self.search.grab_focus();
    }

    /// The names shown, in order, for the test hooks.
    #[cfg(feature = "test-hooks")]
    pub fn shown(&self) -> Vec<String> {
        let q = self.search.text().to_string();
        self.ctx
            .config
            .borrow()
            .saved_matching(&q)
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    /// Draws the list again from the config (after a change, or a new search).
    pub fn refresh(&self) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        let query = self.search.text().to_string();
        let items: Vec<SavedCommand> = self
            .ctx
            .config
            .borrow()
            .saved_matching(&query)
            .into_iter()
            .cloned()
            .collect();
        let none_saved = self.ctx.config.borrow().saved_list().is_empty();
        self.empty.set_visible(items.is_empty());
        self.empty.set_text(if none_saved {
            "Nothing saved yet. Save any block with the bookmark button, or select one and press Ctrl+Shift+S. Saved commands stay on this device."
        } else {
            "No saved command matches."
        });
        for s in items {
            self.list.append(&self.row(&s));
        }
    }

    fn row(&self, s: &SavedCommand) -> gtk4::ListBoxRow {
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let name = gtk4::Label::new(Some(&s.name));
        name.add_css_class("heading");
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let run = icon_button(
            "media-playback-start-symbolic",
            "Run it: put it at the prompt and press Enter for you (the usual check applies)",
            &format!("Run {}", s.name),
        );
        let edit = icon_button(
            "document-edit-symbolic",
            "Edit the name or the command",
            &format!("Edit {}", s.name),
        );
        let del = icon_button(
            "user-trash-symbolic",
            "Delete it",
            &format!("Delete {}", s.name),
        );
        top.append(&name);
        top.append(&run);
        top.append(&edit);
        top.append(&del);
        let cmd = gtk4::Label::new(Some(&s.command));
        cmd.add_css_class("monospace");
        cmd.add_css_class("caption");
        cmd.add_css_class("dim-label");
        cmd.set_xalign(0.0);
        cmd.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        cmd.set_tooltip_text(Some(&s.command));
        let col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        col.append(&top);
        col.append(&cmd);
        col.set_margin_top(4);
        col.set_margin_bottom(4);
        let row = gtk4::ListBoxRow::new();
        row.set_activatable(false);
        row.set_child(Some(&col));
        row.update_property(&[gtk4::accessible::Property::Label(&format!(
            "{}: {}",
            s.name, s.command
        ))]);

        let id = s.id;
        let w = self.window.clone();
        run.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                w.run_saved(id);
            }
        });
        let (w, ctx) = (self.window.clone(), self.ctx.clone());
        let (n, c) = (s.name.clone(), s.command.clone());
        edit.connect_clicked(move |_| {
            if let Some(win) = w.upgrade() {
                let weak = Rc::downgrade(&win);
                edit_dialog(&ctx, &win.win, Some(id), &n, &c, move || {
                    if let Some(w) = weak.upgrade() {
                        w.saved_panel_focus();
                    }
                });
            }
        });
        let (w, ctx) = (self.window.clone(), self.ctx.clone());
        let n = s.name.clone();
        del.connect_clicked(move |_| {
            if let Some(win) = w.upgrade() {
                confirm_delete(&ctx, &win.win, id, &n);
            }
        });
        row
    }
}

fn confirm_delete(ctx: &Rc<Ctx>, parent: &gtk4::ApplicationWindow, id: u64, name: &str) {
    let dlg = gtk4::AlertDialog::builder()
        .message(format!("Delete \u{201c}{name}\u{201d}?"))
        .detail("It is taken off your saved commands on this device.")
        .buttons(["Cancel", "Delete"])
        .cancel_button(0)
        .default_button(0)
        .modal(true)
        .build();
    let ctx = ctx.clone();
    dlg.choose(Some(parent), gio::Cancellable::NONE, move |r| {
        if let Ok(1) = r {
            let _ = delete_command(&ctx, id);
        }
    });
}

/// The dialog that names a command (`id` None) or edits a saved one.
pub fn edit_dialog(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk4::Window>,
    id: Option<u64>,
    name: &str,
    command: &str,
    on_done: impl Fn() + 'static,
) {
    let dlg = gtk4::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(if id.is_some() {
            "Edit saved command"
        } else {
            "Save command"
        })
        .default_width(480)
        .build();
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(12);
    grid.set_margin_start(16);
    grid.set_margin_end(16);
    grid.set_margin_top(16);
    grid.set_margin_bottom(16);

    let name_entry = gtk4::Entry::new();
    name_entry.set_text(name);
    name_entry.set_hexpand(true);
    name_entry.set_max_length(60);
    let cmd_entry = gtk4::Entry::new();
    cmd_entry.set_text(command);
    cmd_entry.set_hexpand(true);
    cmd_entry.add_css_class("monospace");
    let error = gtk4::Label::new(None);
    error.set_xalign(0.0);
    error.set_wrap(true);
    error.add_css_class("error");
    error.set_visible(false);
    for (i, (label, entry)) in [("Name", &name_entry), ("Command", &cmd_entry)]
        .iter()
        .enumerate()
    {
        let l = gtk4::Label::with_mnemonic(&format!("_{label}"));
        l.set_xalign(0.0);
        l.set_mnemonic_widget(Some(*entry));
        grid.attach(&l, 0, i as i32, 1, 1);
        grid.attach(*entry, 1, i as i32, 1, 1);
    }
    grid.attach(&error, 1, 2, 1, 1);
    let cancel = gtk4::Button::with_mnemonic("_Cancel");
    let save = gtk4::Button::with_mnemonic("_Save");
    save.add_css_class("suggested-action");
    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.append(&cancel);
    buttons.append(&save);
    grid.attach(&buttons, 0, 3, 2, 1);
    dlg.set_child(Some(&grid));
    dlg.set_default_widget(Some(&save));

    let do_save: Rc<dyn Fn()> = {
        let (ctx, dlg, ne, ce, error) = (
            ctx.clone(),
            dlg.clone(),
            name_entry.clone(),
            cmd_entry.clone(),
            error.clone(),
        );
        Rc::new(move || {
            let (n, c) = (ne.text().to_string(), ce.text().to_string());
            let r = match id {
                Some(i) => update_command(&ctx, i, &n, &c),
                None => save_command(&ctx, &n, &c).map(|_| ()),
            };
            match r {
                Ok(()) => dlg.close(),
                Err(e) => {
                    error.set_text(&e);
                    error.set_visible(true);
                }
            }
        })
    };
    let f = do_save.clone();
    save.connect_clicked(move |_| f());
    let f = do_save.clone();
    cmd_entry.connect_activate(move |_| f());
    let ce = cmd_entry.clone();
    name_entry.connect_activate(move |_| {
        ce.grab_focus();
    });
    let d = dlg.clone();
    cancel.connect_clicked(move |_| d.close());
    let keys = gtk4::EventControllerKey::new();
    let d = dlg.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk4::gdk::Key::Escape {
            d.close();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    dlg.add_controller(keys);
    dlg.connect_close_request(move |_| {
        on_done();
        glib::Propagation::Proceed
    });
    dlg.present();
    name_entry.grab_focus();
}
