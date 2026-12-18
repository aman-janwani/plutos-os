//! The desktop icons (design 9.2.1): native GTK icons over the main
//! display's wallpaper (its background-layer surface). In order: Home,
//! Downloads, the pinned files (`pinned-files`), Wallpaper, Bin ("Bin" or
//! "Bin (n)"), then at most 24 entries of `~/Desktop` in name order
//! ([`pikko_shell_core::icons`]). When the main display changes or is
//! unplugged, the host moves them ([`DesktopIcons::detach`], then
//! [`DesktopIcons::attach`] on the new one).
//!
//! - **Clicks:** the surface takes them only where the icons are; anywhere
//!   else they go through. A click selects (and puts the keyboard in the
//!   icons: the surface is on demand); a double click opens.
//! - **Keyboard** (only after that click, the user's request): arrows move,
//!   Enter opens, Delete asks "Move {name} to the Bin?" for a `~/Desktop`
//!   entry. Esc gives the keyboard back; so does a click elsewhere (the
//!   compositor moves it).
//! - **Super+Shift+D** (Task 31, the keyboard's own way in): the keyboard
//!   goes into the icons, the first one focused. labwc gives a surface the
//!   keyboard outright only on the top layer, so while the icons hold it
//!   their surface is there, over the windows (the desktop shows), and
//!   takes every click. Esc, Super+Shift+D again, a click off the icons,
//!   opening one, or another surface taking the keyboard (Super, Super+D,
//!   Super+M) gives it back and puts the surface under the windows again.
//! - **Off switch:** Settings, Appearance, `desktop-icons`. While it is off
//!   the host attaches none ([`enabled`], [`watch_enabled`]), so nothing is
//!   drawn and the surface takes no clicks.
//! - **Opening** goes only through GIO's default handler for the file's
//!   type ([`apps::open_file`]), as the dock launches; never a command.
//! - **Labels** are plain text (`set_text`, never markup), with bidi and
//!   control characters gone, cut with "…".
//! - **Drag and drop:** each file icon is a drag source of its real file
//!   URI; dropping files on Bin moves them to the trash with
//!   `gio::File::trash` ([`DesktopIcons::bin`], also the test hooks'
//!   `DropOnBin`). Home, the icons' folders, anything above home and the
//!   trash itself are refused.
//! - **The question** for Delete is the one native confirm: an overlay card
//!   over its screen. Esc, Cancel or a click outside the card cancel; it
//!   never keeps the keyboard.
//! - **The Bin's count** is the number of items Files lists in the Bin (the
//!   home trash and drives' `.Trash-$UID`), so the two always agree.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, pango};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};
use pikko_shell_core::dock::DOCK_HEIGHT;
use pikko_shell_core::icons::{
    self, CANT_BIN, CELL_HEIGHT, CELL_WIDTH, EntryKind, Move, bin_confirm, bin_label, icon_label,
};

use crate::host::layer::{self, Edges, LayerSpec};
use crate::native::wallpaper::{MENU_BAR_HEIGHT, WallpaperSurface};
use crate::services::apps;

use pikko_bridge::Rect;

/// The Bin question's layer-shell namespace.
pub const CONFIRM_NAMESPACE: &str = "pikko-bin-confirm";
const SCHEMA: &str = "org.pikkoos.shell";
/// Changes to the Desktop folder or the pinned files, gathered this long.
const RELIST_AFTER: Duration = Duration::from_millis(150);
/// After Esc the surface takes no keyboard at all for this long (so the
/// compositor takes it away), then is on demand again (a click).
const KEYBOARD_BACK: Duration = Duration::from_millis(250);
/// The surface becomes on demand this long after it is on screen, never in
/// its first state (so the compositor doesn't give it the keyboard on map).
const KEYBOARD_AFTER_MAP: Duration = Duration::from_millis(100);
/// The icon's picture, in logical pixels.
const ICON_SIZE: i32 = 48;
const NOT_BINNED: &str = "That couldn't go in the Bin.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Home,
    Downloads,
    Pinned,
    Wallpaper,
    Bin,
    Desktop,
}

/// What one icon is, before it is drawn.
struct Spec {
    kind: Kind,
    file: Option<gio::File>,
    /// The file's own name (the Bin question names it).
    name: String,
    label: String,
    icon: gio::Icon,
}

struct Item {
    kind: Kind,
    file: Option<gio::File>,
    name: String,
    widget: gtk4::Box,
    label: gtk4::Label,
    image: gtk4::Image,
}

struct Inner {
    surface: WallpaperSurface,
    fixed: gtk4::Fixed,
    items: RefCell<Vec<Item>>,
    rows: Cell<usize>,
    bin_count: Cell<u64>,
    settings: Option<gio::Settings>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
    relist: RefCell<Option<glib::SourceId>>,
    keyboard_timer: RefCell<Option<glib::SourceId>>,
    confirm: RefCell<Option<gtk4::Window>>,
    open_picker: Rc<dyn Fn()>,
    open_bin: Rc<dyn Fn()>,
    detached: Cell<bool>,
    /// The room the dock takes at the bottom (none while it hides itself).
    bottom: Cell<u32>,
    /// Super+Shift+D gave the icons the keyboard (their surface is on the
    /// top layer) and they haven't given it back.
    engaged: Cell<bool>,
}

/// The icons on one screen's wallpaper.
#[derive(Clone)]
pub struct DesktopIcons(Rc<Inner>);

thread_local! {
    static CSS_ADDED: Cell<bool> = const { Cell::new(false) };
}

impl DesktopIcons {
    /// Puts the icons on `surface` (the main display's wallpaper).
    /// `open_picker` opens the wallpaper picker (the Wallpaper icon),
    /// `open_bin` the Bin window (the Bin icon).
    pub fn attach(
        surface: &WallpaperSurface,
        open_picker: Rc<dyn Fn()>,
        open_bin: Rc<dyn Fn()>,
    ) -> DesktopIcons {
        ensure_css();
        let fixed = gtk4::Fixed::new();
        fixed.add_css_class("pikko-desktop-icons");
        let inner = Rc::new(Inner {
            surface: surface.clone(),
            fixed,
            items: RefCell::new(Vec::new()),
            rows: Cell::new(1),
            bin_count: Cell::new(0),
            settings: settings(),
            monitors: RefCell::new(Vec::new()),
            handlers: RefCell::new(Vec::new()),
            relist: RefCell::new(None),
            keyboard_timer: RefCell::new(None),
            confirm: RefCell::new(None),
            open_picker,
            open_bin,
            detached: Cell::new(false),
            bottom: Cell::new(DOCK_HEIGHT),
            engaged: Cell::new(false),
        });
        surface.set_icons(Some(inner.fixed.upcast_ref()));
        let keys = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(&inner);
        keys.connect_key_pressed(move |_, key, _, _| {
            weak.upgrade()
                .map_or(glib::Propagation::Proceed, |i| i.key(key))
        });
        inner.fixed.add_controller(keys);
        // While Super+Shift+D holds the keyboard the surface takes every
        // click: one off the icons gives the keyboard back.
        let off = gtk4::GestureClick::new();
        let weak = Rc::downgrade(&inner);
        off.connect_pressed(move |_, _, x, y| {
            let Some(i) = weak.upgrade() else { return };
            if i.engaged.get() && !i.icon_at(x, y) {
                i.release_keyboard();
            }
        });
        inner.fixed.add_controller(off);
        inner.watch();
        inner.relist_now();
        inner.refresh_bin();
        inner.keyboard_on_when_mapped();
        DesktopIcons(inner)
    }

    /// How much room the dock takes at the bottom of the screen now (its
    /// height, or nothing while it hides itself): the grid fills the rest.
    pub fn set_bottom_reserved(&self, px: u32) {
        if self.0.bottom.replace(px) != px {
            self.0.relayout();
        }
    }

    /// Takes the icons off their screen: the surface takes no clicks and
    /// no keyboard any more, and an open Bin question is cancelled.
    pub fn detach(&self) {
        let i = &self.0;
        if i.detached.replace(true) {
            return;
        }
        i.close_confirm();
        if i.engaged.replace(false) {
            i.surface.window().set_layer(Layer::Background);
        }
        for t in [i.relist.take(), i.keyboard_timer.take()]
            .into_iter()
            .flatten()
        {
            t.remove();
        }
        for m in i.monitors.take() {
            m.cancel();
        }
        for (obj, id) in i.handlers.take() {
            obj.disconnect(id);
        }
        for it in i.items.take() {
            i.fixed.remove(&it.widget);
        }
        i.surface.set_icons(None);
        let w = i.surface.window();
        layer::set_input_rects(w, &[]);
        w.set_keyboard_mode(KeyboardMode::None);
    }

    /// Super+Shift+D: the keyboard goes into the icons, or, while they
    /// hold it, comes back (see the module notes).
    pub fn toggle_keyboard(&self) {
        let i = &self.0;
        if i.detached.get() {
            return;
        }
        if i.engaged.get() {
            i.release_keyboard();
        } else {
            i.take_keyboard();
        }
    }

    /// Gives back the keyboard Super+Shift+D gave the icons (another
    /// surface takes it); nothing when they don't hold it that way.
    pub fn release_keyboard(&self) {
        if self.0.engaged.get() {
            self.0.release_keyboard();
        }
    }

    /// Test hooks: whether Super+Shift+D's hold is on.
    #[cfg(feature = "test-hooks")]
    pub fn engaged(&self) -> bool {
        self.0.engaged.get()
    }

    /// Test hooks: whether the icons' window has the high-contrast class.
    #[cfg(feature = "test-hooks")]
    pub fn high_contrast(&self) -> bool {
        self.0.surface.window().has_css_class(crate::hc::CLASS)
    }

    /// Test hooks: the first icon's label height, in logical pixels.
    #[cfg(feature = "test-hooks")]
    pub fn first_label_height(&self) -> Option<i32> {
        self.0.items.borrow().first().map(|it| it.label.height())
    }

    /// Whether the icons are on `surface`.
    pub fn on(&self, surface: &WallpaperSurface) -> bool {
        !self.0.detached.get() && self.0.surface.same(surface)
    }

    /// The connector name of the icons' screen.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn output(&self) -> String {
        self.0.surface.output()
    }

    /// The icons' screen.
    pub fn monitor(&self) -> gdk::Monitor {
        self.0.surface.monitor().clone()
    }

    /// The Bin question's window, while it is open.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn confirm_window(&self) -> Option<gtk4::Window> {
        self.0.confirm.borrow().clone()
    }

    /// Moves `files` to the trash, as dropping them on Bin does: each one
    /// that may go (see the module notes) goes with `gio::File::trash`.
    /// The number binned, or why none was.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub async fn bin(&self, files: Vec<gio::File>) -> Result<usize, String> {
        self.0.bin_files(files).await
    }

    /// Test hooks: the keyboard on the icon labelled `label`, then `key`
    /// handled as if pressed there.
    #[cfg(feature = "test-hooks")]
    pub fn key_on(&self, label: &str, key: gdk::Key) -> Result<(), String> {
        let widget = self
            .0
            .items
            .borrow()
            .iter()
            .find(|it| it.label.text().as_str() == label)
            .map(|it| it.widget.clone())
            .ok_or_else(|| format!("no icon labelled {label:?}"))?;
        widget.grab_focus();
        let _ = self.0.key(key);
        Ok(())
    }
}

impl Inner {
    /// Follows the Desktop folder, the trash, the pinned files and the
    /// screen's size.
    fn watch(self: &Rc<Self>) {
        let mut monitors = Vec::new();
        let mut handlers = Vec::new();
        let relist = |inner: &Rc<Inner>| {
            let weak = Rc::downgrade(inner);
            move || {
                if let Some(i) = weak.upgrade() {
                    i.schedule_relist();
                }
            }
        };
        let bin = |inner: &Rc<Inner>| {
            let weak = Rc::downgrade(inner);
            move || {
                if let Some(i) = weak.upgrade() {
                    i.refresh_bin();
                }
            }
        };
        if let Some(dir) = desktop_dir() {
            let f = relist(self);
            if let Some(m) = watch_dir(&gio::File::for_path(dir), f) {
                monitors.push(m);
            }
        }
        let f = bin(self);
        if let Some(m) = watch_dir(&gio::File::for_path(trash_files_dir()), f) {
            monitors.push(m);
        }
        if has_trash_vfs() {
            let f = bin(self);
            if let Some(m) = watch_dir(&gio::File::for_uri("trash:///"), f) {
                monitors.push(m);
            }
        }
        if let Some(s) = &self.settings {
            let f = relist(self);
            let id = s.connect_changed(Some("pinned-files"), move |_, _| f());
            handlers.push((s.clone().upcast::<glib::Object>(), id));
        }
        let monitor = self.surface.monitor().clone();
        let weak = Rc::downgrade(self);
        let id = monitor.connect_geometry_notify(move |_| {
            if let Some(i) = weak.upgrade() {
                i.relayout();
            }
        });
        handlers.push((monitor.upcast::<glib::Object>(), id));
        *self.monitors.borrow_mut() = monitors;
        self.handlers.borrow_mut().extend(handlers);
    }

    /// The surface is on demand (a click gives it the keyboard) once it is
    /// on screen; see [`KEYBOARD_AFTER_MAP`].
    fn keyboard_on_when_mapped(self: &Rc<Self>) {
        let window = self.surface.window().clone();
        let weak = Rc::downgrade(self);
        let on = move || {
            let weak = weak.clone();
            glib::timeout_add_local_once(KEYBOARD_AFTER_MAP, move || {
                if let Some(i) = weak.upgrade()
                    && !i.detached.get()
                {
                    i.surface.window().set_keyboard_mode(KeyboardMode::OnDemand);
                }
            });
        };
        if window.is_mapped() {
            on();
            return;
        }
        let done = Cell::new(false);
        let id = window.connect_map(move |_| {
            if !done.replace(true) {
                on();
            }
        });
        self.handlers
            .borrow_mut()
            .push((window.upcast::<glib::Object>(), id));
    }

    fn schedule_relist(self: &Rc<Self>) {
        if self.detached.get() || self.relist.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(RELIST_AFTER, move || {
            if let Some(i) = weak.upgrade() {
                // This timer is done; forget it rather than remove it.
                let _done = i.relist.take();
                i.relist_now();
            }
        });
        *self.relist.borrow_mut() = Some(id);
    }

    /// Draws the icons again from what is there now; the one with the
    /// keyboard keeps it.
    fn relist_now(self: &Rc<Self>) {
        if self.detached.get() {
            return;
        }
        let focused = self
            .focused_index()
            .and_then(|i| self.items.borrow().get(i).map(identity));
        for it in self.items.take() {
            self.fixed.remove(&it.widget);
        }
        let items: Vec<Item> = self
            .specs()
            .into_iter()
            .map(|s| self.make_item(s))
            .collect();
        *self.items.borrow_mut() = items;
        self.update_bin_label();
        self.relayout();
        if let Some(key) = focused
            && let Some(w) = self
                .items
                .borrow()
                .iter()
                .find(|it| identity(it) == key)
                .map(|it| it.widget.clone())
        {
            w.grab_focus();
        }
    }

    /// The icons there are now, in order (see the module notes).
    fn specs(&self) -> Vec<Spec> {
        let home = glib::home_dir();
        let themed = |name: &str| gio::ThemedIcon::new(name).upcast::<gio::Icon>();
        let mut out = vec![Spec {
            kind: Kind::Home,
            file: Some(gio::File::for_path(&home)),
            name: "Home".to_owned(),
            label: "Home".to_owned(),
            icon: themed("user-home"),
        }];
        if let Some(dir) = downloads_dir().filter(|d| d.is_dir()) {
            out.push(Spec {
                kind: Kind::Downloads,
                file: Some(gio::File::for_path(dir)),
                name: "Downloads".to_owned(),
                label: "Downloads".to_owned(),
                icon: themed("folder-download"),
            });
        }
        let pinned: Vec<String> = self
            .settings
            .as_ref()
            .map(|s| {
                s.strv("pinned-files")
                    .iter()
                    .map(|v| v.to_string())
                    .collect()
            })
            .unwrap_or_default();
        for path in icons::pinned_files(&pinned) {
            // Not followed: a pinned link is shown as a link.
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kind = if meta.file_type().is_symlink() {
                EntryKind::Link
            } else if meta.is_dir() {
                EntryKind::Folder
            } else {
                EntryKind::File
            };
            out.push(Spec {
                kind: Kind::Pinned,
                icon: entry_icon(&name, kind),
                label: icon_label(&name),
                name,
                file: Some(gio::File::for_path(&path)),
            });
        }
        out.push(Spec {
            kind: Kind::Wallpaper,
            file: None,
            name: "Wallpaper".to_owned(),
            label: "Wallpaper".to_owned(),
            icon: themed("preferences-desktop-wallpaper"),
        });
        out.push(Spec {
            kind: Kind::Bin,
            file: None,
            name: "Bin".to_owned(),
            label: bin_label(self.bin_count.get()),
            icon: themed(bin_icon(self.bin_count.get())),
        });
        // Listed where it really is, and not at all when that is home or
        // above it (a `~/Desktop` linked to `~`).
        if let Some(dir) = desktop_dir().and_then(|d| icons::desktop_folder(&d, &glib::home_dir()))
        {
            for e in icons::read_desktop(&dir) {
                let name = e.file_name.to_string_lossy().into_owned();
                out.push(Spec {
                    kind: Kind::Desktop,
                    icon: entry_icon(&name, e.kind),
                    label: e.label(),
                    name,
                    file: Some(gio::File::for_path(dir.join(&e.file_name))),
                });
            }
        }
        out
    }

    fn make_item(self: &Rc<Self>, spec: Spec) -> Item {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .focusable(true)
            .accessible_role(gtk4::AccessibleRole::Button)
            .width_request(CELL_WIDTH - 8)
            .height_request(CELL_HEIGHT - 8)
            .css_classes(["pikko-icon"])
            .build();
        let image = gtk4::Image::from_gicon(&spec.icon);
        image.set_pixel_size(ICON_SIZE);
        // Outside text: plain, never markup.
        let label = gtk4::Label::new(None);
        label.set_use_markup(false);
        label.set_text(&spec.label);
        label.set_wrap(true);
        label.set_wrap_mode(pango::WrapMode::WordChar);
        label.set_lines(2);
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.set_justify(gtk4::Justification::Center);
        label.set_max_width_chars(12);
        widget.append(&image);
        widget.append(&label);
        widget.update_property(&[gtk4::accessible::Property::Label(&spec.label)]);

        // A click selects (and gives the keyboard); a double click opens.
        let click = gtk4::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        let weak = Rc::downgrade(self);
        let w = widget.downgrade();
        click.connect_pressed(move |_, n, _, _| {
            let (Some(i), Some(w)) = (weak.upgrade(), w.upgrade()) else {
                return;
            };
            w.grab_focus();
            if n == 2
                && let Some(idx) = i.index_of(&w)
            {
                i.activate(idx);
            }
        });
        widget.add_controller(click);

        if spec.kind == Kind::Bin {
            self.add_drop_target(&widget);
        } else if let Some(file) = &spec.file {
            add_drag_source(&widget, file);
        }
        self.fixed.put(&widget, 0.0, 0.0);
        Item {
            kind: spec.kind,
            file: spec.file,
            name: spec.name,
            widget,
            label,
            image,
        }
    }

    /// Files dropped on Bin go to the trash.
    fn add_drop_target(self: &Rc<Self>, widget: &gtk4::Box) {
        let target = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::MOVE | gdk::DragAction::COPY,
        );
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, value, _, _| {
            let (Some(i), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else {
                return false;
            };
            let files = list.files();
            glib::MainContext::default().spawn_local(async move {
                if let Err(e) = i.bin_files(files).await {
                    eprintln!("pikko-shell: a drop on the Bin: {e}");
                }
            });
            true
        });
        widget.add_controller(target);
    }

    /// Where each icon sits, and where the surface takes clicks.
    fn relayout(&self) {
        if self.detached.get() {
            return;
        }
        let height = self.surface.monitor().geometry().height();
        let top = MENU_BAR_HEIGHT as i32;
        let items = self.items.borrow();
        let g = icons::grid(items.len(), height, top, self.bottom.get() as i32);
        self.rows.set(g.rows);
        for (i, it) in items.iter().enumerate() {
            let (x, y) = icons::cell_origin(i, g.rows, top);
            self.fixed
                .move_(&it.widget, f64::from(x + 4), f64::from(y + 4));
        }
        // While Super+Shift+D holds the keyboard the surface takes every
        // click (one off the icons gives the keyboard back), whatever was
        // listed again meanwhile.
        if self.engaged.get() {
            self.take_every_click();
        } else {
            let rects = icons::input_rects(items.len(), g.rows, top);
            layer::set_input_rects(self.surface.window(), &rects);
        }
    }

    /// The whole screen takes clicks.
    fn take_every_click(&self) {
        let g = self.surface.monitor().geometry();
        layer::set_input_rects(
            self.surface.window(),
            &[Rect {
                x: 0,
                y: 0,
                width: g.width().unsigned_abs(),
                height: g.height().unsigned_abs(),
            }],
        );
    }

    fn index_of(&self, w: &gtk4::Box) -> Option<usize> {
        self.items.borrow().iter().position(|it| &it.widget == w)
    }

    /// The icon with the keyboard.
    fn focused_index(&self) -> Option<usize> {
        let focus = gtk4::prelude::RootExt::focus(self.surface.window())?;
        self.items.borrow().iter().position(|it| {
            focus == *it.widget.upcast_ref::<gtk4::Widget>() || focus.is_ancestor(&it.widget)
        })
    }

    fn key(self: &Rc<Self>, key: gdk::Key) -> glib::Propagation {
        use gdk::Key;
        if key == Key::Escape {
            self.release_keyboard();
            return glib::Propagation::Stop;
        }
        let Some(i) = self.focused_index() else {
            return glib::Propagation::Proceed;
        };
        let m = match key {
            Key::Up | Key::KP_Up => Some(Move::Up),
            Key::Down | Key::KP_Down => Some(Move::Down),
            Key::Left | Key::KP_Left => Some(Move::Left),
            Key::Right | Key::KP_Right => Some(Move::Right),
            _ => None,
        };
        if let Some(m) = m {
            let n = self.items.borrow().len();
            let to = icons::step(i, n, self.rows.get(), m);
            if let Some(it) = self.items.borrow().get(to) {
                it.widget.grab_focus();
            }
            return glib::Propagation::Stop;
        }
        match key {
            Key::Return | Key::KP_Enter | Key::ISO_Enter | Key::space => self.activate(i),
            Key::Delete | Key::KP_Delete => self.ask_bin(i),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    /// Super+Shift+D: the surface goes on the top layer, takes every
    /// click and holds the keyboard; the first icon has the focus.
    fn take_keyboard(self: &Rc<Self>) {
        if self.detached.get() {
            return;
        }
        if let Some(t) = self.keyboard_timer.take() {
            t.remove();
        }
        self.engaged.set(true);
        let window = self.surface.window();
        self.take_every_click();
        window.set_layer(Layer::Top);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        if let Some(first) = self.items.borrow().first() {
            first.widget.grab_focus();
        }
    }

    /// Whether `(x, y)` in the icons' area is on an icon.
    fn icon_at(&self, x: f64, y: f64) -> bool {
        let Some(hit) = self.fixed.pick(x, y, gtk4::PickFlags::DEFAULT) else {
            return false;
        };
        self.items
            .borrow()
            .iter()
            .any(|it| hit == *it.widget.upcast_ref::<gtk4::Widget>() || hit.is_ancestor(&it.widget))
    }

    /// Esc: the keyboard goes back where it was (the compositor takes it
    /// from a surface that no longer wants it); a click on an icon gives it
    /// again. Held through Super+Shift+D, the surface goes back under the
    /// windows and takes clicks only on the icons again.
    fn release_keyboard(self: &Rc<Self>) {
        let window = self.surface.window();
        gtk4::prelude::RootExt::set_focus(window, None::<&gtk4::Widget>);
        window.set_keyboard_mode(KeyboardMode::None);
        if self.engaged.replace(false) {
            window.set_layer(Layer::Background);
            self.relayout();
        }
        if let Some(t) = self.keyboard_timer.take() {
            t.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(KEYBOARD_BACK, move || {
            if let Some(i) = weak.upgrade() {
                // This timer is done; forget it rather than remove it.
                let _done = i.keyboard_timer.take();
                if !i.detached.get() {
                    i.surface.window().set_keyboard_mode(KeyboardMode::OnDemand);
                }
            }
        });
        *self.keyboard_timer.borrow_mut() = Some(id);
    }

    /// Double click or Enter: a file or folder in its default app, the
    /// wallpaper picker, or the Bin.
    fn activate(self: &Rc<Self>, i: usize) {
        // What opens takes the keyboard (and shows over the desktop).
        if self.engaged.get() {
            self.release_keyboard();
        }
        let Some((kind, file)) = self
            .items
            .borrow()
            .get(i)
            .map(|it| (it.kind, it.file.clone()))
        else {
            return;
        };
        match kind {
            Kind::Wallpaper => (self.open_picker)(),
            Kind::Bin => (self.open_bin)(),
            _ => {
                let Some(path) = file.and_then(|f| f.path()) else {
                    return;
                };
                glib::MainContext::default().spawn_local(async move {
                    if let Err(e) = apps::open_file(&path).await {
                        eprintln!("pikko-shell: a desktop icon didn't open: {e:?}");
                    }
                });
            }
        }
    }

    /// Delete on a `~/Desktop` entry: "Move {name} to the Bin?".
    fn ask_bin(self: &Rc<Self>, i: usize) {
        let Some((file, name)) = self
            .items
            .borrow()
            .get(i)
            .filter(|it| it.kind == Kind::Desktop)
            .and_then(|it| Some((it.file.clone()?, it.name.clone())))
        else {
            return;
        };
        self.close_confirm();
        let weak = Rc::downgrade(self);
        let window = confirm(self.surface.monitor(), &bin_confirm(&name), move |yes| {
            let Some(i) = weak.upgrade() else { return };
            i.confirm.borrow_mut().take();
            if !yes {
                return;
            }
            let file = file.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Err(e) = i.bin_files(vec![file]).await {
                    eprintln!("pikko-shell: Delete on a desktop icon: {e}");
                }
            });
        });
        *self.confirm.borrow_mut() = window;
    }

    fn close_confirm(&self) {
        let open = self.confirm.borrow_mut().take();
        if let Some(w) = open {
            w.close();
        }
    }

    async fn bin_files(self: &Rc<Self>, files: Vec<gio::File>) -> Result<usize, String> {
        let home = glib::home_dir();
        let kept: Vec<PathBuf> = [desktop_dir(), downloads_dir()]
            .into_iter()
            .flatten()
            .collect();
        let trash = glib::user_data_dir().join("Trash");
        let mut binned = 0;
        let mut why: Option<&'static str> = None;
        for f in files {
            let Some(path) = f.path() else {
                why = Some(CANT_BIN);
                continue;
            };
            if let Err(e) = icons::may_bin(&path, &home, &kept, &trash) {
                why = Some(e);
                continue;
            }
            match f.trash_future(glib::Priority::DEFAULT).await {
                Ok(()) => binned += 1,
                Err(e) => {
                    eprintln!("pikko-shell: not binned: {e}");
                    why = Some(NOT_BINNED);
                }
            }
        }
        self.refresh_bin();
        self.schedule_relist();
        match why {
            Some(w) if binned == 0 => Err(w.to_owned()),
            _ => Ok(binned),
        }
    }

    /// Counts the Bin's items again (off the main loop).
    fn refresh_bin(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let n = trash_items().await;
            if let Some(i) = weak.upgrade() {
                i.bin_count.set(n);
                i.update_bin_label();
            }
        });
    }

    fn update_bin_label(&self) {
        let n = self.bin_count.get();
        let text = bin_label(n);
        if let Some(it) = self.items.borrow().iter().find(|it| it.kind == Kind::Bin)
            && it.label.text().as_str() != text
        {
            it.label.set_text(&text);
            it.widget
                .update_property(&[gtk4::accessible::Property::Label(&text)]);
            it.image.set_icon_name(Some(bin_icon(n)));
        }
    }
}

/// What an icon is, to find it again after the icons are drawn again.
fn identity(it: &Item) -> (Kind, Option<String>) {
    (it.kind, it.file.as_ref().map(|f| f.uri().to_string()))
}

fn bin_icon(n: u64) -> &'static str {
    if n == 0 {
        "user-trash"
    } else {
        "user-trash-full"
    }
}

/// A Desktop entry's picture, from its name alone (nothing is read).
fn entry_icon(name: &str, kind: EntryKind) -> gio::Icon {
    let ct = match kind {
        EntryKind::Folder => "inode/directory".to_owned(),
        EntryKind::Link => "inode/symlink".to_owned(),
        EntryKind::File => gio::content_type_guess(Some(name), None::<&[u8]>)
            .0
            .to_string(),
    };
    gio::content_type_get_icon(&ct)
}

/// The icon can be dragged out as its real file (`text/uri-list`).
fn add_drag_source(widget: &gtk4::Box, file: &gio::File) {
    let source = gtk4::DragSource::new();
    source.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK);
    let f = file.clone();
    source.connect_prepare(move |_, _, _| {
        Some(gdk::ContentProvider::for_value(
            &gdk::FileList::from_array(std::slice::from_ref(&f)).to_value(),
        ))
    });
    source.connect_drag_begin(|s, _| {
        if let Some(w) = s.widget() {
            s.set_icon(Some(&gtk4::WidgetPaintable::new(Some(&w))), 0, 0);
        }
    });
    widget.add_controller(source);
}

/// The user's Desktop folder (`None` when it is home itself).
fn desktop_dir() -> Option<PathBuf> {
    let home = glib::home_dir();
    let d = glib::user_special_dir(glib::UserDirectory::Desktop)
        .unwrap_or_else(|| home.join("Desktop"));
    (d != home).then_some(d)
}

/// The user's Downloads folder (`None` when it is home itself).
fn downloads_dir() -> Option<PathBuf> {
    let home = glib::home_dir();
    let d = glib::user_special_dir(glib::UserDirectory::Downloads)
        .unwrap_or_else(|| home.join("Downloads"));
    (d != home).then_some(d)
}

fn trash_files_dir() -> PathBuf {
    glib::user_data_dir().join("Trash").join("files")
}

/// GIO can read `trash:///` (gvfs is running): it counts every trash,
/// mounted drives' too.
fn has_trash_vfs() -> bool {
    gio::Vfs::default()
        .supported_uri_schemes()
        .iter()
        .any(|s| s == "trash")
}

/// The Bin's item count: the items the Bin window lists (the home trash
/// and drives' `.Trash-$UID`), so the two always agree. Only names and
/// `.trashinfo` files are read.
async fn trash_items() -> u64 {
    crate::host::bin::item_count().await
}

/// Calls `changed` whenever `dir`'s entries change (it may not exist yet).
fn watch_dir(dir: &gio::File, changed: impl Fn() + 'static) -> Option<gio::FileMonitor> {
    let m = dir
        .monitor_directory(
            gio::FileMonitorFlags::WATCH_MOVES,
            None::<&gio::Cancellable>,
        )
        .ok()?;
    m.connect_changed(move |_, _, _, _| changed());
    Some(m)
}

const APPEARANCE: &str = "org.pikkoos.appearance";

/// `org.pikkoos.appearance`, when the installed schema has `desktop-icons`.
fn appearance_settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup(APPEARANCE, true)?;
    schema
        .has_key("desktop-icons")
        .then(|| gio::Settings::new(APPEARANCE))
}

/// Whether the desktop icons are wanted (Settings, Appearance:
/// `desktop-icons`). On when the key isn't installed.
pub fn enabled() -> bool {
    appearance_settings().is_none_or(|s| s.boolean("desktop-icons"))
}

/// Calls `changed` when `desktop-icons` changes. Keep the returned settings
/// alive for as long as it should be told.
pub fn watch_enabled(changed: impl Fn() + 'static) -> Option<gio::Settings> {
    let s = appearance_settings()?;
    s.connect_changed(Some("desktop-icons"), move |_, _| changed());
    Some(s)
}

/// The settings, when the installed schema has `pinned-files` (an older
/// one would abort the process on an unknown key).
fn settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup(SCHEMA, true)?;
    schema
        .has_key("pinned-files")
        .then(|| gio::Settings::new(SCHEMA))
}

/// The one native question: a card over `monitor` asking `question`, with
/// Cancel and Move to Bin. It holds the keyboard while it shows (so
/// Delete, then Enter, works), but Esc, Cancel, a click outside the card
/// or the window going away all answer no; `answer` is called once.
fn confirm(
    monitor: &gdk::Monitor,
    question: &str,
    answer: impl Fn(bool) + 'static,
) -> Option<gtk4::Window> {
    let app = gio::Application::default().and_downcast::<gtk4::Application>()?;
    let spec = LayerSpec {
        layer: Layer::Overlay,
        anchors: Edges::ALL,
        exclusive: 0,
        keyboard: KeyboardMode::Exclusive,
        monitor: Some(monitor.clone()),
        namespace: CONFIRM_NAMESPACE,
    };
    let window = layer::layer_window(&app, &spec);
    window.set_title(Some("Bin"));
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    card.add_css_class("pikko-bin-confirm");
    card.set_halign(gtk4::Align::Center);
    card.set_valign(gtk4::Align::Center);
    card.set_accessible_role(gtk4::AccessibleRole::AlertDialog);
    // The name in it is outside text: plain, never markup.
    let label = gtk4::Label::new(None);
    label.set_use_markup(false);
    label.set_text(question);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_max_width_chars(40);
    label.set_xalign(0.0);
    card.update_property(&[gtk4::accessible::Property::Label(question)]);
    let cancel = gtk4::Button::with_label("Cancel");
    let ok = gtk4::Button::with_label("Move to Bin");
    ok.add_css_class("suggested-action");
    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.append(&cancel);
    buttons.append(&ok);
    card.append(&label);
    card.append(&buttons);
    window.set_child(Some(&card));

    let answered = Rc::new(Cell::new(false));
    let answer = Rc::new(answer);
    let finish = {
        let (answered, answer, w) = (answered.clone(), answer.clone(), window.downgrade());
        move |yes: bool| {
            if answered.replace(true) {
                return;
            }
            answer(yes);
            if let Some(w) = w.upgrade() {
                w.close();
            }
        }
    };
    let f = finish.clone();
    cancel.connect_clicked(move |_| f(false));
    let f = finish.clone();
    ok.connect_clicked(move |_| f(true));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let f = finish.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            f(false);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    // A click outside the card is a no.
    let outside = gtk4::GestureClick::new();
    outside.set_button(0);
    let (f, c) = (finish.clone(), card.downgrade());
    outside.connect_pressed(move |g, _, x, y| {
        let Some(w) = g.widget() else { return };
        let inside = c.upgrade().is_some_and(|card| {
            w.pick(x, y, gtk4::PickFlags::DEFAULT)
                .is_some_and(|p| p == *card.upcast_ref::<gtk4::Widget>() || p.is_ancestor(&card))
        });
        if !inside {
            f(false);
        }
    });
    window.add_controller(outside);
    let f = finish;
    window.connect_close_request(move |_| {
        f(false);
        glib::Propagation::Proceed
    });
    window.present();
    ok.grab_focus();
    Some(window)
}

/// The icons' look (style guide): white labels with a shadow over the
/// wallpaper, a sky focus ring; the question card like the password
/// prompt's. Text is sized in points (9 pt is 12 px at 96 dpi): GTK scales
/// points, not pixels, with its font DPI, which is the text scale (Task 31).
fn ensure_css() {
    if CSS_ADDED.get() {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let css = gtk4::CssProvider::new();
    css.load_from_string(
        ".pikko-icon { border-radius: 12px; padding: 6px 4px; }\n\
         .pikko-icon:hover { background: rgba(255, 255, 255, 0.10); }\n\
         .pikko-icon:focus { background: rgba(143, 176, 255, 0.22); }\n\
         .pikko-icon:focus-visible { outline: 2px solid #8FB0FF; outline-offset: -2px; }\n\
         .pikko-icon:drop(active) { background: rgba(143, 176, 255, 0.35); }\n\
         .pikko-icon label { color: #FFFFFF; font-family: Inter; font-size: 9pt; \
           text-shadow: 0 1px 2px rgba(0, 0, 0, 0.8); }\n\
         .pikko-hc .pikko-icon label { background-color: #0E1116; color: #FFFFFF; \
           text-shadow: none; border-radius: 4px; padding: 0 4px; }\n\
         .pikko-bin-confirm { background: rgba(24, 28, 36, 0.96); color: #F2F4F8; \
           border-radius: 16px; padding: 24px; min-width: 320px; font-family: Inter; }\n\
         .pikko-bin-confirm button { border-radius: 10px; padding: 6px 16px; }\n\
         .pikko-bin-confirm button.suggested-action { background: #8FB0FF; color: #12151C; }\n\
         .pikko-bin-confirm *:focus-visible { outline: 2px solid #8FB0FF; }",
    );
    gtk4::style_context_add_provider_for_display(
        &display,
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    CSS_ADDED.set(true);
}
