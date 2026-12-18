//! The native wallpaper: one picture per screen, drawn once per screen size
//! on a background-layer window, and the "glass" slices (the wallpaper
//! behind the menu bar and the dock, blurred once at 1/8 scale) that the web
//! surfaces show as their backdrop.
//!
//! - The picture is decoded away from the main thread, straight to the size
//!   the screen needs, when a screen is attached, when its size or scale
//!   changes, or when its wallpaper choice changes. Only the finished pixels
//!   stay (the window shows them, the slices are cut from them).
//! - It is drawn [`DRIFT`] pixels wider than the screen and drifts slowly
//!   across them. It stands still with reduced motion, on battery saver,
//!   while a window is open, and where the CPU would do the drawing.
//! - The choice is `wallpaper::resolve` over `org.pikkoos.appearance
//!   wallpaper-mode` (a bundled picture, a kept photo, a slideshow of the
//!   kept photos, or one of the four by time of day), `wallpaper-photo`,
//!   `slideshow-minutes`, `org.pikkoos.shell wallpaper` (the bundled one)
//!   and the clock ([`crate::services::clock::Clock`]). A screen's own
//!   bundled entry in `wallpaper-per-output` still wins. It is worked out
//!   again when a key changes and every minute; the pixels are drawn again
//!   only when the answer or the screen changed, and only the current
//!   picture is kept. A photo that is missing or unreadable shows the
//!   bundled picture instead.
//! - Slices are served on `pikko://shell/glass/<output>/<menubar|dock>.png`
//!   through [`Wallpapers::serve`], and small copies of the four pictures,
//!   for the picker, on `pikko://shell/wallpaper/thumbs/<name>.jpg`.
//! - The surface takes clicks only where the desktop icons are (on the main
//!   display, [`super::icons`]); everywhere else they go through, as if
//!   there were no surface.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, graphene, gsk};
use gtk4_layer_shell::{KeyboardMode, Layer};
use pikko_shell_core::glass::{self, Region};
use pikko_shell_core::wallpaper::{
    DEFAULT_WALLPAPER, DRIFT, bundled as bundled_name, drift_at, effective,
};
use pikko_syscore::prefs::BUNDLED_WALLPAPERS;
use pikko_syscore::wallpaper::{Source, WallpaperMode, resolve};
use pikko_web_host::layer::{Edges, LayerSpec, layer_window, set_input_rects};

use crate::services::clock::{Clock, system_clock, zone_view};
use crate::services::wallpaper_photos;

/// The schema that holds the bundled choice.
const SCHEMA: &str = "org.pikkoos.shell";
/// The schema that holds the mode, the photo and the slideshow's minutes.
const APPEARANCE: &str = "org.pikkoos.appearance";
/// The size of the bundled pictures.
const PICTURE: (u32, u32) = (3840, 2160);
/// Where the tree is in them: what stays in view on a screen of another shape.
const TREE: (f64, f64) = (0.78, 0.45);
/// How often a drifting picture is moved: half a pixel a second needs no more.
const DRIFT_STEP: std::time::Duration = std::time::Duration::from_millis(100);
/// The menu bar reserves 32 px.
pub const MENU_BAR_HEIGHT: u32 = 32;
/// The dock's height until the dock says otherwise (see [`Wallpapers::set_dock_height`]).
pub const DEFAULT_DOCK_HEIGHT: u32 = 96;

/// One of the four wallpapers shipped with Pikko
/// (`desktop/session/data/wallpapers`): the name, the picture, a small copy.
struct Bundled(&'static str, &'static [u8], &'static [u8]);

macro_rules! bundled_picture {
    ($name:literal) => {
        Bundled(
            $name,
            include_bytes!(concat!("../../../session/data/wallpapers/", $name, ".jpg")),
            include_bytes!(concat!(
                "../../../session/data/wallpapers/thumbs/",
                $name,
                ".jpg"
            )),
        )
    };
}

static BUNDLED: [Bundled; 4] = [
    bundled_picture!("sunrise"),
    bundled_picture!("dawn"),
    bundled_picture!("night"),
    bundled_picture!("monsoon"),
];

/// Which part of the wallpaper a glass slice is cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlassRegion {
    /// The strip behind the 32 px menu bar, along the top.
    MenuBar,
    /// The strip behind the dock, along the bottom, `height` logical pixels tall.
    Dock { height: u32 },
}

/// What a screen is to show.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    /// One of the four bundled pictures.
    Bundled(&'static str),
    /// A kept photo, by its host-issued name.
    Photo(String),
}

/// What a screen is to show, its logical size and its scale.
type Wanted = (Shown, (u32, u32), u32);

/// What was drawn for a screen.
struct Rendered {
    /// What was asked for (a photo that could not be drawn is shown as the
    /// bundled picture, but the ask stays the photo, so it is not tried
    /// again every minute).
    wanted: Shown,
    /// The screen's size in logical pixels, and its scale. The pixels are
    /// [`DRIFT`] logical pixels wider.
    logical: (u32, u32),
    scale: u32,
    /// Premultiplied BGRA, `stride` bytes a row, shared with the texture.
    pixels: glib::Bytes,
    stride: usize,
    /// Slices already cut from these pixels.
    slices: HashMap<GlassRegion, glib::Bytes>,
}

struct Inner {
    monitor: gdk::Monitor,
    window: gtk4::Window,
    /// The picture, with the desktop icons over it on the main display.
    overlay: gtk4::Overlay,
    icons: RefCell<Option<gtk4::Widget>>,
    /// Holds the picture, which is wider than the screen, and moves it.
    room: gtk4::Fixed,
    picture: gtk4::Picture,
    /// How long it has drifted, in seconds (only while it moves).
    drifted: Cell<f64>,
    /// What is being drawn now, so an older drawing never replaces it.
    drawing: RefCell<Option<Wanted>>,
    settings: Option<gio::Settings>,
    /// `org.pikkoos.appearance`, when the installed schema has the keys.
    appearance: Option<gio::Settings>,
    clock: Rc<dyn Clock>,
    rendered: RefCell<Option<Rendered>>,
    handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for (obj, id) in self.handlers.take() {
            obj.disconnect(id);
        }
    }
}

/// One screen's wallpaper: a background-layer window showing the picture.
#[derive(Clone)]
pub struct WallpaperSurface(Rc<Inner>);

thread_local! {
    static SURFACES: RefCell<Vec<Weak<Inner>>> = const { RefCell::new(Vec::new()) };
    static DOCK_HEIGHT: Cell<u32> = const { Cell::new(DEFAULT_DOCK_HEIGHT) };
    /// Whether a window is open on the desktop, and whether things may move.
    static COVERED: Cell<bool> = const { Cell::new(false) };
    static MOTION: Cell<bool> = const { Cell::new(true) };
    /// Called after any screen's wallpaper is drawn again (new slices).
    static ON_DRAWN: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

/// The wallpapers of every screen.
pub struct Wallpapers;

impl Wallpapers {
    /// Puts the wallpaper on `monitor`: a background-layer window anchored
    /// on every edge, with the picture drawn for the screen's size. It
    /// follows the GSettings choice and the screen's size and scale.
    pub fn attach(app: &gtk4::Application, monitor: &gdk::Monitor) -> WallpaperSurface {
        Self::attach_as(app, monitor, Layer::Background, "pikko-wallpaper")
    }

    /// A first-run cover: the same picture on the overlay layer, hiding
    /// whatever is under it on that screen. It takes every click (nothing
    /// goes through to the desktop) and never the keyboard. It is not a
    /// source of glass slices: the screen's own wallpaper is.
    pub fn attach_cover(
        app: &gtk4::Application,
        monitor: &gdk::Monitor,
        namespace: &'static str,
    ) -> WallpaperSurface {
        Self::attach_as(app, monitor, Layer::Overlay, namespace)
    }

    fn attach_as(
        app: &gtk4::Application,
        monitor: &gdk::Monitor,
        layer: Layer,
        namespace: &'static str,
    ) -> WallpaperSurface {
        let cover = layer == Layer::Overlay;
        let spec = LayerSpec {
            layer,
            anchors: Edges::ALL,
            exclusive: -1,
            keyboard: KeyboardMode::None,
            monitor: Some(monitor.clone()),
            namespace,
        };
        let window = layer_window(app, &spec);
        let picture = gtk4::Picture::new();
        picture.set_content_fit(gtk4::ContentFit::Fill);
        picture.set_can_shrink(true);
        let room = gtk4::Fixed::new();
        room.put(&picture, 0.0, 0.0);
        // The picture is wider than the screen; the window must not be.
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&gtk4::Box::new(gtk4::Orientation::Vertical, 0)));
        overlay.add_overlay(&room);
        overlay.set_clip_overlay(&room, true);
        window.set_child(Some(&overlay));
        // Clicks go through (to the compositor's desktop) until icons are
        // put here; a cover takes them all.
        if !cover {
            set_input_rects(&window, &[]);
        }

        let inner = Rc::new(Inner {
            monitor: monitor.clone(),
            window,
            overlay,
            icons: RefCell::new(None),
            room,
            picture,
            drifted: Cell::new(0.0),
            drawing: RefCell::new(None),
            settings: settings(),
            appearance: appearance_settings(),
            clock: system_clock(),
            rendered: RefCell::new(None),
            handlers: RefCell::new(Vec::new()),
        });
        let surface = WallpaperSurface(inner.clone());

        let on_change = |inner: &Rc<Inner>| {
            let weak = Rc::downgrade(inner);
            move || {
                if let Some(inner) = weak.upgrade() {
                    inner.refresh();
                }
            }
        };
        let mut handlers = Vec::new();
        {
            let f = on_change(&inner);
            let id = monitor.connect_geometry_notify(move |_| f());
            handlers.push((monitor.clone().upcast::<glib::Object>(), id));
            let f = on_change(&inner);
            let id = monitor.connect_scale_notify(move |_| f());
            handlers.push((monitor.clone().upcast::<glib::Object>(), id));
            // The name can arrive after the screen does.
            let f = on_change(&inner);
            let id = monitor.connect_connector_notify(move |_| f());
            handlers.push((monitor.clone().upcast::<glib::Object>(), id));
            if let Some(s) = &inner.settings {
                let f = on_change(&inner);
                let id = s.connect_changed(None, move |_, _| f());
                handlers.push((s.clone().upcast::<glib::Object>(), id));
            }
            if let Some(s) = &inner.appearance {
                let f = on_change(&inner);
                let id = s.connect_changed(None, move |_, _| f());
                handlers.push((s.clone().upcast::<glib::Object>(), id));
            }
        }
        *inner.handlers.borrow_mut() = handlers;

        // Time of day and the slideshow move with the clock: look again
        // every minute. Nothing is drawn unless the answer changed.
        {
            let weak = Rc::downgrade(&inner);
            glib::timeout_add_local(tick_period(), move || match weak.upgrade() {
                Some(inner) => {
                    inner.refresh();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
        }

        inner.refresh();
        inner.window.present();
        if !cover && inner.can_drift() {
            let weak = Rc::downgrade(&inner);
            let saver = gio::PowerProfileMonitor::get_default();
            glib::timeout_add_local(DRIFT_STEP, move || match weak.upgrade() {
                Some(inner) => {
                    let still = COVERED.get() || !MOTION.get() || saver.is_power_saver_enabled();
                    if !still {
                        inner.drift();
                    }
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
        }
        if !cover {
            SURFACES.with_borrow_mut(|v| {
                v.retain(|w| w.strong_count() > 0);
                v.push(Rc::downgrade(&inner));
            });
        }
        surface
    }

    /// Calls `f` (on the main loop, soon after) whenever a wallpaper has been
    /// drawn again, so surfaces showing its glass can load the new slices.
    pub fn connect_drawn(f: impl Fn() + 'static) {
        ON_DRAWN.with_borrow_mut(|v| v.push(Rc::new(f)));
    }

    /// Whether a window is open: the picture stands still behind it.
    pub fn set_covered(covered: bool) {
        COVERED.set(covered);
    }

    /// Whether things may move (not with reduced motion).
    pub fn set_motion(on: bool) {
        MOTION.set(on);
    }

    /// Tells the glass slices how tall the dock is (logical pixels), as
    /// the host lays the screens out (`watch_outputs`).
    pub fn set_dock_height(height: u32) {
        DOCK_HEIGHT.set(height.clamp(1, 1024));
    }

    /// `pikko://shell/glass/<output>/<menubar|dock>.png` as a [`scheme::Dynamic`]
    /// key (`glass/<output>/<menubar|dock>.png`): the PNG, or `None` for a
    /// screen or a region that does not exist. Also the picker's
    /// thumbnails: `wallpaper/thumbs/<name>.jpg` is that picture, small.
    ///
    /// [`scheme::Dynamic`]: pikko_web_host::scheme::Dynamic
    pub fn serve(key: &str) -> Option<(glib::Bytes, String)> {
        if let Some(thumb) = key.strip_prefix("wallpaper/thumbs/") {
            let Bundled(_, _, small) = bundled(thumb.strip_suffix(".jpg")?)?;
            return Some((glib::Bytes::from_static(small), "image/jpeg".to_owned()));
        }
        let rest = key.strip_prefix("glass/")?;
        let (output, file) = rest.split_once('/')?;
        let region = match file.strip_suffix(".png")? {
            "menubar" => GlassRegion::MenuBar,
            "dock" => GlassRegion::Dock {
                height: DOCK_HEIGHT.get(),
            },
            _ => return None,
        };
        let surface = SURFACES.with_borrow(|v| {
            v.iter()
                .filter_map(Weak::upgrade)
                .find(|i| i.output() == output)
        })?;
        let png = WallpaperSurface(surface).glass_slice(region)?;
        Some((png, "image/png".to_owned()))
    }
}

/// The settings, or `None` where the schema is not installed (a missing
/// schema would abort the process, so look first).
fn settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    source.lookup(SCHEMA, true)?;
    Some(gio::Settings::new(SCHEMA))
}

/// `org.pikkoos.appearance`, when the installed schema has the three keys
/// this reads (an older one would abort the process on an unknown key).
fn appearance_settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup(APPEARANCE, true)?;
    ["wallpaper-mode", "wallpaper-photo", "slideshow-minutes"]
        .iter()
        .all(|k| schema.has_key(k))
        .then(|| gio::Settings::new(APPEARANCE))
}

/// Picking a bundled picture for every screen in the shell's own picker
/// means "show this one": the mode goes back to `bundled` (a photo, a
/// slideshow or time of day would otherwise hide the pick).
pub fn use_bundled_mode() {
    if let Some(a) = appearance_settings()
        && a.string("wallpaper-mode") != "bundled"
    {
        let _ = a.set_string("wallpaper-mode", "bundled");
    }
}

/// How often the choice is looked at: a minute (under test hooks,
/// `PIKKO_WALLPAPER_TICK_S` seconds, so a rig doesn't wait).
fn tick_period() -> std::time::Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(s) = std::env::var("PIKKO_WALLPAPER_TICK_S")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|s| (1..=60).contains(s))
    {
        return std::time::Duration::from_secs(s);
    }
    std::time::Duration::from_secs(60)
}

/// The `wallpaper` and `wallpaper-per-output` keys as they are now
/// (sunrise and none without the schema).
pub fn read_choice(settings: Option<&gio::Settings>) -> (String, BTreeMap<String, String>) {
    let Some(s) = settings else {
        return (String::new(), BTreeMap::new());
    };
    let per_output = s
        .value("wallpaper-per-output")
        .get::<HashMap<String, String>>()
        .unwrap_or_default()
        .into_iter()
        .collect();
    (s.string("wallpaper").to_string(), per_output)
}

fn bundled(name: &str) -> Option<&'static Bundled> {
    BUNDLED.iter().find(|Bundled(n, _, _)| *n == name)
}

impl Inner {
    /// The screen's connector name, "" until it is known.
    fn output(&self) -> String {
        self.monitor
            .connector()
            .map(|c| c.to_string())
            .unwrap_or_default()
    }

    /// The wallpaper this screen should show now.
    fn choice(&self) -> Shown {
        let (default, per_output) = read_choice(self.settings.as_ref());
        let output = self.output();
        // A screen's own bundled choice wins in every mode.
        if let Some(own) = per_output
            .get(&output)
            .filter(|n| BUNDLED_WALLPAPERS.contains(&n.as_str()))
            .and_then(|n| bundled_name(n))
        {
            return Shown::Bundled(own);
        }
        let bundled = effective(&default, &BTreeMap::new(), "");
        let Some(a) = &self.appearance else {
            return Shown::Bundled(bundled);
        };
        let mode = match a.string("wallpaper-mode").as_str() {
            "photo" => WallpaperMode::Photo,
            "slideshow" => WallpaperMode::Slideshow,
            "time-of-day" => WallpaperMode::TimeOfDay,
            _ => WallpaperMode::Bundled,
        };
        let photo = a.string("wallpaper-photo");
        let slideshow = if mode == WallpaperMode::Slideshow {
            wallpaper_photos::list()
        } else {
            Vec::new()
        };
        let minutes = u32::try_from(a.int("slideshow-minutes").clamp(5, 1440)).unwrap_or(30);
        let now = self.clock.now();
        let (time, sun) = if mode == WallpaperMode::TimeOfDay {
            zone_view(self.clock.as_ref())
        } else {
            (now.time(), None)
        };
        match resolve(
            mode,
            bundled,
            photo.as_str(),
            &slideshow,
            minutes,
            u64::try_from(now.timestamp()).unwrap_or(0),
            sun,
            time,
        ) {
            Source::Bundled(n) => Shown::Bundled(bundled_name(&n).unwrap_or(DEFAULT_WALLPAPER)),
            Source::Photo(n) => Shown::Photo(n),
        }
    }

    /// Draws again if the choice, the size or the scale changed. The drawing
    /// is done away from the main thread; what shows now stays until then.
    fn refresh(self: &Rc<Self>) {
        let geo = self.monitor.geometry();
        let logical = (
            u32::try_from(geo.width()).unwrap_or(0).max(1),
            u32::try_from(geo.height()).unwrap_or(0).max(1),
        );
        let scale = self.monitor.scale().ceil().clamp(1.0, 4.0) as u32;
        let wanted: Wanted = (self.choice(), logical, scale);
        if self.drawing.borrow().as_ref() == Some(&wanted) {
            return;
        }
        if self.drawing.borrow().is_none()
            && let Some(r) = &*self.rendered.borrow()
            && (&r.wanted, r.logical, r.scale) == (&wanted.0, logical, scale)
        {
            return;
        }
        *self.drawing.borrow_mut() = Some(wanted.clone());
        // A photo that is gone or unreadable shows the bundled picture (the
        // one the settings name, else the default).
        let instead = match &wanted.0 {
            Shown::Bundled(n) => *n,
            Shown::Photo(_) => {
                let (default, _) = read_choice(self.settings.as_ref());
                effective(&default, &BTreeMap::new(), "")
            }
        };
        let (w, h) = ((logical.0 + DRIFT) * scale, logical.1 * scale);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let shown = wanted.0.clone();
            let drawn = gio::spawn_blocking(move || {
                let photo = match &shown {
                    Shown::Photo(name) => wallpaper_photos::render_cover(name, w, h),
                    Shown::Bundled(_) => None,
                };
                photo.or_else(|| {
                    let Bundled(_, data, _) = bundled(instead)?;
                    wallpaper_photos::render_bytes(data, PICTURE, TREE, w, h)
                })
            })
            .await
            .ok()
            .flatten();
            let Some(inner) = weak.upgrade() else { return };
            // Something else was asked for meanwhile: that drawing is on its way.
            if inner.drawing.borrow().as_ref() != Some(&wanted) {
                return;
            }
            inner.drawing.take();
            match drawn {
                Some((pixels, stride)) => inner.show(wanted, (w, h), pixels, stride),
                None => eprintln!("pikko-shell: could not draw the wallpaper"),
            }
        });
    }

    /// Puts a finished drawing on the screen.
    fn show(&self, wanted: Wanted, size: (u32, u32), pixels: glib::Bytes, stride: usize) {
        let (wanted, logical, scale) = wanted;
        let side = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        let texture = gdk::MemoryTexture::new(
            side(size.0),
            side(size.1),
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &pixels,
            stride,
        );
        self.picture.set_paintable(Some(&texture));
        self.picture
            .set_size_request(side(logical.0 + DRIFT), side(logical.1));
        self.place();
        *self.rendered.borrow_mut() = Some(Rendered {
            wanted,
            logical,
            scale,
            pixels,
            stride,
            slices: HashMap::new(),
        });
        // Outside this call: listeners may touch other surfaces.
        glib::idle_add_local_once(|| {
            for f in ON_DRAWN.with_borrow(Clone::clone) {
                f();
            }
        });
    }

    /// Whether this window may drift: not where the CPU draws it, since
    /// moving a whole screen would keep it busy.
    fn can_drift(&self) -> bool {
        self.window
            .renderer()
            .is_some_and(|r| !r.is::<gsk::CairoRenderer>())
    }

    fn drift(&self) {
        self.drifted
            .set(self.drifted.get() + DRIFT_STEP.as_secs_f64());
        self.place();
    }

    /// Moves the picture to where its drift has come.
    fn place(&self) {
        let x = -drift_at(self.drifted.get()) as f32;
        let to = gsk::Transform::new().translate(&graphene::Point::new(x, 0.0));
        self.room.set_child_transform(&self.picture, Some(&to));
    }
}

impl WallpaperSurface {
    /// The screen's connector name (`HDMI-A-1`).
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn output(&self) -> String {
        self.0.output()
    }

    pub fn monitor(&self) -> &gdk::Monitor {
        &self.0.monitor
    }

    pub fn window(&self) -> &gtk4::Window {
        &self.0.window
    }

    /// The bundled picture it shows, or `None` for a person's own.
    pub fn shown(&self) -> Option<&'static str> {
        match self.0.choice() {
            Shown::Bundled(n) => Some(n),
            Shown::Photo(_) => None,
        }
    }

    /// Puts `icons` over the picture (`None`: takes them away). The caller
    /// sets where the surface takes clicks.
    pub fn set_icons(&self, icons: Option<&gtk4::Widget>) {
        if let Some(old) = self.0.icons.take() {
            self.0.overlay.remove_overlay(&old);
        }
        if let Some(w) = icons {
            self.0.overlay.add_overlay(w);
            *self.0.icons.borrow_mut() = Some(w.clone());
        }
    }

    /// Whether this is the same screen's surface as `other`.
    pub fn same(&self, other: &WallpaperSurface) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Removes the surface (the screen went away).
    pub fn close(&self) {
        self.0.window.close();
    }

    /// The wallpaper behind `region`, shrunk to 1/8 and blurred once (box
    /// blur, three passes), as a PNG. Cut on first use, then kept until the
    /// wallpaper is drawn again.
    pub fn glass_slice(&self, region: GlassRegion) -> Option<glib::Bytes> {
        let mut guard = self.0.rendered.borrow_mut();
        let r = guard.as_mut()?;
        if let Some(png) = r.slices.get(&region) {
            return Some(png.clone());
        }
        let (lw, lh) = r.logical;
        let strip = match region {
            GlassRegion::MenuBar => MENU_BAR_HEIGHT,
            GlassRegion::Dock { height } => height,
        }
        .clamp(1, lh);
        let top = match region {
            GlassRegion::MenuBar => 0,
            GlassRegion::Dock { .. } => lh - strip,
        };
        // The picture's resting place: the middle of its room to drift.
        let src = Region {
            x: DRIFT / 2 * r.scale,
            y: top * r.scale,
            w: lw * r.scale,
            h: strip * r.scale,
        };
        let (dw, dh, px) = glass::glass(
            &r.pixels,
            (lw + DRIFT) * r.scale,
            lh * r.scale,
            r.stride,
            src,
            lw,
            strip,
        );
        let texture = gdk::MemoryTexture::new(
            i32::try_from(dw).ok()?,
            i32::try_from(dh).ok()?,
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &glib::Bytes::from_owned(px),
            usize::try_from(dw).ok()? * 4,
        );
        let png = texture.save_to_png_bytes();
        r.slices.insert(region, png.clone());
        Some(png)
    }
}
