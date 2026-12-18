//! The fill rig (test-hooks only, never packaged): the browser's saved-password
//! code in a window of its own, for `desktop/docker/cc-tests/t_browser_passwords.sh`,
//! until Task 45b's window and chrome exist.
//!
//!   fill_rig --url URL --bridge-log FILE --commands FIFO [--private]
//!
//! One page view in a context of its own, under the toplevel app id
//! `org.pikkoos.Browser` (`org.pikkoos.Browser.Private` with `--private`),
//! with the system keyring on the session bus (the test's own). What the
//! chrome would be sent goes to FILE, one JSON line each. Lines read from FIFO
//! stand in for the chrome: `key` (the key icon), `save` and `not-now` (the save
//! bar), `load URL`, `quit`. On stdout: `view-offset X Y` (where the page sits
//! in the window, once shown) and what happened, never a secret.

use std::cell::RefCell;
use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_browser::fill::{FillNote, PageFill};
use pikko_browser::passwords::{SaveOffer, SecretServiceKeyring, WindowKind, save_offer_event};
use pikko_browser::private::PRIVATE_APP_ID;
use webkit6::prelude::*;

struct Args {
    url: String,
    bridge_log: String,
    commands: String,
    private: bool,
}

fn args() -> Option<Args> {
    let mut url = None;
    let mut bridge_log = None;
    let mut commands = None;
    let mut private = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--url" => url = it.next(),
            "--bridge-log" => bridge_log = it.next(),
            "--commands" => commands = it.next(),
            "--private" => private = true,
            _ => return None,
        }
    }
    Some(Args {
        url: url?,
        bridge_log: bridge_log?,
        commands: commands?,
        private,
    })
}

fn main() -> glib::ExitCode {
    let Some(args) = args() else {
        eprintln!("usage: fill_rig --url URL --bridge-log FILE --commands FIFO [--private]");
        return glib::ExitCode::from(2);
    };
    let id = if args.private {
        PRIVATE_APP_ID
    } else {
        "org.pikkoos.Browser"
    };
    let app = gtk4::Application::new(Some(id), gio::ApplicationFlags::NON_UNIQUE);
    let args = Rc::new(args);
    app.connect_activate(move |app| build(app, &args));
    let code = app.run_with_args::<&str>(&[]);
    eprintln!("rig: main loop ended");
    code
}

fn build(app: &gtk4::Application, args: &Args) {
    eprintln!("rig: activate");
    let window = if args.private {
        WindowKind::Private
    } else {
        WindowKind::Normal
    };
    let win = gtk4::ApplicationWindow::new(app);
    win.set_decorated(false);
    win.set_default_size(900, 600);

    let ucm = webkit6::UserContentManager::new();
    let context = webkit6::WebContext::new();
    let session = webkit6::NetworkSession::new_ephemeral();
    let settings = webkit6::Settings::new();
    // The page's console goes to the rig's log, where the test looks for leaks.
    settings.set_enable_write_console_messages_to_stdout(true);
    let view = webkit6::WebView::builder()
        .web_context(&context)
        .network_session(&session)
        .user_content_manager(&ucm)
        .settings(&settings)
        .build();
    view.set_hexpand(true);
    view.set_vexpand(true);

    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    column.append(&gtk4::Label::new(Some("Fill rig")));
    column.append(&view);
    win.set_child(Some(&column));
    let w = win.clone();
    view.connect_title_notify(move |v| w.set_title(v.title().as_deref()));

    let bridge_path = args.bridge_log.clone();
    let to_chrome = move |offer: Option<&SaveOffer>| {
        if let Ok(mut f) = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&bridge_path)
        {
            let _ = writeln!(f, "{}", save_offer_event(offer));
        }
    };
    let note = |n: FillNote| println!("note {n:?}");
    let fill = PageFill::attach(
        &view,
        window,
        Arc::new(SecretServiceKeyring),
        win.upcast_ref::<gtk4::Window>(),
        to_chrome,
        note,
    );

    view.load_uri(&args.url);
    win.present();
    eprintln!("rig: window presented");

    // Where the page sits in the window, once laid out.
    let (v, w) = (view.clone(), win.clone());
    glib::timeout_add_local_once(Duration::from_millis(500), move || {
        let p = v
            .compute_point(&w, &gtk4::graphene::Point::new(0.0, 0.0))
            .unwrap_or_else(|| gtk4::graphene::Point::new(0.0, 0.0));
        println!("view-offset {} {}", p.x().round(), p.y().round());
    });

    // The chrome's calls, from the commands FIFO (a test's background job
    // has /dev/null for stdin).
    let (tx, rx) = mpsc::channel::<String>();
    let commands = args.commands.clone();
    std::thread::spawn(move || {
        let Ok(file) = std::fs::File::open(&commands) else {
            eprintln!("rig: can't open the commands file");
            let _ = tx.send("quit".into());
            return;
        };
        for line in std::io::BufReader::new(file).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
        eprintln!("rig: commands closed");
        let _ = tx.send("quit".into());
    });
    let app = app.clone();
    let fill = RefCell::new(Some(fill));
    glib::timeout_add_local(Duration::from_millis(50), move || {
        while let Ok(line) = rx.try_recv() {
            let Some(f) = fill.borrow().clone() else {
                return glib::ControlFlow::Break;
            };
            match line.trim() {
                "key" => f.open_chooser(),
                "save" => f.answer_save(true),
                "not-now" => f.answer_save(false),
                "quit" => {
                    eprintln!("rig: quit");
                    fill.borrow_mut().take();
                    app.quit();
                    return glib::ControlFlow::Break;
                }
                other => {
                    if let Some(url) = other.strip_prefix("load ") {
                        view.load_uri(url);
                    }
                }
            }
        }
        glib::ControlFlow::Continue
    });
}
