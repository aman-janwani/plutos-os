//! pikko-safe: the safe desktop (design 9.5.6). systemd starts it
//! (`pikko-safe.service`, from `pikko-shell.service`'s `OnFailure=`) once
//! the shell has failed three times in a minute. It takes no arguments.
//!
//! A native GTK card on a layer-shell surface (no WebKit, nothing from the
//! shell), at the bottom centre of the screen where the dock was, above
//! the windows. Its words are fixed plain text ([`COPY`]); its three
//! buttons (four on a converted machine) are fixed calls
//! (`pikko_shell_core::safe`):
//!
//! - **Try again**: systemd `ResetFailedUnit("pikko-shell.service")`, then
//!   `StartUnit("pikko-shell.service", "replace")`; then the card exits.
//! - **Open Terminal**: the first installed terminal of the fixed list, on
//!   the apps' socket, as a unit of its own (`terminal.rs`, shared with
//!   `pikko-shellctl open-terminal`).
//! - **Log out** asks a second time ([`LOG_OUT_QUESTION`], Cancel focused,
//!   the confirm armed after 600 ms); its Log out is logind
//!   `TerminateSession($XDG_SESSION_ID)`, once.
//! - **Go back to the Ubuntu desktop** (only when `pikko-convert --status
//!   --json` says `can_undo`, asked once at start without blocking the card):
//!   `pkexec` on the conversion helper's `undo` ([`GO_BACK_ARGV`]); Ubuntu's
//!   own polkit prompt asks for the password.
//!
//! No shell string, no agentd, no network; the only programs are the two
//! fixed argvs above. A failure is said on the card, which stays.
//!
//! **Keyboard.** The card never takes the keyboard by itself. labwc gives
//! an `OnDemand` top-layer surface the keyboard when it maps (not when an
//! already mapped one switches to `OnDemand`), so the card maps with
//! keyboard interactivity `None` and switches to `OnDemand` once it shows:
//! someone typing in an app when it appears goes on typing there. It is
//! never `Exclusive`.
//! - A click on the card gives it the keyboard (labwc's `OnDemand`), and a
//!   click on any window takes it away again.
//! - **Super**: labwc runs `pikko-shellctl focus-ask-bar`, which with the
//!   shell down activates this application (`org.pikkoos.Safe`); the card
//!   maps itself again, so labwc gives it the keyboard, Try again focused.
//! - When the keyboard goes elsewhere, the card resets (no question left
//!   open).
//! - Tab and Shift+Tab move through the three buttons (wrapping).
//! - **Esc**, a second **Super**, and any key but Tab, Shift+Tab, Enter,
//!   Space, the arrows and the modifiers give the keyboard back to the apps
//!   and cancel the Log out question. So do Open Terminal and the confirmed
//!   Log out.
//! - In the Log out question Tab goes nowhere: only the arrows move between
//!   Cancel (focused) and the confirm, which arms after 600 ms, so indented
//!   typing (Tab, Tab, Enter, Tab, Enter) can never log out.
//! - A press in the card's first 600 ms does nothing.
//!
//! A second copy (the name `org.pikkoos.Safe` already owned) exits 1, so
//! systemd's `Restart=on-failure` tries again rather than leaving no card.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use pikko_shell_core::safe::{
    CANCEL, COPY, Choice, GO_BACK_ARGV, LOG_OUT_QUESTION, NAMESPACE, NOT_GONE_BACK, NOT_LOGGED_OUT,
    NOT_RESTARTED, SAFE_BUS_NAME, STATUS_ARGV, SystemdCall, TRY_AGAIN_CALLS, armed, can_undo_from,
    terminal_failure, valid_session_id,
};

#[path = "../services/a11y.rs"]
mod a11y;
#[path = "../app_unit.rs"]
mod app_unit;
#[path = "../hc.rs"]
mod hc;
#[path = "../terminal.rs"]
mod terminal;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

/// Space between the card and the bottom of the screen.
const BOTTOM_MARGIN: i32 = 48;
/// How long after mapping, or after letting go of the keyboard, the card
/// becomes `OnDemand` (clickable for the keyboard): a commit of its own.
const SETTLE: Duration = Duration::from_millis(300);

fn main() -> glib::ExitCode {
    if std::env::args_os().len() > 1 {
        eprintln!("pikko-safe: takes no arguments");
        return glib::ExitCode::from(2);
    }
    // AT-SPI names the application after the program.
    glib::set_prgname(Some(NAMESPACE));
    // Unique on the session bus: Super's `pikko-shellctl focus-ask-bar`
    // activates the running card.
    let app = gtk4::Application::builder()
        .application_id(SAFE_BUS_NAME)
        .build();
    // Another copy owns the name: this one is not the card. Never a silent
    // success, so systemd tries again.
    if let Err(e) = app.register(gio::Cancellable::NONE) {
        eprintln!("pikko-safe: can't register {SAFE_BUS_NAME}: {e}");
        return glib::ExitCode::FAILURE;
    }
    if app.is_remote() {
        eprintln!("pikko-safe: another card owns {SAFE_BUS_NAME}");
        return glib::ExitCode::FAILURE;
    }
    let card: Rc<RefCell<Option<Rc<Card>>>> = Rc::default();
    app.connect_activate(move |app| {
        let existing = card.borrow().clone();
        match existing {
            // Super toggles.
            Some(c) if c.window.is_active() => c.reset(),
            Some(c) => c.take_keyboard(),
            None => {
                // GNOME's high contrast, followed live (Task 31): the
                // card's text gets full contrast on solid ink.
                let (prefs, watch) = a11y::watch(|p| hc::set(p.high_contrast));
                hc::set(prefs.high_contrast);
                std::mem::forget(watch);
                *card.borrow_mut() = Some(build(app));
            }
        }
    });
    // No arguments of ours reach GTK either.
    app.run_with_args::<&str>(&[])
}

/// The card's state.
struct Card {
    window: gtk4::Window,
    status: gtk4::Label,
    /// The three buttons' row, and the Log out question (one shows).
    choices: gtk4::Box,
    question: gtk4::Box,
    try_again: gtk4::Button,
    cancel: gtk4::Button,
    confirm: gtk4::Button,
    /// "Go back to the Ubuntu desktop": hidden unless going back is possible.
    go_back: gtk4::Button,
    /// When the card showed, and when the question did (arming).
    shown: Cell<Option<Instant>>,
    asked: Cell<Option<Instant>>,
    /// A call under way: a second press does nothing.
    busy: Cell<bool>,
    /// Giving the keyboard back is a `None` commit, then `OnDemand` again
    /// (so a click can take it) as a later commit of its own.
    later: RefCell<Option<glib::SourceId>>,
}

impl Card {
    /// Whether a press now counts (the card armed, nothing under way);
    /// marks the card busy when it does.
    fn begin(&self, since: Option<Instant>) -> bool {
        let ready = since.is_some_and(|t| armed(t, Instant::now()));
        if !ready || self.busy.get() {
            return false;
        }
        self.busy.set(true);
        self.say("");
        true
    }

    fn end(&self, problem: Option<&str>) {
        self.busy.set(false);
        if let Some(words) = problem {
            self.say(words);
        }
    }

    /// Plain text under the words (or nothing).
    fn say(&self, words: &str) {
        self.status.set_text(words);
        self.status.set_visible(!words.is_empty());
    }

    /// `OnDemand` after `delay` (a commit of its own), unless something
    /// else changes the mode first.
    fn on_demand_after(self: &Rc<Self>, delay: Duration) {
        let card = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(delay, move || {
            if let Some(card) = card.upgrade() {
                card.later.take();
                card.window.set_keyboard_mode(KeyboardMode::OnDemand);
            }
        });
        if let Some(old) = self.later.replace(Some(id)) {
            old.remove();
        }
    }

    /// Super: the card maps itself again as `OnDemand`, so labwc gives it
    /// the keyboard; Try again focused.
    fn take_keyboard(&self) {
        if let Some(id) = self.later.take() {
            id.remove();
        }
        self.window.set_keyboard_mode(KeyboardMode::OnDemand);
        self.window.set_visible(false);
        self.window.present();
        self.try_again.grab_focus();
    }

    /// The keyboard goes back to the apps (labwc focuses the topmost
    /// window); a click or Super takes it again.
    fn release_keyboard(self: &Rc<Self>) {
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.on_demand_after(SETTLE);
    }

    /// Back to how it showed: no question, no keyboard.
    fn reset(self: &Rc<Self>) {
        if self.question.is_visible() {
            self.unask();
        }
        self.release_keyboard();
    }

    fn ask(&self) {
        self.choices.set_visible(false);
        self.question.set_visible(true);
        self.asked.set(Some(Instant::now()));
        self.cancel.grab_focus();
    }

    fn unask(&self) {
        self.question.set_visible(false);
        self.asked.set(None);
        self.choices.set_visible(true);
        self.try_again.grab_focus();
    }
}

fn label(words: &str, class: &str) -> gtk4::Label {
    // Fixed words, as text (never markup).
    let l = gtk4::Label::new(None);
    l.set_text(words);
    l.set_wrap(true);
    l.set_max_width_chars(36);
    l.set_xalign(0.0);
    l.add_css_class(class);
    l
}

fn build(app: &gtk4::Application) -> Rc<Card> {
    add_css();
    let window = gtk4::Window::builder()
        .application(app)
        .title("Plutos safe desktop")
        .css_classes(["pikko-safe-window"])
        .build();
    window.init_layer_shell();
    window.set_layer(Layer::Top);
    window.set_namespace(Some(NAMESPACE));
    window.set_anchor(Edge::Bottom, true);
    window.set_margin(Edge::Bottom, BOTTOM_MARGIN);
    window.set_keyboard_mode(KeyboardMode::None);

    let card_box = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    card_box.add_css_class("pikko-safe");
    let status = label("", "status");
    status.set_visible(false);
    let choices = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    choices.set_halign(gtk4::Align::End);
    let question = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    question.append(&label(LOG_OUT_QUESTION, "question"));
    let answers = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    answers.set_halign(gtk4::Align::End);
    let cancel = gtk4::Button::with_label(CANCEL);
    let confirm = gtk4::Button::with_label(Choice::LogOut.label());
    confirm.add_css_class("suggested-action");
    answers.append(&cancel);
    answers.append(&confirm);
    question.append(&answers);
    question.set_visible(false);
    card_box.append(&label(COPY, "words"));
    card_box.append(&status);
    card_box.append(&choices);
    card_box.append(&question);
    window.set_child(Some(&card_box));

    // The fourth button is built with the others, in Tab order, but only
    // shows once the status says going back is possible.
    let mut buttons = Vec::new();
    for choice in Choice::shown(true) {
        let b = gtk4::Button::with_label(choice.label());
        if choice == Choice::TryAgain {
            b.add_css_class("suggested-action");
        }
        if choice == Choice::GoBack {
            b.set_visible(false);
        }
        choices.append(&b);
        buttons.push((choice, b));
    }
    let card = Rc::new(Card {
        window: window.clone(),
        status,
        choices,
        question,
        try_again: buttons[0].1.clone(),
        cancel: cancel.clone(),
        confirm: confirm.clone(),
        go_back: buttons[3].1.clone(),
        shown: Cell::new(None),
        asked: Cell::new(None),
        busy: Cell::new(false),
        later: RefCell::new(None),
    });
    for (choice, b) in buttons {
        let c = card.clone();
        let app = app.clone();
        b.connect_clicked(move |_| pressed(&c, &app, choice));
    }
    let c = card.clone();
    cancel.connect_clicked(move |_| c.unask());
    let c = card.clone();
    confirm.connect_clicked(move |_| confirmed(&c));

    // Keys, seen before the buttons (see the module notes).
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let c = card.clone();
    keys.connect_key_pressed(move |_, key, _, _| on_key(&c, key));
    window.add_controller(keys);
    // The keyboard went elsewhere (a click on a window): no question is
    // left open for later.
    let c = card.clone();
    window.connect_is_active_notify(move |w| {
        if !w.is_active() && c.question.is_visible() {
            c.unask();
        }
    });
    // Only the card ends itself (Try again).
    window.connect_close_request(|_| glib::Propagation::Stop);
    let c = card.clone();
    // Armed from the first time it shows; then clickable for the keyboard.
    window.connect_map(move |_| {
        if c.shown.get().is_none() {
            c.shown.set(Some(Instant::now()));
            c.on_demand_after(SETTLE);
        }
    });

    window.present();
    card.try_again.grab_focus();
    show_go_back_if_possible(&card);
    card
}

/// Asks `pikko-convert --status --json` once; shows the fourth button only
/// when it says `can_undo`. Any failure (not installed, no journal) leaves
/// the card with its three buttons.
fn show_go_back_if_possible(card: &Rc<Card>) {
    let card = card.clone();
    glib::spawn_future_local(async move {
        let argv: Vec<&std::ffi::OsStr> = STATUS_ARGV.iter().map(std::ffi::OsStr::new).collect();
        let Ok(child) = gio::Subprocess::newv(
            &argv,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            return;
        };
        if let Ok((Some(out), _)) = child.communicate_utf8_future(None::<String>).await
            && can_undo_from(&out)
        {
            card.go_back.set_visible(true);
        }
    });
}

/// A key on the card (capture phase).
fn on_key(card: &Rc<Card>, key: gdk::Key) -> glib::Propagation {
    use gdk::Key;
    if card.question.is_visible() {
        // In the question Tab goes nowhere; the arrows move between Cancel
        // and the confirm.
        match key {
            Key::Tab | Key::ISO_Left_Tab | Key::KP_Tab => return glib::Propagation::Stop,
            Key::Left | Key::Up | Key::KP_Left | Key::KP_Up => {
                card.cancel.grab_focus();
                return glib::Propagation::Stop;
            }
            Key::Right | Key::Down | Key::KP_Right | Key::KP_Down => {
                card.confirm.grab_focus();
                return glib::Propagation::Stop;
            }
            _ => {}
        }
    }
    match key {
        Key::Tab
        | Key::ISO_Left_Tab
        | Key::KP_Tab
        | Key::Return
        | Key::KP_Enter
        | Key::space
        | Key::KP_Space
        | Key::Left
        | Key::Right
        | Key::Up
        | Key::Down
        | Key::KP_Left
        | Key::KP_Right
        | Key::KP_Up
        | Key::KP_Down
        | Key::Shift_L
        | Key::Shift_R
        | Key::Control_L
        | Key::Control_R
        | Key::Alt_L
        | Key::Alt_R
        | Key::Super_L
        | Key::Super_R
        | Key::Meta_L
        | Key::Meta_R
        | Key::ISO_Level3_Shift
        | Key::Caps_Lock
        | Key::Num_Lock => glib::Propagation::Proceed,
        // Esc, and anything typed that isn't meant for the card: the
        // keyboard goes back and the card resets.
        _ => {
            card.reset();
            glib::Propagation::Stop
        }
    }
}

fn pressed(card: &Rc<Card>, app: &gtk4::Application, choice: Choice) {
    match choice {
        Choice::TryAgain => {
            if !card.begin(card.shown.get()) {
                return;
            }
            let card = card.clone();
            let app = app.clone();
            glib::spawn_future_local(async move {
                match try_again().await {
                    Ok(()) => app.quit(),
                    Err(e) => {
                        eprintln!("pikko-safe: the shell didn't start: {e}");
                        card.end(Some(NOT_RESTARTED));
                    }
                }
            });
        }
        Choice::OpenTerminal => {
            if !card.begin(card.shown.get()) {
                return;
            }
            // The keyboard goes back at once, for the terminal to come.
            card.release_keyboard();
            let card = card.clone();
            glib::spawn_future_local(async move {
                // Never started from inside this unit: no fallback.
                match terminal::open_terminal(false).await {
                    Ok(_) => card.end(None),
                    Err(why) => {
                        eprintln!("pikko-safe: {why}");
                        card.end(Some(&terminal_failure(&why)));
                    }
                }
            });
        }
        Choice::GoBack => {
            if !card.begin(card.shown.get()) {
                return;
            }
            // The keyboard goes back at once, for Ubuntu's password window.
            card.release_keyboard();
            let card = card.clone();
            glib::spawn_future_local(async move {
                match go_back().await {
                    Ok(()) => card.end(None),
                    Err(e) => {
                        eprintln!("pikko-safe: going back: {e}");
                        card.end(Some(NOT_GONE_BACK));
                    }
                }
            });
        }
        // Asks a second time; nothing ends yet.
        Choice::LogOut => {
            if card.shown.get().is_some_and(|t| armed(t, Instant::now())) && !card.busy.get() {
                card.ask();
            }
        }
    }
}

/// The question's Log out: once, armed.
fn confirmed(card: &Rc<Card>) {
    if !card.begin(card.asked.get()) {
        return;
    }
    // Answered: the question goes and the keyboard goes back at once, so
    // nothing typed meanwhile lands on the card.
    card.unask();
    card.release_keyboard();
    let card = card.clone();
    glib::spawn_future_local(async move {
        match log_out().await {
            // The session is ending; the card stays until it does.
            Ok(()) => card.end(None),
            Err(e) => {
                eprintln!("pikko-safe: logind TerminateSession failed: {e}");
                card.end(Some(NOT_LOGGED_OUT));
            }
        }
    });
}

/// [`TRY_AGAIN_CALLS`], in order. Resetting a unit that isn't failed may
/// be refused; starting it is what counts.
async fn try_again() -> Result<(), String> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| e.to_string())?;
    for call in TRY_AGAIN_CALLS {
        let sent = match call {
            SystemdCall::ResetFailedUnit(unit) => {
                conn.call_method(
                    Some(SYSTEMD),
                    SYSTEMD_PATH,
                    Some(MANAGER),
                    call.method(),
                    &(unit,),
                )
                .await
            }
            SystemdCall::StartUnit(unit, mode) => {
                conn.call_method(
                    Some(SYSTEMD),
                    SYSTEMD_PATH,
                    Some(MANAGER),
                    call.method(),
                    &(unit, mode),
                )
                .await
            }
        };
        match (call, sent) {
            (_, Ok(_)) => {}
            (SystemdCall::ResetFailedUnit(_), Err(e)) => {
                eprintln!("pikko-safe: ResetFailedUnit: {e}");
            }
            (SystemdCall::StartUnit(..), Err(e)) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// logind `TerminateSession` for this session only.
async fn log_out() -> Result<(), String> {
    let raw = std::env::var("XDG_SESSION_ID").ok();
    let id = valid_session_id(raw.as_deref()).ok_or("no plain XDG_SESSION_ID")?;
    let conn = zbus::Connection::system()
        .await
        .map_err(|e| e.to_string())?;
    conn.call_method(
        Some("org.freedesktop.login1"),
        "/org/freedesktop/login1",
        Some("org.freedesktop.login1.Manager"),
        "TerminateSession",
        &(id,),
    )
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// [`GO_BACK_ARGV`], run to the end with no input and no output. A prompt
/// that was closed or refused (pkexec 126, 127) is the person's answer, not
/// a failure.
async fn go_back() -> Result<(), String> {
    let argv: Vec<&std::ffi::OsStr> = GO_BACK_ARGV.iter().map(std::ffi::OsStr::new).collect();
    let child = gio::Subprocess::newv(
        &argv,
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .map_err(|e| e.to_string())?;
    child.wait_future().await.map_err(|e| e.to_string())?;
    match child.exit_status() {
        0 | 126 | 127 => Ok(()),
        code => Err(format!("pkexec exited with {code}")),
    }
}

fn add_css() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let css = gtk4::CssProvider::new();
    css.load_from_string(
        "window.pikko-safe-window { background: transparent; }\n\
         .pikko-safe { background: rgba(24, 28, 36, 0.96); color: #F2F4F8; \
           border-radius: 16px; padding: 24px; min-width: 420px; font-family: Inter; }\n\
         .pikko-safe .words { font-family: \"Inter Display\", Inter; font-size: 13.5pt; font-weight: 600; }\n\
         .pikko-safe .status, .pikko-safe .question { color: #F2F4F8; }\n\
         .pikko-safe button { border-radius: 10px; padding: 6px 16px; }\n\
         .pikko-safe button.suggested-action { background: #8FB0FF; color: #12151C; }\n\
         .pikko-safe *:focus-visible { outline: 2px solid #8FB0FF; }\n\
         .pikko-hc .pikko-safe { background: #0E1116; color: #FFFFFF; \
           border: 2px solid #FFFFFF; }\n\
         .pikko-hc .pikko-safe .status, .pikko-hc .pikko-safe .question { color: #FFFFFF; }",
    );
    gtk4::style_context_add_provider_for_display(
        &display,
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
