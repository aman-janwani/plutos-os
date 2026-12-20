//! Filling a saved sign-in, only after a person's click.
//!
//! - `data/fill-world.js` runs in the page's top frame, in the script world
//!   [`FILL_WORLD`], never in the page's own world. It posts to the browser
//!   only that a password field got focus, or that a person submitted a form
//!   with a password (the one message with a value in it). See
//!   [`PageMessage`].
//! - The person's own focus in a password field offers the key icon
//!   ([`FillNote::KeyOffered`]); nothing takes the keyboard. The key icon
//!   opens the choice: a small window of its own, toplevel app id
//!   [`FILL_APP_ID`], which is on the never-show list: the assistant never
//!   sees it, and agentd refuses any click or typing aimed at it. There is no
//!   verb for filling. A click on a row fills, and so does the person's Enter
//!   on the chosen row (ADR-0037); the assistant's Enter never reaches the
//!   window, as its click doesn't.
//! - Every keyring call runs on a thread of its own ([`off_main`]): one can
//!   wait on the keyring's unlock prompt, and the window never waits with it.
//! - [`fill`] is the only place a secret is read, and only for the exact
//!   origin the sign-in was saved for, into the top frame of a normal window.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use pikko_browser_core::Origin;
use secrecy::{ExposeSecret, SecretString};
use webkit6::prelude::*;
use webkit6::{LoadEvent, UserContentInjectedFrames, UserScript, UserScriptInjectionTime, WebView};

use crate::passwords::{Keyring, Login, SaveOffer, WindowKind, offer_save};

/// The fill window's own toplevel app id (never-show).
pub const FILL_APP_ID: &str = "org.pikkoos.Browser.Fill";
/// The script world the fill script runs in.
pub const FILL_WORLD: &str = "plutos-fill";
/// The message handler, visible only inside [`FILL_WORLD`].
pub const FILL_HANDLER: &str = "plutosFill";
/// How long the fill window's buttons stay off after it appears, so a click
/// meant for the page can't land on "Fill".
pub const FILL_ARM_MS: u64 = 500;

/// The fill world's script (`data/fill-world.js`).
const WORLD_JS: &str = include_str!("../data/fill-world.js");
/// What the browser runs in the fill world after the person's click: the
/// values go in as arguments, never as script text.
const FILL_CALL: &str =
    "return globalThis.__plutosFillNow ? globalThis.__plutosFillNow(u, p, o) : false;";
/// The longest user name, password and origin a message may carry.
const MAX_USER: usize = 512;
const MAX_PASSWORD: usize = 4096;
const MAX_ORIGIN: usize = 2048;

/// What only [`fill`] can make: [`Keyring::secret`] asks for one, so no
/// other code can read a secret.
pub struct FillPass {
    _only_fill: (),
}

/// Which frame of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Top,
    /// A frame inside the page, with the origin it says it has.
    Sub(Option<Origin>),
}

/// A rectangle in the page's own coordinates.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// What the fill world tells the browser. Everything in it was said by the
/// page's process, so it only narrows: the origin that counts is always the
/// view's own.
pub enum PageMessage {
    /// A password field got focus. `by_person`: right after the person's own
    /// click or key.
    Focus {
        rect: Rect,
        origin: String,
        top: bool,
        by_person: bool,
    },
    /// A form with a password was submitted. `trusted`: by the person.
    Submit {
        trusted: bool,
        top: bool,
        origin: String,
        user: String,
        password: SecretString,
    },
}

impl fmt::Debug for PageMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageMessage::Focus {
                rect,
                origin,
                top,
                by_person,
            } => f
                .debug_struct("Focus")
                .field("rect", rect)
                .field("origin", origin)
                .field("top", top)
                .field("by_person", by_person)
                .finish(),
            PageMessage::Submit {
                trusted,
                top,
                origin,
                ..
            } => f
                .debug_struct("Submit")
                .field("trusted", trusted)
                .field("top", top)
                .field("origin", origin)
                .field("user", &"[user]")
                .field("password", &"[secret]")
                .finish(),
        }
    }
}

impl PageMessage {
    /// One message from the fill world, read strictly; `None` for anything
    /// else.
    pub fn parse(json: &str) -> Option<PageMessage> {
        #[derive(serde::Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum Wire {
            Focus {
                rect: Rect,
                origin: String,
                top: bool,
                by_person: bool,
            },
            Submit {
                trusted: bool,
                top: bool,
                origin: String,
                user: String,
                password: String,
            },
        }
        Some(match serde_json::from_str::<Wire>(json).ok()? {
            Wire::Focus {
                rect,
                origin,
                top,
                by_person,
            } => {
                let finite = [rect.x, rect.y, rect.w, rect.h]
                    .iter()
                    .all(|v| v.is_finite());
                if origin.len() > MAX_ORIGIN || !finite {
                    return None;
                }
                PageMessage::Focus {
                    rect,
                    origin,
                    top,
                    by_person,
                }
            }
            Wire::Submit {
                trusted,
                top,
                origin,
                user,
                password,
            } => {
                if origin.len() > MAX_ORIGIN
                    || user.len() > MAX_USER
                    || password.len() > MAX_PASSWORD
                {
                    return None;
                }
                PageMessage::Submit {
                    trusted,
                    top,
                    origin,
                    user,
                    password: SecretString::from(password),
                }
            }
        })
    }

    /// The frame the message came from, as the page says.
    pub fn frame(&self) -> Frame {
        let (top, origin) = match self {
            PageMessage::Focus { top, origin, .. } | PageMessage::Submit { top, origin, .. } => {
                (*top, origin)
            }
        };
        if top {
            Frame::Top
        } else {
            Frame::Sub(Origin::from_url(origin))
        }
    }
}

/// The sign-in the person clicked in the fill window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub origin: Origin,
    pub user: String,
}

/// Why nothing was filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRefused {
    /// Never in a private window.
    Private,
    /// The view is not on the exact origin the sign-in was saved for.
    OtherSite,
    /// No such sign-in in the keyring (any more).
    NoSuchLogin,
}

/// A secret on its way into one field, for one origin.
pub struct Fill {
    origin: Origin,
    user: String,
    secret: SecretString,
}

impl fmt::Debug for Fill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fill")
            .field("origin", &self.origin.to_string())
            .field("user", &"[user]")
            .field("secret", &"[secret]")
            .finish()
    }
}

impl Fill {
    pub fn origin(&self) -> &Origin {
        &self.origin
    }
    pub fn user(&self) -> &str {
        &self.user
    }
    pub fn secret(&self) -> &SecretString {
        &self.secret
    }
}

/// Reads the secret of `choice` for the page now in the view, if the view's
/// own address (`view_url`) is on exactly `choice.origin` and the window is
/// not private. Called only from the fill window's click. Only the view's top
/// frame is ever filled: the fill world runs there alone, and the browser
/// calls it in the main frame.
pub fn fill(
    keyring: &dyn Keyring,
    window: WindowKind,
    choice: &Choice,
    view_url: &str,
) -> Result<Fill, FillRefused> {
    if window == WindowKind::Private {
        return Err(FillRefused::Private);
    }
    let here = Origin::from_url(view_url).ok_or(FillRefused::OtherSite)?;
    if here != choice.origin {
        return Err(FillRefused::OtherSite);
    }
    if !keyring.find(&here).iter().any(|l| l.user == choice.user) {
        return Err(FillRefused::NoSuchLogin);
    }
    let secret = keyring
        .secret(&here, &choice.user, &FillPass { _only_fill: () })
        .ok_or(FillRefused::NoSuchLogin)?;
    Ok(Fill {
        origin: here,
        user: choice.user.clone(),
        secret,
    })
}

/// The origin whose key icon a focus message may offer: the person's own
/// focus in the top frame, on the origin of the view's own address
/// (`view_url`). `None` for a frame, a page's own focus, or another origin.
pub fn key_offer_for(msg: &PageMessage, view_url: &str) -> Option<Origin> {
    let PageMessage::Focus {
        by_person: true,
        top,
        origin,
        ..
    } = msg
    else {
        return None;
    };
    let here = Origin::from_url(view_url)?;
    (*top && Origin::from_url(origin).as_ref() == Some(&here)).then_some(here)
}

/// The fill world's script for a window of this kind: `None` in a private
/// window, where it is never added.
pub fn world_script(window: WindowKind) -> Option<&'static str> {
    match window {
        WindowKind::Normal => Some(WORLD_JS),
        WindowKind::Private => None,
    }
}

/// What happened, for the chrome (and the test rig). Never holds a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillNote {
    /// The person put focus in a password field of a site with saved
    /// sign-ins: the chrome shows the key icon. Nothing takes the keyboard.
    KeyOffered,
    /// The fill window opened with this many sign-ins.
    ChooserOpened {
        logins: usize,
    },
    /// The field was filled.
    Filled,
    /// The page had no field to fill, or had moved on.
    NotFilled,
    Refused(FillRefused),
    /// "Save" put the sign-in in the keyring.
    Saved,
    /// "Save" didn't: the keyring said no, or the window is private.
    NotSaved,
}

/// The keyring as the browser holds it: shared with the threads that call it.
pub type SharedKeyring = Arc<dyn Keyring + Send + Sync>;
/// Shows the save bar (`Some`) or hides it (`None`).
type OfferSink = Box<dyn Fn(Option<&SaveOffer>)>;

/// Runs `work` on a thread of its own, then `then` on the main thread with
/// what it returned. Every keyring call goes through here: one can wait on
/// the keyring's unlock prompt, and the window must never wait with it.
fn off_main<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(value) = rx.recv().await {
            then(value);
        }
    });
}

/// The pending save offer, and how many pages have come since it was made.
struct Pending {
    offer: SaveOffer,
    commits: u32,
}

/// Saved passwords for one page view: the fill world, the fill window and the
/// pending save offer. The chrome makes one per tab of a normal window (one
/// in a private window does nothing).
pub struct PageFill {
    view: WebView,
    window: WindowKind,
    keyring: SharedKeyring,
    parent: gtk4::Window,
    on_offer: OfferSink,
    on_note: Rc<dyn Fn(FillNote)>,
    pending: RefCell<Option<Pending>>,
    chooser: RefCell<Option<gtk4::Window>>,
    /// Counts the pages committed in the view. An answer from the keyring
    /// thread is used only if no page has committed since it was asked for.
    page: Cell<u64>,
}

impl PageFill {
    /// Adds the fill world to `view`'s pages (normal windows only) and
    /// listens to it. `on_offer` shows the save bar (`Some`) or hides it
    /// (`None`); `on_note` hears what happened.
    pub fn attach(
        view: &WebView,
        window: WindowKind,
        keyring: SharedKeyring,
        parent: &gtk4::Window,
        on_offer: impl Fn(Option<&SaveOffer>) + 'static,
        on_note: impl Fn(FillNote) + 'static,
    ) -> Rc<PageFill> {
        let me = Rc::new(PageFill {
            view: view.clone(),
            window,
            keyring,
            parent: parent.clone(),
            on_offer: Box::new(on_offer),
            on_note: Rc::new(on_note),
            pending: RefCell::new(None),
            chooser: RefCell::new(None),
            page: Cell::new(0),
        });
        if let Some(script) = world_script(window)
            && let Some(ucm) = view.user_content_manager()
        {
            ucm.add_script(&UserScript::for_world(
                script,
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                FILL_WORLD,
                &[],
                &[],
            ));
            ucm.register_script_message_handler(FILL_HANDLER, Some(FILL_WORLD));
            let weak = Rc::downgrade(&me);
            ucm.connect_script_message_received(Some(FILL_HANDLER), move |_, value| {
                if !value.is_string() {
                    return;
                }
                if let Some(me) = weak.upgrade()
                    && let Some(msg) = PageMessage::parse(&value.to_str())
                {
                    me.on_message(msg);
                }
            });
        }
        let weak = Rc::downgrade(&me);
        view.connect_load_changed(move |_, event| {
            let Some(me) = weak.upgrade() else {
                return;
            };
            match event {
                // A new page closes the fill window.
                LoadEvent::Started => me.close_chooser(),
                LoadEvent::Committed => me.page_committed(),
                _ => {}
            }
        });
        me
    }

    /// The address of the page now in the view, from the view itself.
    fn url(&self) -> String {
        self.view.uri().map(|u| u.to_string()).unwrap_or_default()
    }

    /// The origin of the page now in the view.
    fn here(&self) -> Option<Origin> {
        Origin::from_url(&self.url())
    }

    /// Whether the key icon shows: a normal window, on a page with sign-ins.
    /// Answered on the main thread once the keyring has.
    pub fn has_logins(&self, done: impl FnOnce(bool) + 'static) {
        let Some(here) = self.here().filter(|_| self.window == WindowKind::Normal) else {
            done(false);
            return;
        };
        let keyring = self.keyring.clone();
        off_main(move || !keyring.find(&here).is_empty(), done);
    }

    fn on_message(self: &Rc<Self>, msg: PageMessage) {
        if matches!(msg, PageMessage::Focus { .. }) {
            // The person's own focus in a password field: offer the key icon
            // if the site has sign-ins. Nothing opens by itself.
            let Some(here) = key_offer_for(&msg, &self.url()) else {
                return;
            };
            let keyring = self.keyring.clone();
            let origin = here.clone();
            let weak = Rc::downgrade(self);
            let page = self.page.get();
            off_main(
                move || !keyring.find(&origin).is_empty(),
                move |any| {
                    if let Some(me) = weak.upgrade()
                        && any
                        && me.page.get() == page
                        && me.here().as_ref() == Some(&here)
                    {
                        (me.on_note)(FillNote::KeyOffered);
                    }
                },
            );
            return;
        }
        let keyring = self.keyring.clone();
        let (window, url) = (self.window, self.url());
        let weak = Rc::downgrade(self);
        let page = self.page.get();
        off_main(
            move || offer_save(&*keyring, window, &url, msg),
            move |offer| {
                // An offer that comes back after a new page committed is
                // dropped: that page is not the one the person signed in on.
                if let Some(me) = weak.upgrade()
                    && let Some(offer) = offer
                    && me.page.get() == page
                    && me.here().as_ref() == Some(offer.origin())
                {
                    (me.on_offer)(Some(&offer));
                    *me.pending.borrow_mut() = Some(Pending { offer, commits: 0 });
                }
            },
        );
    }

    /// A page committed in the view. The offer stays for the page the sign-in
    /// itself loads, on the same site; any other page drops it.
    fn page_committed(&self) {
        self.page.set(self.page.get() + 1);
        let here = self.here();
        let gone = {
            let mut pending = self.pending.borrow_mut();
            let Some(p) = pending.as_mut() else {
                return;
            };
            p.commits += 1;
            let gone = p.commits > 1 || here.as_ref() != Some(p.offer.origin());
            if gone {
                *pending = None;
            }
            gone
        };
        if gone {
            (self.on_offer)(None);
        }
    }

    /// The key icon: the fill window for the page now in the view.
    pub fn open_chooser(self: &Rc<Self>) {
        if self.window == WindowKind::Private {
            (self.on_note)(FillNote::Refused(FillRefused::Private));
            return;
        }
        let Some(here) = self.here() else {
            return;
        };
        let keyring = self.keyring.clone();
        let origin = here.clone();
        let weak = Rc::downgrade(self);
        let page = self.page.get();
        off_main(
            move || keyring.find(&origin),
            move |logins| {
                if let Some(me) = weak.upgrade()
                    && !logins.is_empty()
                    && me.page.get() == page
                    && me.here().as_ref() == Some(&here)
                {
                    me.show_chooser(here, &logins);
                }
            },
        );
    }

    fn show_chooser(self: &Rc<Self>, here: Origin, logins: &[Login]) {
        self.close_chooser();
        let weak = Rc::downgrade(self);
        let origin = here.clone();
        let win = chooser_window(&self.parent, &here, logins, move |user| {
            if let Some(me) = weak.upgrade() {
                me.picked(Choice {
                    origin: origin.clone(),
                    user,
                });
            }
        });
        // Closed by Escape or by the compositor: forget it.
        let weak = Rc::downgrade(self);
        win.connect_close_request(move |w| {
            if let Some(me) = weak.upgrade() {
                let mut shown = me.chooser.borrow_mut();
                if shown.as_ref() == Some(w) {
                    *shown = None;
                }
            }
            glib::Propagation::Proceed
        });
        (self.on_note)(FillNote::ChooserOpened {
            logins: logins.len(),
        });
        *self.chooser.borrow_mut() = Some(win);
    }

    fn close_chooser(&self) {
        let win = self.chooser.borrow_mut().take();
        if let Some(win) = win {
            win.close();
        }
    }

    /// The person clicked a sign-in in the fill window.
    fn picked(self: &Rc<Self>, choice: Choice) {
        self.close_chooser();
        let keyring = self.keyring.clone();
        let (window, url) = (self.window, self.url());
        let weak = Rc::downgrade(self);
        off_main(
            move || fill(&*keyring, window, &choice, &url),
            move |result| {
                let Some(me) = weak.upgrade() else {
                    return;
                };
                match result {
                    Ok(f) => fill_into(&me.view, f, me.on_note.clone()),
                    Err(why) => (me.on_note)(FillNote::Refused(why)),
                }
            },
        );
    }

    /// The save bar's answer: "Save" (`true`) or "Not now".
    pub fn answer_save(&self, save: bool) {
        let pending = self.pending.borrow_mut().take();
        (self.on_offer)(None);
        let Some(Pending { offer, .. }) = pending else {
            return;
        };
        if !save {
            return;
        }
        let keyring = self.keyring.clone();
        let window = self.window;
        let note = self.on_note.clone();
        off_main(
            move || offer.save(&*keyring, window).is_ok(),
            move |saved| {
                note(if saved {
                    FillNote::Saved
                } else {
                    FillNote::NotSaved
                })
            },
        );
    }
}

/// Puts the sign-in into the page's top frame, from the fill world, which
/// checks again that the document is on the same origin. The secret goes in
/// as an argument and is dropped here.
fn fill_into(view: &WebView, f: Fill, note: Rc<dyn Fn(FillNote)>) {
    let args = glib::VariantDict::new(None);
    args.insert_value("u", &f.user().to_variant());
    args.insert_value("p", &f.secret().expose_secret().to_variant());
    args.insert_value("o", &f.origin().to_string().to_variant());
    let args = args.end();
    drop(f);
    view.call_async_javascript_function(
        FILL_CALL,
        Some(&args),
        Some(FILL_WORLD),
        None,
        gio::Cancellable::NONE,
        move |result| {
            // The error, if any, is never logged: it is the page's to word.
            let filled = matches!(result, Ok(v) if v.is_boolean() && v.to_boolean());
            note(if filled {
                FillNote::Filled
            } else {
                FillNote::NotFilled
            });
        },
    );
}

/// The fill window: one row per saved sign-in, "<user>  Fill". Its toplevel
/// app id is [`FILL_APP_ID`] from before it maps. The rows wait
/// [`FILL_ARM_MS`] after the window shows; then the first one is chosen. A
/// click on a row fills, and so does Enter on the chosen row, as the
/// founder decided (ADR-0037); the arrow keys and Tab choose another, Space
/// never fills, and Escape closes the window. The assistant can do none of
/// it: the window is never-show, so agentd refuses its clicks and its keys
/// while the window has the keyboard.
fn chooser_window(
    parent: &gtk4::Window,
    origin: &Origin,
    logins: &[Login],
    on_pick: impl Fn(String) + 'static,
) -> gtk4::Window {
    let win = gtk4::Window::new();
    win.set_title(Some(&format!("Sign in to {origin}")));
    win.set_transient_for(Some(parent));
    win.set_decorated(false);
    win.set_resizable(false);
    win.set_default_size(320, 56 * logins.len().clamp(1, 8) as i32);

    let rows = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    rows.set_homogeneous(true);
    let on_pick = Rc::new(on_pick);
    let mut buttons = Vec::new();
    for login in logins {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        let name = gtk4::Label::new(Some(if login.user.is_empty() {
            "No user name"
        } else {
            login.user.as_str()
        }));
        name.set_hexpand(true);
        name.set_xalign(0.0);
        row.append(&name);
        row.append(&gtk4::Label::new(Some("Fill")));
        let button = gtk4::Button::new();
        button.set_child(Some(&row));
        button.set_focus_on_click(false);
        button.set_sensitive(false);
        button.set_vexpand(true);
        let user = login.user.clone();
        let pick = on_pick.clone();
        button.connect_clicked(move |_| pick(user.clone()));
        rows.append(&button);
        buttons.push(button);
    }
    win.set_child(Some(&rows));

    // Seen before the rows: Enter fills the chosen row the way a click on it
    // does, and a row's own key bindings (Space) never fill.
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = win.downgrade();
    let rows: Vec<glib::WeakRef<gtk4::Button>> = buttons.iter().map(|b| b.downgrade()).collect();
    keys.connect_key_pressed(move |_, key, _, _| match key {
        gdk::Key::Escape => {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
            glib::Propagation::Stop
        }
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
            // Nothing is chosen before the rows are armed.
            if let Some(row) = rows
                .iter()
                .filter_map(glib::WeakRef::upgrade)
                .find(|b| b.is_sensitive() && b.has_focus())
            {
                row.emit_clicked();
            }
            glib::Propagation::Stop
        }
        gdk::Key::space | gdk::Key::KP_Space => glib::Propagation::Stop,
        _ => glib::Propagation::Proceed,
    });
    win.add_controller(keys);

    win.connect_map(move |_| {
        let buttons = buttons.clone();
        glib::timeout_add_local_once(Duration::from_millis(FILL_ARM_MS), move || {
            for b in &buttons {
                b.set_sensitive(true);
            }
            if let Some(first) = buttons.first() {
                first.grab_focus();
            }
        });
    });
    win.present();
    // GTK names the toplevel when it is created, in present(), after the
    // program's name; it is renamed here, before control returns to the main
    // loop, so the compositor has the fill window's own id before its first
    // frame (and before it maps).
    if let Some(surface) = win.surface()
        && let Ok(toplevel) = surface.downcast::<gdk4_wayland::WaylandToplevel>()
    {
        toplevel.set_application_id(FILL_APP_ID);
    }
    win
}
