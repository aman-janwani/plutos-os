//! pikko-lock: locks the session with one window per monitor, each holding
//! the lock page and its own native password field. Exit code 0 only after
//! PAM success and `unlock()`; 2 when the lock cannot be taken; anything else
//! (a signal, a crash) is non-zero and leaves the screen covered.

mod dbus;
mod session;
#[cfg(feature = "test-hooks")]
mod test_hooks;
mod unlock;

mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use chrono::Timelike;
use futures_util::FutureExt;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_session_lock::Instance;
use pikko_auth::{AuthOutcome, Authenticator, PamAuth};
use pikko_bridge::{Call, Event, LockAuthState, LockCard, NativeSlot, Rect, Surface};
use pikko_lock::{ask, shellinfo, since, slept};
use pikko_login::session::{SessionRef, own_session, set_locked_hint};
use pikko_shell_core::agent::AgentClient;
use pikko_signin_core::slept::held_text;
use pikko_web_host::password::PasswordField;
use pikko_web_host::scheme;
use pikko_web_host::slots::NativeSlots;
use pikko_web_host::view::{self, Handler, ShellViews};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use webkit6::WebView;
use webkit6::prelude::*;

use session::{Action, GdkMonitors, MonitorEvent, MonitorSource, Sink, reconcile};

const EXIT_CANNOT_LOCK: u8 = 2;
// Square corners: a rounded window shows what is behind it at (5,5).
const CSS: &str =
    "window.pikko-lock { background-color: #0E1116; border-radius: 0; box-shadow: none; }";

/// One output's lock window (real, or model-only for a fake test monitor).
struct Entry {
    name: String,
    window: Option<gtk4::Window>,
    field: Option<PasswordField>,
    view: Option<WebView>,
}

pub struct Lock {
    app: gtk4::Application,
    instance: Instance,
    views: RefCell<ShellViews>,
    entries: RefCell<Vec<Entry>>,
    pub outputs: RefCell<Vec<String>>,
    monitors: Rc<RefCell<HashMap<String, gdk::Monitor>>>,
    pub covered: Rc<Cell<bool>>,
    busy: Cell<bool>,
    wrong: Cell<u32>,
    pub pam_attempts: Cell<u32>,
    shown: Cell<LockAuthState>,
    caps: Cell<bool>,
    auth: Arc<dyn Authenticator>,
    user: String,
    session: RefCell<Option<SessionRef>>,
    system: RefCell<Option<zbus::Connection>>,
    marked: Cell<bool>,
    bus: RefCell<Option<gio::DBusConnection>>,
    exit: Rc<Cell<u8>>,
    pub dom_types: RefCell<Vec<String>>,
    /// An ask is with agentd (one at a time).
    asking: Cell<bool>,
    /// agentd's socket, when the runtime folder is known.
    agent_socket: Option<PathBuf>,
    /// The page's clock and cards as last sent, for a window made later.
    last_view: RefCell<Option<Event>>,
    refreshing: Cell<bool>,
    /// The newest answer to an ask, for a window made later.
    last_reply: RefCell<Option<LockCard>>,
    /// Every card sent for an ask (test hooks only).
    #[cfg(feature = "test-hooks")]
    pub replies: RefCell<Vec<LockCard>>,
    /// The page's text, refreshed by the test hooks.
    #[cfg(feature = "test-hooks")]
    pub dom_text: RefCell<String>,
}

impl Lock {
    fn emit_all(&self, ev: &Event) {
        for e in self.entries.borrow().iter() {
            if let Some(v) = &e.view {
                view::emit(v, ev);
            }
        }
    }

    /// The logind session id (or the environment's, before logind answers).
    fn session_id(&self) -> String {
        self.session
            .borrow()
            .as_ref()
            .map(|s| s.id.clone())
            .or_else(|| {
                std::env::var("XDG_SESSION_ID")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default()
    }

    /// Reads the clock, the "While you slept" cards and the shell's held
    /// count, and sends them to every page. The files are read off the main
    /// loop; the shell is asked with a short timeout.
    fn refresh_view(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            return;
        }
        let lock = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let now = chrono::Local::now().naive_local();
            let id = lock.session_id();
            let cards = gio::spawn_blocking(move || slept::gather_for(&id, now))
                .await
                .unwrap_or_default();
            let held = shellinfo::held_count().await.and_then(held_text);
            let ev = Event::LockView {
                time: now.format("%H:%M").to_string(),
                date: now.format("%A %-d %B").to_string(),
                cards,
                held,
            };
            lock.emit_all(&ev);
            *lock.last_view.borrow_mut() = Some(ev);
            lock.refreshing.set(false);
        });
    }

    fn show_reply(&self, card: LockCard) {
        #[cfg(feature = "test-hooks")]
        self.replies.borrow_mut().push(card.clone());
        *self.last_reply.borrow_mut() = Some(card.clone());
        self.emit_all(&Event::LockReply(card));
    }

    /// An ask from the lock page. agentd decides what a locked screen may do;
    /// the page gets `Working`, then one `Done` or `Refused`.
    fn ask(self: &Rc<Self>, text: &str) {
        let Some(text) = ask::prepare(text) else {
            return;
        };
        if self.asking.replace(true) {
            return;
        }
        let Some(socket) = self.agent_socket.clone() else {
            self.show_reply(LockCard::Refused {
                message: "Plutos's assistant isn't running.".to_owned(),
            });
            self.asking.set(false);
            return;
        };
        let (tx, rx) = async_channel::unbounded();
        ask::spawn(socket, text, tx);
        let lock = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let mut answered = false;
            while let Ok(card) = rx.recv().await {
                answered = !matches!(card, LockCard::Working);
                lock.show_reply(card);
                if answered {
                    break;
                }
            }
            if !answered {
                lock.show_reply(LockCard::Refused {
                    message: "Plutos can't answer right now.".to_owned(),
                });
            }
            lock.asking.set(false);
        });
    }

    fn set_shown(&self, s: LockAuthState) {
        self.shown.set(s);
        #[cfg(feature = "test-hooks")]
        println!("AUTH {}", serde_json::to_string(&s).unwrap_or_default());
        self.emit_all(&Event::LockAuth { state: s });
    }

    fn set_busy(&self, on: bool) {
        self.busy.set(on);
        for e in self.entries.borrow().iter() {
            if let Some(f) = &e.field {
                f.set_busy(on);
            }
        }
        if !on {
            self.focus_first();
        }
    }

    /// Puts the keyboard in a real window's field.
    fn focus_first(&self) {
        let field = self.entries.borrow().iter().find_map(|e| e.field.clone());
        if let Some(f) = field {
            let entry = f.entry().clone();
            glib::idle_add_local_once(move || {
                entry.grab_focus();
            });
        }
    }

    fn on_monitor(self: &Rc<Self>, ev: MonitorEvent) {
        let action = reconcile(&mut self.outputs.borrow_mut(), &ev);
        match action {
            Action::Create(name) => {
                let monitor = self.monitors.borrow().get(&name).cloned();
                let entry = match monitor {
                    Some(m) => self.make_window(&name, &m),
                    None => Entry {
                        name,
                        window: None,
                        field: None,
                        view: None,
                    },
                };
                self.entries.borrow_mut().push(entry);
            }
            Action::Destroy(name) => {
                let gone: Vec<Entry> = {
                    let mut entries = self.entries.borrow_mut();
                    let (gone, keep): (Vec<Entry>, Vec<Entry>) =
                        entries.drain(..).partition(|e| e.name == name);
                    *entries = keep;
                    gone
                };
                for e in gone {
                    if let Some(w) = e.window {
                        w.destroy();
                    }
                }
                self.focus_first();
            }
            Action::Nothing => {}
        }
    }

    fn make_window(self: &Rc<Self>, name: &str, monitor: &gdk::Monitor) -> Entry {
        let window = gtk4::Window::builder()
            .application(&self.app)
            .decorated(false)
            .css_classes(["pikko-lock"])
            .build();
        let view = self.views.borrow_mut().create(Surface::Lock);
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&view));
        window.set_child(Some(&overlay));
        let slots = NativeSlots::new(&overlay);
        let field = PasswordField::new();
        // Until the page says where, the field sits mid-screen, so a page
        // that fails to load still leaves a way to type.
        slots.place(
            NativeSlot::Password,
            &field.widget(),
            Rect {
                x: 560,
                y: 450,
                width: 320,
                height: 40,
            },
        );
        view::bridge_attach(
            &view,
            Surface::Lock,
            make_handler(field.clone(), slots.clone(), Rc::downgrade(self)),
        );

        let lock = Rc::downgrade(self);
        field.connect_submit_even_empty(move |secret| {
            if let Some(lock) = lock.upgrade() {
                lock.submit(secret);
            }
        });
        let lock = Rc::downgrade(self);
        if let Some(watch) = field.connect_caps_changed(move |on| {
            if let Some(lock) = lock.upgrade() {
                lock.caps.set(on);
                lock.emit_all(&Event::LockCaps { on });
            }
        }) {
            std::mem::forget(watch);
        }
        let lock = Rc::downgrade(self);
        view.connect_load_changed(move |v, ev| {
            if ev != webkit6::LoadEvent::Finished {
                return;
            }
            let Some(lock) = lock.upgrade() else { return };
            view::emit(
                v,
                &Event::LockAuth {
                    state: lock.shown.get(),
                },
            );
            view::emit(
                v,
                &Event::LockCaps {
                    on: lock.caps.get(),
                },
            );
            if let Some(ev) = lock.last_view.borrow().as_ref() {
                view::emit(v, ev);
            }
            if let Some(card) = lock.last_reply.borrow().clone() {
                view::emit(v, &Event::LockReply(card));
            }
            lock.refresh_view();
            let lock2 = lock.clone();
            v.call_async_javascript_function(
                "return JSON.stringify([...document.querySelectorAll('input')].map(i => i.type));",
                None,
                None,
                None,
                gio::Cancellable::NONE,
                move |result| {
                    if let Ok(value) = result {
                        let types: Vec<String> =
                            serde_json::from_str(value.to_str().as_str()).unwrap_or_default();
                        let mut all = lock2.dom_types.borrow_mut();
                        for t in types {
                            if !all.contains(&t) {
                                all.push(t);
                            }
                        }
                    }
                },
            );
        });
        let entry = field.entry().clone();
        window.connect_map(move |_| {
            let entry = entry.clone();
            glib::idle_add_local_once(move || {
                entry.grab_focus();
            });
        });

        self.instance.assign_window_to_monitor(&window, monitor);
        window.present();
        view.load_uri(&format!(
            "{}index.html",
            scheme::surface_prefix(Surface::Lock)
        ));
        Entry {
            name: name.to_owned(),
            window: Some(window),
            field: Some(field),
            view: Some(view),
        }
    }

    fn submit(self: &Rc<Self>, secret: SecretString) {
        match unlock::decide(self.busy.get(), secret.expose_secret().len()) {
            unlock::Submit::Ignore => {}
            unlock::Submit::Wrong => {
                let n = self.wrong.get() + 1;
                self.wrong.set(n);
                self.set_shown(LockAuthState::Wrong { attempts: n });
            }
            unlock::Submit::Run => {
                self.set_busy(true);
                self.set_shown(LockAuthState::Checking);
                self.pam_attempts.set(self.pam_attempts.get() + 1);
                let (tx, rx) = async_channel::bounded::<AuthOutcome>(1);
                let auth = self.auth.clone();
                let user = self.user.clone();
                std::thread::spawn(move || {
                    let outcome = auth.authenticate(&user, secret);
                    let _ = tx.send_blocking(outcome);
                });
                let lock = self.clone();
                glib::MainContext::default().spawn_local(async move {
                    // A worker that died without answering is a failed check.
                    let outcome = rx.recv().await.unwrap_or(AuthOutcome::Unavailable);
                    lock.finish_attempt(outcome).await;
                });
            }
        }
    }

    async fn finish_attempt(self: &Rc<Self>, outcome: AuthOutcome) {
        if outcome == AuthOutcome::Success {
            self.succeed().await;
            return;
        }
        let wrong = if outcome == AuthOutcome::Wrong {
            let n = self.wrong.get() + 1;
            self.wrong.set(n);
            n
        } else {
            self.wrong.get()
        };
        self.set_shown(unlock::shown(outcome, wrong));
        self.set_busy(false);
    }

    /// PAM said yes: the file goes, the hint goes false, then (and only
    /// then) the lock ends.
    async fn succeed(self: &Rc<Self>) {
        if let Err(e) = since::clear(&since::state_dir()) {
            eprintln!("pikko-lock: lock-since not removed: {e}");
        }
        let conn = self.system.borrow().clone();
        let session = self.session.borrow().clone();
        match (conn, session) {
            (Some(conn), Some(session)) => {
                if let Err(e) = set_locked_hint(&conn, &session, false).await {
                    eprintln!("pikko-lock: LockedHint not cleared: {e}");
                }
            }
            _ => eprintln!("pikko-lock: no logind session, LockedHint not cleared"),
        }
        self.exit.set(0);
        self.instance.unlock();
    }

    /// Writes `lock-since` once the screen is covered and the session id is known.
    fn try_mark(&self) {
        if self.marked.get() || !self.covered.get() {
            return;
        }
        let id = self
            .session
            .borrow()
            .as_ref()
            .map(|s| s.id.clone())
            .or_else(|| {
                std::env::var("XDG_SESSION_ID")
                    .ok()
                    .filter(|s| !s.is_empty())
            });
        let Some(id) = id else { return };
        self.marked.set(true);
        let now = chrono::Local::now().naive_local();
        if let Err(e) = since::mark(&since::state_dir(), &id, now) {
            eprintln!("pikko-lock: lock-since not written: {e}");
        }
    }

    fn set_covered(&self, on: bool) {
        self.covered.set(on);
        if let Some(conn) = self.bus.borrow().as_ref() {
            dbus::emit_covered(conn, on);
        }
    }
}

fn make_handler(field: PasswordField, slots: NativeSlots, lock: Weak<Lock>) -> Handler {
    Rc::new(move |envelope| {
        let field = field.clone();
        let slots = slots.clone();
        let lock = lock.clone();
        async move {
            match envelope.body {
                Call::SurfaceReady
                | Call::SurfaceSetInputRects { .. }
                | Call::SurfaceRequestHeight { .. }
                | Call::SurfaceReleaseKeyboard => Ok(json!(true)),
                Call::SurfaceSetNativeSlot {
                    slot: NativeSlot::Password,
                    rect,
                } => {
                    slots.place(NativeSlot::Password, &field.widget(), rect);
                    Ok(json!(true))
                }
                Call::SurfaceSetNativeSlot { .. } => {
                    Err("The lock screen has no key field.".into())
                }
                Call::LockFocusPassword => {
                    field.entry().grab_focus();
                    Ok(json!(true))
                }
                Call::LockAsk { text } => {
                    if let Some(lock) = lock.upgrade() {
                        lock.ask(&text);
                    }
                    Ok(json!(true))
                }
                // The lock screen never closes itself: only a correct password ends it.
                _ => Err("Not available on the lock screen.".into()),
            }
        }
        .boxed_local()
    })
}

/// Refreshes the page's clock and cards at the top of each minute.
fn schedule_views(lock: Weak<Lock>) {
    let secs = 60 - chrono::Local::now().second().min(59);
    glib::timeout_add_seconds_local_once(secs, move || {
        let Some(lock) = lock.upgrade() else { return };
        lock.refresh_view();
        schedule_views(Rc::downgrade(&lock));
    });
}

fn main() -> ExitCode {
    // SAFETY: first thing in main, before GTK, WebKit or any other thread.
    unsafe { view::scrub_inspector_env() };
    let exit = Rc::new(Cell::new(1u8));
    let app = gtk4::Application::builder()
        .application_id("org.pikkoos.Lock")
        // A second locker (takeover) must not forward to the first.
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let keep: Rc<RefCell<Option<Rc<Lock>>>> = Rc::default();
    let e = exit.clone();
    let k = keep.clone();
    app.connect_activate(move |app| {
        if let Some(lock) = start(app, e.clone()) {
            *k.borrow_mut() = Some(lock);
        }
    });
    app.run_with_args::<&str>(&[]);
    ExitCode::from(exit.get())
}

fn start(app: &gtk4::Application, exit: Rc<Cell<u8>>) -> Option<Rc<Lock>> {
    let fail = |why: &str| {
        eprintln!("pikko-lock: {why}");
        exit.set(EXIT_CANNOT_LOCK);
        None::<Rc<Lock>>
    };
    if !gtk4_session_lock::is_supported() {
        return fail("the compositor does not support ext-session-lock");
    }
    let Some(display) = gdk::Display::default() else {
        return fail("no display");
    };
    let css = gtk4::CssProvider::new();
    css.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(
        &display,
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let views = match ShellViews::new() {
        Ok(v) => v,
        Err(_) => return fail("web views refused to start"),
    };
    scheme::register(views.context(), assets::ASSETS, Rc::new(|_| None));

    let instance = Instance::new();
    let known: Rc<RefCell<HashMap<String, gdk::Monitor>>> = Rc::default();
    let lock = Rc::new(Lock {
        app: app.clone(),
        instance: instance.clone(),
        views: RefCell::new(views),
        entries: RefCell::default(),
        outputs: RefCell::default(),
        monitors: known.clone(),
        covered: Rc::new(Cell::new(false)),
        busy: Cell::new(false),
        wrong: Cell::new(0),
        pam_attempts: Cell::new(0),
        shown: Cell::new(LockAuthState::Idle),
        caps: Cell::new(false),
        auth: Arc::new(PamAuth::new(&unlock::pam_service())),
        user: unlock::current_user(),
        session: RefCell::default(),
        system: RefCell::default(),
        marked: Cell::new(false),
        bus: RefCell::default(),
        exit: exit.clone(),
        dom_types: RefCell::default(),
        asking: Cell::new(false),
        agent_socket: AgentClient::from_env().map(|c| c.socket().to_path_buf()),
        last_view: RefCell::default(),
        refreshing: Cell::new(false),
        last_reply: RefCell::default(),
        #[cfg(feature = "test-hooks")]
        replies: RefCell::default(),
        #[cfg(feature = "test-hooks")]
        dom_text: RefCell::default(),
    });

    // Signals first: `failed` may fire before lock() returns.
    {
        let exit = exit.clone();
        let app = app.clone();
        instance.connect_failed(move |_| {
            eprintln!("pikko-lock: the lock was refused");
            exit.set(EXIT_CANNOT_LOCK);
            app.quit();
        });
    }
    {
        let l = Rc::downgrade(&lock);
        instance.connect_locked(move |_| {
            if let Some(l) = l.upgrade() {
                #[cfg(feature = "test-hooks")]
                println!("LOCKED");
                l.set_covered(true);
                l.try_mark();
            }
        });
    }
    {
        let l = Rc::downgrade(&lock);
        let app = app.clone();
        instance.connect_unlocked(move |_| {
            if let Some(l) = l.upgrade() {
                l.set_covered(false);
                #[cfg(feature = "test-hooks")]
                println!("UNLOCKED");
            }
            app.quit();
        });
    }

    let sink: Sink = {
        let l = Rc::downgrade(&lock);
        Rc::new(move |ev| {
            if let Some(l) = l.upgrade() {
                l.on_monitor(ev);
            }
        })
    };
    GdkMonitors {
        instance: instance.clone(),
        known,
    }
    .watch(sink.clone());
    #[cfg(feature = "test-hooks")]
    if let Some(path) = std::env::var_os("PIKKO_LOCK_FAKE_MONITORS") {
        session::FakeMonitors(path.into()).watch(sink.clone());
    }

    if !instance.lock() {
        eprintln!("pikko-lock: the lock could not be taken");
        exit.set(EXIT_CANNOT_LOCK);
        return None;
    }

    // The session bus: org.pikkoos.Lock1 (and the test hooks).
    {
        let l = Rc::downgrade(&lock);
        let covered = lock.covered.clone();
        // The name is owned until the process exits (OwnerId has no Drop).
        let _ = gio::bus_own_name(
            gio::BusType::Session,
            dbus::NAME,
            gio::BusNameOwnerFlags::NONE,
            move |conn, _| {
                if let Err(e) = dbus::register(&conn, covered.clone()) {
                    eprintln!("pikko-lock: org.pikkoos.Lock1 not registered: {e}");
                }
                if let Some(l) = l.upgrade() {
                    #[cfg(feature = "test-hooks")]
                    if let Err(e) = test_hooks::register(&l, &conn) {
                        eprintln!("pikko-lock: test hooks not registered: {e}");
                    }
                    *l.bus.borrow_mut() = Some(conn);
                }
            },
            |_, _| {},
            |_, _| {},
        );
    }

    // The logind session (for the hint and lock-since).
    {
        let l = Rc::downgrade(&lock);
        glib::MainContext::default().spawn_local(async move {
            let result = async {
                let conn = zbus::Connection::system().await?;
                let session = own_session(&conn).await?;
                Ok::<_, zbus::Error>((conn, session))
            }
            .await;
            let Some(l) = l.upgrade() else { return };
            match result {
                Ok((conn, session)) => {
                    *l.system.borrow_mut() = Some(conn);
                    *l.session.borrow_mut() = Some(session);
                }
                Err(e) => eprintln!("pikko-lock: no logind session: {e}"),
            }
            l.try_mark();
        });
    }

    // The clock and cards are read again at the top of every minute.
    schedule_views(Rc::downgrade(&lock));

    // The lock lives until unlocked or killed.
    std::mem::forget(app.hold());
    Some(lock)
}
