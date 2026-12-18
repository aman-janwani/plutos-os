//! Test-rig probe for ext-session-lock (never packaged).
//!
//!   lock-probe --plain        lock the session; one ink window per monitor
//!   lock-probe --with-webkit  the same, with a WebKit view created too
//!   lock-probe --window       no lock: one fullscreen blue window (to show that
//!                             a new client cannot appear over the lock)
//!
//! Prints, one per line: LOCKED, FAILED, UNLOCKED, WINDOW (the --window toplevel
//! is mapped) and `TYPED <n>` (the password field now holds n characters; never
//! the text). The probe unlocks only when the file named by LOCK_PROBE_UNLOCK_FILE
//! appears, the test's way to end a lock; it has no other unlock path, and a
//! failed lock leaves the screen as it was.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;
use gtk4_session_lock as session_lock;

const CSS: &str =
    "window.ink { background-color: #0E1116; } window.blue { background-color: #8FB0FF; }";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Plain,
    WithWebkit,
    Window,
}

fn parse_mode() -> Option<Mode> {
    match std::env::args().nth(1)?.as_str() {
        "--plain" => Some(Mode::Plain),
        "--with-webkit" => Some(Mode::WithWebkit),
        "--window" => Some(Mode::Window),
        _ => None,
    }
}

fn ink_window(app: &gtk::Application) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::builder().application(app).build();
    window.add_css_class("ink");
    let entry = gtk::PasswordEntry::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(320)
        .build();
    entry.connect_changed(|e| println!("TYPED {}", e.text().chars().count()));
    window.set_child(Some(&entry));
    window.connect_map(move |_| {
        entry.grab_focus();
    });
    window
}

fn lock_screen(app: &gtk::Application, mode: Mode) {
    let instance = session_lock::Instance::new();
    // Created but not shown: it only has to be loaded next to the lock library.
    let webview = (mode == Mode::WithWebkit).then(webkit6::WebView::new);
    let windows: Rc<RefCell<Vec<gtk::ApplicationWindow>>> = Rc::default();

    instance.connect_locked(|_| println!("LOCKED"));
    instance.connect_failed(|_| println!("FAILED"));
    instance.connect_monitor({
        let app = app.clone();
        let windows = windows.clone();
        move |instance, monitor| {
            let window = ink_window(&app);
            instance.assign_window_to_monitor(&window, monitor);
            window.present();
            windows.borrow_mut().push(window);
        }
    });
    instance.connect_unlocked({
        let app = app.clone();
        let windows = windows.clone();
        move |_| {
            println!("UNLOCKED");
            for w in windows.borrow_mut().drain(..) {
                w.destroy();
            }
            app.quit();
        }
    });
    if let Some(path) = std::env::var_os("LOCK_PROBE_UNLOCK_FILE") {
        let instance = instance.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            if std::path::Path::new(&path).exists() {
                instance.unlock();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    if !instance.lock() {
        println!("FAILED");
        app.quit();
        return;
    }
    // The probe lives until unlocked or killed; keep everything alive meanwhile.
    std::mem::forget((instance, webview, app.hold()));
}

fn show_window(app: &gtk::Application) {
    let window = gtk::ApplicationWindow::builder().application(app).build();
    window.add_css_class("blue");
    window.fullscreen();
    window.connect_map(|_| println!("WINDOW"));
    window.present();
}

fn main() -> ExitCode {
    let Some(mode) = parse_mode() else {
        eprintln!("usage: lock-probe --plain | --with-webkit | --window");
        return ExitCode::from(2);
    };
    let app = gtk::Application::builder()
        .application_id("org.pikkoos.LockProbe")
        .flags(gio_flags())
        .build();
    app.connect_activate(move |app| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        #[allow(deprecated)]
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().expect("a display"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        match mode {
            Mode::Window => show_window(app),
            Mode::Plain | Mode::WithWebkit => lock_screen(app, mode),
        }
    });
    let code = app.run_with_args::<&str>(&[]);
    ExitCode::from(code.get())
}

fn gio_flags() -> gtk::gio::ApplicationFlags {
    // Two probes at once (takeover) must not forward to each other.
    gtk::gio::ApplicationFlags::NON_UNIQUE
}
