//! The native prompt card: one GTK card (420 px, the style guide's tokens)
//! on its own overlay layer surface that takes the whole keyboard
//! (`Exclusive`) while it is shown. Web code never sees it or what is typed
//! in it. Wi-Fi passwords ([`super::secret_prompt`]) and polkit's system
//! changes ([`crate::services::polkit_ui`]) both use it.
//!
//! - It is one window with one root element (the card), so it can be
//!   registered as a protected surface ([`current`] gives its window).
//! - The field is a `GtkPasswordEntry` (AT-SPI role "password text"; its
//!   text is not readable through AT-SPI while hidden), with a show-text
//!   toggle, named by the spec's password label. All text in the spec is
//!   outside text that the caller made plain; GTK shows it as text, never
//!   markup.
//! - The confirm button (or Enter) reads the text, clears the field at once
//!   and hands the text to the caller; the cancel button or Esc clears it
//!   and answers [`PromptResult::Cancelled`]. The text is never logged.
//! - While a card is open, `SystemPromptOpen` on `org.pikkoos.Shell1` is
//!   true ([`PromptRegistry`]).
//! - Always the screen in use: the compositor picks the output.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{KeyboardMode, Layer};
pub use pikko_shell_core::prompts::PromptKind;
use pikko_shell_core::prompts::PromptRegistry;
use pikko_shell_core::protected::Rect;

use crate::protect;
use secrecy::SecretString;

use crate::dbus_shell;
use crate::host::layer::{self, Edges, LayerSpec};

/// The prompt's layer-shell namespace.
pub const NAMESPACE: &str = "pikko-prompt";

/// The second field's label and the note while the two differ.
const CONFIRM_LABEL: &str = "Type it again to confirm";
const MISMATCH: &str = "The two passwords don't match.";

/// What the card says and asks.
#[derive(Debug, Clone)]
pub struct PromptSpec {
    pub kind: PromptKind,
    pub title: String,
    pub body: String,
    /// The app that asked, shown under the title.
    pub app_name: Option<String>,
    /// A line under the field (the retry note).
    pub note: Option<String>,
    pub confirm_label: String,
    pub cancel_label: String,
    /// Whether the card has a password field (otherwise it only confirms).
    pub want_password: bool,
    pub password_label: String,
    /// A second field that must equal the first (a new password); the card
    /// says "The two passwords don't match." until it does.
    pub confirm_password: bool,
    /// A check box under the fields (the keyring's "stay unlocked" choice).
    /// Its text is outside text, shown plain.
    pub choice_label: Option<String>,
}

pub enum PromptResult {
    Password(SecretString),
    Confirmed,
    Cancelled,
    /// The answer of a card that has a check box (`choice_label` is set):
    /// the typed password (when the card has a field) and the box.
    Answered {
        password: Option<SecretString>,
        chosen: bool,
    },
}

thread_local! {
    static CURRENT: RefCell<Option<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(None) };
    static CSS_ADDED: Cell<bool> = const { Cell::new(false) };
    static REGISTRY: RefCell<PromptRegistry> = RefCell::new(PromptRegistry::new());
}

/// The prompt's window while one is open (for protected-surface
/// registration and the test hooks).
pub fn current() -> Option<gtk4::Window> {
    CURRENT.with(|c| c.borrow().as_ref().and_then(glib::WeakRef::upgrade))
}

/// The registry id and name of the card: a protected surface, so computer
/// control never reads, captures or types into it (it holds admin and
/// keyring passwords).
const PROTECTED_ID: &str = "system_prompt";
const PROTECTED_WHAT: &str = "system password prompt";

fn protected_rect(win: &gtk4::Window) -> Rect {
    match crate::host::layer::surface_origin(win) {
        Some(o) if win.width() > 0 && win.height() > 0 => {
            Rect::new(o.x, o.y, f64::from(win.width()), f64::from(win.height()))
        }
        // Where the output is unknown the whole plane counts: protecting
        // too much is the safe way to be wrong.
        _ => Rect::new(-100_000.0, -100_000.0, 200_000.0, 200_000.0),
    }
}

/// Re-reads the open card's place (before a snapshot).
pub fn refresh_protected() {
    if let Some(w) = current().filter(gtk4::prelude::WidgetExt::is_mapped) {
        let rect = protected_rect(&w);
        protect::with(|r| r.set_native(PROTECTED_ID, PROTECTED_WHAT, rect));
    }
}

/// Shows the card for `spec`. Resolves when the person answers, or `Cancelled`
/// when the card goes away. Dropping the future closes the card.
pub async fn show(spec: PromptSpec) -> PromptResult {
    let (tx, rx) = async_channel::bounded::<PromptResult>(1);
    let window = build(&spec, tx);
    let _guard = CloseOnDrop(window.as_ref().map(|w| w.downgrade()));
    rx.recv().await.unwrap_or(PromptResult::Cancelled)
}

/// Closes the card (if it is still open) when the answer is no longer
/// awaited.
struct CloseOnDrop(Option<glib::WeakRef<gtk4::Window>>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(w) = self.0.as_ref().and_then(glib::WeakRef::upgrade) {
            w.close();
        }
    }
}

fn label(text: &str, class: Option<&str>) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_wrap(true);
    if let Some(c) = class {
        l.add_css_class(c);
    }
    l
}

fn build(spec: &PromptSpec, tx: async_channel::Sender<PromptResult>) -> Option<gtk4::Window> {
    let app = gio::Application::default().and_downcast::<gtk4::Application>()?;
    ensure_css();
    let layer_spec = LayerSpec {
        layer: Layer::Overlay,
        anchors: Edges::NONE,
        exclusive: 0,
        keyboard: KeyboardMode::Exclusive,
        // The compositor puts it on the screen in use.
        monitor: None,
        namespace: NAMESPACE,
    };
    let window = layer::layer_window(&app, &layer_spec);
    window.set_title(Some(&spec.title));

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.add_css_class("pikko-prompt");
    card.set_size_request(420, -1);
    let heading = label(&spec.title, Some("heading"));
    heading.set_accessible_role(gtk4::AccessibleRole::Heading);
    card.append(&heading);
    if let Some(app_name) = &spec.app_name {
        card.append(&label(app_name, Some("app-name")));
    }
    if !spec.body.is_empty() {
        card.append(&label(&spec.body, None));
    }

    let entry = spec.want_password.then(|| {
        let field_label = label(&spec.password_label, None);
        let entry = gtk4::PasswordEntry::builder()
            .show_peek_icon(true)
            .hexpand(true)
            .build();
        entry.update_relation(&[gtk4::accessible::Relation::LabelledBy(&[field_label
            .upcast_ref::<gtk4::Accessible>(
        )])]);
        card.append(&field_label);
        card.append(&entry);
        entry
    });
    // The second field of a new password, and the note while they differ.
    let again = (spec.want_password && spec.confirm_password).then(|| {
        let field_label = label(CONFIRM_LABEL, None);
        let again = gtk4::PasswordEntry::builder()
            .show_peek_icon(true)
            .hexpand(true)
            .build();
        again.update_relation(&[gtk4::accessible::Relation::LabelledBy(&[field_label
            .upcast_ref::<gtk4::Accessible>(
        )])]);
        card.append(&field_label);
        card.append(&again);
        again
    });
    let mismatch = again.as_ref().map(|_| {
        let n = label(MISMATCH, Some("note"));
        n.set_accessible_role(gtk4::AccessibleRole::Alert);
        n.set_visible(false);
        card.append(&n);
        n
    });
    let choice = spec.choice_label.as_ref().map(|text| {
        let c = gtk4::CheckButton::with_label(text);
        card.append(&c);
        c
    });
    if let Some(note) = &spec.note {
        let n = label(note, Some("note"));
        n.set_accessible_role(gtk4::AccessibleRole::Alert);
        card.append(&n);
    }
    let cancel = gtk4::Button::with_label(&spec.cancel_label);
    let confirm = gtk4::Button::with_label(&spec.confirm_label);
    confirm.add_css_class("suggested-action");
    confirm.set_sensitive(!spec.want_password);
    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.append(&cancel);
    buttons.append(&confirm);
    card.append(&buttons);
    window.set_child(Some(&card));

    // Confirm only once something is typed (its length, not a copy of it),
    // and for a new password only once both fields are equal.
    if let Some(entry) = &entry {
        let refresh = {
            let (c, e, a, m) = (
                confirm.downgrade(),
                entry.downgrade(),
                again.as_ref().map(|a| a.downgrade()),
                mismatch.as_ref().map(|m| m.downgrade()),
            );
            move || {
                let (Some(c), Some(e)) = (c.upgrade(), e.upgrade()) else {
                    return;
                };
                let a = a.as_ref().and_then(glib::WeakRef::upgrade);
                let ok = match &a {
                    Some(a) => typed(&e) && both_equal(&e, a),
                    None => typed(&e),
                };
                c.set_sensitive(ok);
                if let (Some(a), Some(m)) = (&a, m.as_ref().and_then(glib::WeakRef::upgrade)) {
                    m.set_visible(typed(a) && !both_equal(&e, a));
                }
            }
        };
        let r = refresh.clone();
        entry.connect_changed(move |_| r());
        if let Some(a) = &again {
            a.connect_changed(move |_| refresh());
        }
    }

    let submit = {
        let (e, a, ch, w, tx) = (
            entry.as_ref().map(|e| e.downgrade()),
            again.as_ref().map(|a| a.downgrade()),
            choice.as_ref().map(|c| c.downgrade()),
            window.downgrade(),
            tx.clone(),
        );
        move || {
            let Some(w) = w.upgrade() else { return };
            let password = match &e {
                Some(e) => {
                    let Some(e) = e.upgrade() else { return };
                    if !typed(&e) {
                        return;
                    }
                    if let Some(a) = &a {
                        // A new password goes out only when both agree.
                        let Some(a) = a.upgrade() else { return };
                        if !both_equal(&e, &a) {
                            return;
                        }
                        a.set_text("");
                    }
                    let text = e.text();
                    e.set_text("");
                    Some(SecretString::from(text.to_string()))
                }
                None => None,
            };
            let chosen = ch
                .as_ref()
                .and_then(glib::WeakRef::upgrade)
                .is_some_and(|c| c.is_active());
            let answer = if ch.is_some() {
                PromptResult::Answered { password, chosen }
            } else {
                match password {
                    Some(p) => PromptResult::Password(p),
                    None => PromptResult::Confirmed,
                }
            };
            let _ = tx.try_send(answer);
            w.close();
        }
    };
    let dismiss = {
        let (e, a, w, tx) = (
            entry.as_ref().map(|e| e.downgrade()),
            again.as_ref().map(|a| a.downgrade()),
            window.downgrade(),
            tx.clone(),
        );
        move || {
            if let Some(e) = e.as_ref().and_then(glib::WeakRef::upgrade) {
                e.set_text("");
            }
            if let Some(a) = a.as_ref().and_then(glib::WeakRef::upgrade) {
                a.set_text("");
            }
            let _ = tx.try_send(PromptResult::Cancelled);
            if let Some(w) = w.upgrade() {
                w.close();
            }
        }
    };
    match (&entry, &again) {
        (Some(e), Some(a)) => {
            // Enter in the first field goes to the second; in the second it sends.
            let a2 = a.downgrade();
            e.connect_activate(move |_| {
                if let Some(a) = a2.upgrade() {
                    a.grab_focus();
                }
            });
            let s = submit.clone();
            a.connect_activate(move |_| s());
        }
        (Some(e), None) => {
            let s = submit.clone();
            e.connect_activate(move |_| s());
        }
        _ => {}
    }
    confirm.connect_clicked(move |_| submit());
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

    let id = Rc::new(Cell::new(Some(opened(spec.kind))));
    // However it closes, the caller gets an answer (the first one stands),
    // the field is empty and the registry hears of it.
    let e = entry.as_ref().map(|e| e.downgrade());
    let a = again.as_ref().map(|a| a.downgrade());
    window.connect_close_request(move |w| {
        if let Some(e) = e.as_ref().and_then(glib::WeakRef::upgrade) {
            e.set_text("");
        }
        if let Some(a) = a.as_ref().and_then(glib::WeakRef::upgrade) {
            a.set_text("");
        }
        let _ = tx.try_send(PromptResult::Cancelled);
        CURRENT.with(|c| {
            let mut c = c.borrow_mut();
            if c.as_ref().and_then(glib::WeakRef::upgrade).as_ref() == Some(w) {
                *c = None;
            }
        });
        if let Some(id) = id.take() {
            closed(id);
        }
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
    });
    window.connect_unmap(|_| {
        protect::with(|r| r.remove(PROTECTED_ID));
        crate::host::teach::prompts_changed();
    });

    CURRENT.with(|c| *c.borrow_mut() = Some(window.downgrade()));
    window.present();
    match &entry {
        Some(e) => {
            e.grab_focus();
        }
        None => {
            confirm.grab_focus();
        }
    }
    Some(window)
}

fn opened(kind: PromptKind) -> u64 {
    let (id, any) = REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        let id = r.open(kind);
        (id, r.any_open())
    });
    dbus_shell::set_system_prompt_open(any);
    id
}

fn closed(id: u64) {
    let any = REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        r.close(id);
        r.any_open()
    });
    dbus_shell::set_system_prompt_open(any);
}

/// Whether the two fields hold the same text. The texts are compared in
/// place and neither is logged.
fn both_equal(a: &gtk4::PasswordEntry, b: &gtk4::PasswordEntry) -> bool {
    a.text() == b.text()
}

/// Whether the field holds anything, read from its length alone.
fn typed(entry: &gtk4::PasswordEntry) -> bool {
    entry
        .delegate()
        .and_downcast::<gtk4::Text>()
        .is_some_and(|t| t.text_length() > 0)
}

/// The card's look (style guide): ink card, mist text, coral confirm, a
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
        ".pikko-prompt { background: rgba(46, 43, 51, 0.96); color: #F4E6D2; \
           border-radius: 16px; padding: 24px; min-width: 420px; font-family: Inter; }\n\
         .pikko-prompt .heading { font-family: Sora; font-size: 13.5pt; font-weight: 600; }\n\
         .pikko-prompt .app-name { color: #8CCBEA; }\n\
         .pikko-prompt .note { color: #C98E62; }\n\
         .pikko-prompt button { border-radius: 10px; padding: 6px 16px; }\n\
         .pikko-prompt button.suggested-action { background: #C98E62; color: #16141A; }\n\
         .pikko-prompt button.suggested-action:disabled { opacity: 0.5; }\n\
         .pikko-prompt *:focus-visible { outline: 2px solid #8CCBEA; }\n\
         .pikko-hc .pikko-prompt { background: #16141A; color: #FFFFFF; \
           border: 2px solid #F4E6D2; }",
    );
    gtk4::style_context_add_provider_for_display(
        &display,
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    CSS_ADDED.set(true);
}
