//! The native password prompt: a GTK card on its own overlay layer surface
//! that takes the whole keyboard (`Exclusive`) while it is shown. Web code
//! never sees it or what is typed in it.
//!
//! - It is one window with one root element (the card), so it can be
//!   registered as a protected surface later ([`current`] gives its window:
//!   its monitor, size and handle).
//! - The field is a `GtkPasswordEntry` (AT-SPI role "password text"; its
//!   text is not readable through AT-SPI while hidden), with a show-text
//!   toggle, labelled "Password for {name}". The name is outside text that
//!   the caller made plain; GTK shows it as text, never markup.
//! - **Connect** (or Enter), once the text can be a Wi-Fi password, reads the text, clears the field at once and
//!   hands the text to the caller; **Cancel** or Esc clears it and answers
//!   `None`. The text is never logged.

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{KeyboardMode, Layer};

use crate::host::layer::{self, Edges, LayerSpec};
use crate::protect;
use pikko_shell_core::protected::Rect;
use pikko_shell_core::wifi::{PASSWORD_HINT, password_ok, prompt_label};

/// The prompt's layer-shell namespace.
pub const NAMESPACE: &str = "pikko-secret-prompt";

thread_local! {
    static CURRENT: RefCell<Option<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(None) };
    static CSS_ADDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The prompt's window while one is open (for protected-surface
/// registration and the test hooks).
pub fn current() -> Option<gtk4::Window> {
    CURRENT.with(|c| c.borrow().as_ref().and_then(glib::WeakRef::upgrade))
}

/// The registry id and name of the prompt: a protected surface, so computer
/// control never reads, captures or types into it. Its show-text toggle
/// makes the password readable through AT-SPI, so nothing may read it.
const PROTECTED_ID: &str = "secret_prompt";
const PROTECTED_WHAT: &str = "secret prompt";

/// The prompt's rectangle in layout points. Where the output is unknown the
/// whole plane counts: protecting too much is the safe way to be wrong.
fn protected_rect(win: &gtk4::Window) -> Rect {
    match layer::surface_origin(win) {
        Some(o) if win.width() > 0 && win.height() > 0 => {
            Rect::new(o.x, o.y, f64::from(win.width()), f64::from(win.height()))
        }
        _ => Rect::new(-100_000.0, -100_000.0, 200_000.0, 200_000.0),
    }
}

/// Re-reads the open prompt's place (before a snapshot).
pub fn refresh_protected() {
    if let Some(w) = current().filter(gtk4::prelude::WidgetExt::is_mapped) {
        let rect = protected_rect(&w);
        protect::with(|r| r.set_native(PROTECTED_ID, PROTECTED_WHAT, rect));
    }
}

/// Shows the prompt for `network_name` under `title`. Resolves to the
/// typed text on Connect, `None` on Cancel, Esc or the prompt going away.
/// Dropping the future closes the prompt.
pub fn ask(
    title: &str,
    network_name: &str,
) -> impl Future<Output = Option<glib::GString>> + 'static {
    let (tx, rx) = async_channel::bounded::<Option<glib::GString>>(1);
    let window = build(title, network_name, tx);
    let guard = CloseOnDrop(window.as_ref().map(|w| w.downgrade()));
    async move {
        let answer = rx.recv().await.ok().flatten();
        drop(guard);
        answer
    }
}

/// Closes the prompt (if it is still open) when the answer is no longer
/// awaited.
struct CloseOnDrop(Option<glib::WeakRef<gtk4::Window>>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(w) = self.0.as_ref().and_then(glib::WeakRef::upgrade) {
            w.close();
        }
    }
}

fn build(
    title: &str,
    network_name: &str,
    tx: async_channel::Sender<Option<glib::GString>>,
) -> Option<gtk4::Window> {
    let app = gio::Application::default().and_downcast::<gtk4::Application>()?;
    ensure_css();
    let spec = LayerSpec {
        layer: Layer::Overlay,
        anchors: Edges::NONE,
        exclusive: 0,
        keyboard: KeyboardMode::Exclusive,
        // The compositor puts it on the screen in use.
        monitor: None,
        namespace: NAMESPACE,
    };
    let window = layer::layer_window(&app, &spec);
    window.set_title(Some(title));

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.add_css_class("pikko-secret-prompt");
    let heading = gtk4::Label::new(Some(title));
    heading.add_css_class("heading");
    heading.set_xalign(0.0);
    heading.set_accessible_role(gtk4::AccessibleRole::Heading);
    let label = gtk4::Label::new(Some(&prompt_label(network_name)));
    label.set_xalign(0.0);
    label.set_wrap(true);
    let entry = gtk4::PasswordEntry::builder()
        .show_peek_icon(true)
        .hexpand(true)
        .build();
    entry.update_relation(&[gtk4::accessible::Relation::LabelledBy(&[label
        .upcast_ref::<gtk4::Accessible>(
    )])]);
    let cancel = gtk4::Button::with_label("Cancel");
    let connect = gtk4::Button::with_label("Connect");
    connect.add_css_class("suggested-action");
    connect.set_sensitive(false);
    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.append(&cancel);
    buttons.append(&connect);
    card.append(&heading);
    card.append(&label);
    let hint = gtk4::Label::new(Some(PASSWORD_HINT));
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    hint.add_css_class("hint");
    hint.set_visible(false);
    card.append(&entry);
    card.append(&hint);
    card.append(&buttons);
    window.set_child(Some(&card));

    // Connect only once what is typed can be a Wi-Fi password; a hint says
    // so while it is too short.
    let c = connect.downgrade();
    let h = hint.downgrade();
    entry.connect_changed(move |e| {
        let ok = fits(e);
        if let Some(c) = c.upgrade() {
            c.set_sensitive(ok);
        }
        if let Some(h) = h.upgrade() {
            h.set_visible(!ok && typed(e));
        }
    });

    let submit = {
        let (e, w, tx) = (entry.downgrade(), window.downgrade(), tx.clone());
        move || {
            let (Some(e), Some(w)) = (e.upgrade(), w.upgrade()) else {
                return;
            };
            if !fits(&e) {
                return;
            }
            let text = e.text();
            e.set_text("");
            let _ = tx.try_send(Some(text));
            w.close();
        }
    };
    let dismiss = {
        let (e, w, tx) = (entry.downgrade(), window.downgrade(), tx.clone());
        move || {
            if let Some(e) = e.upgrade() {
                e.set_text("");
            }
            let _ = tx.try_send(None);
            if let Some(w) = w.upgrade() {
                w.close();
            }
        }
    };
    let s = submit.clone();
    entry.connect_activate(move |_| s());
    connect.connect_clicked(move |_| submit());
    let d = dismiss.clone();
    cancel.connect_clicked(move |_| d());
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let d = dismiss.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            d();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    // However it closes, the caller gets an answer (the first one stands)
    // and the field is empty.
    let e = entry.downgrade();
    window.connect_close_request(move |w| {
        if let Some(e) = e.upgrade() {
            e.set_text("");
        }
        let _ = tx.try_send(None);
        CURRENT.with(|c| {
            let mut c = c.borrow_mut();
            if c.as_ref().and_then(glib::WeakRef::upgrade).as_ref() == Some(w) {
                *c = None;
            }
        });
        glib::Propagation::Proceed
    });

    // Registered when it maps, dropped when it unmaps; the keyboard is
    // its while it shows (Exclusive).
    window.connect_map(|w| {
        let rect = protected_rect(w);
        protect::with(|r| {
            r.set_native(PROTECTED_ID, PROTECTED_WHAT, rect);
            r.set_keyboard_focus(PROTECTED_ID, true);
        });
        // No teaching mark is ever drawn over it.
        crate::host::teach::prompts_changed();
    });
    window.connect_unmap(|_| {
        protect::with(|r| r.remove(PROTECTED_ID));
        crate::host::teach::prompts_changed();
    });

    CURRENT.with(|c| *c.borrow_mut() = Some(window.downgrade()));
    window.present();
    entry.grab_focus();
    Some(window)
}

/// Whether the field holds anything, read from its length alone.
fn typed(entry: &gtk4::PasswordEntry) -> bool {
    entry
        .delegate()
        .and_downcast::<gtk4::Text>()
        .is_some_and(|t| t.text_length() > 0)
}

/// Whether the field holds a Wi-Fi password ([`password_ok`]); the text is
/// read only to be counted.
fn fits(entry: &gtk4::PasswordEntry) -> bool {
    password_ok(&entry.text())
}

/// The card's look (style guide): ink card, mist text, coral Connect, a
/// 2 px sky focus ring.
fn ensure_css() {
    if CSS_ADDED.get() {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let css = gtk4::CssProvider::new();
    css.load_from_string(
        ".pikko-secret-prompt { background: rgba(46, 43, 51, 0.96); color: #F4E6D2; \
           border-radius: 16px; padding: 24px; min-width: 360px; font-family: Inter; }\n\
         .pikko-secret-prompt .heading { font-family: Sora; font-size: 13.5pt; font-weight: 600; }\n\
         .pikko-secret-prompt .hint { font-size: 10.5pt; opacity: 0.8; }\n\
         .pikko-secret-prompt button { border-radius: 10px; padding: 6px 16px; }\n\
         .pikko-secret-prompt button.suggested-action { background: #C98E62; color: #16141A; }\n\
         .pikko-secret-prompt button.suggested-action:disabled { opacity: 0.5; }\n\
         .pikko-secret-prompt *:focus-visible { outline: 2px solid #8CCBEA; }\n\
         .pikko-hc .pikko-secret-prompt { background: #16141A; color: #FFFFFF; \
           border: 2px solid #F4E6D2; }",
    );
    gtk4::style_context_add_provider_for_display(
        &display,
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    CSS_ADDED.set(true);
}
