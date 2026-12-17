//! pikko-share-picker: the screen-share chooser for xdg-desktop-portal-wlr
//! (`chooser_type=dmenu`, `chooser_cmd=/usr/libexec/pikko/pikko-share-picker`).
//!
//! The portal writes the choices on stdin (`Monitor: <name>` per line). The
//! picker shows a native card ("An app wants to see your screen") with one
//! button per monitor and Cancel, prints the chosen line on stdout and exits
//! 0. No choice (Cancel, Esc, closing the card, 60 s of no answer, nothing
//! to choose from) prints nothing and exits 1. Monitors only: labwc has no
//! window capture. It runs on whatever socket the portal gave it (the
//! trusted one) and nothing is shown at rest because the process does not
//! exist then. No WebKit.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};
use pikko_shell_core::sharing::{
    CANCEL, CARD_TITLE, MAX_INPUT, Monitor, NAMESPACE, TIMEOUT, chosen_output, parse_monitors,
};
use pikko_shell_core::shellctl;

fn main() -> glib::ExitCode {
    if std::env::args_os().len() > 1 {
        eprintln!("pikko-share-picker: takes no arguments");
        return glib::ExitCode::from(2);
    }
    let mut input = Vec::new();
    // A bounded read; the portal closes stdin after its list.
    let _ = std::io::stdin()
        .lock()
        .take(MAX_INPUT as u64)
        .read_to_end(&mut input);
    let monitors = parse_monitors(&String::from_utf8_lossy(&input));
    if monitors.is_empty() {
        return glib::ExitCode::FAILURE;
    }

    // AT-SPI names the application after the program.
    glib::set_prgname(Some(NAMESPACE));
    let app = gtk4::Application::builder()
        .application_id("org.pikkoos.SharePicker")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let chosen: Rc<RefCell<Option<Monitor>>> = Rc::default();
    {
        let chosen = chosen.clone();
        app.connect_activate(move |app| build(app, &monitors, &chosen));
    }
    app.run_with_args::<&str>(&[]);

    let picked = chosen.borrow().clone();
    match picked {
        Some(m) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(chosen_output(&m).as_bytes()).is_err() || out.flush().is_err() {
                return glib::ExitCode::FAILURE;
            }
            glib::ExitCode::SUCCESS
        }
        None => glib::ExitCode::FAILURE,
    }
}

fn build(app: &gtk4::Application, monitors: &[Monitor], chosen: &Rc<RefCell<Option<Monitor>>>) {
    add_css();
    let window = gtk4::Window::builder()
        .application(app)
        .title("Share your screen")
        .css_classes(["pikko-picker-window"])
        .build();
    window.init_layer_shell();
    window.set_layer(Layer::Overlay);
    window.set_namespace(Some(NAMESPACE));
    window.set_keyboard_mode(KeyboardMode::OnDemand);

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.add_css_class("pikko-picker");
    let title = gtk4::Label::new(Some(CARD_TITLE));
    title.add_css_class("words");
    title.set_wrap(true);
    title.set_xalign(0.0);
    card.append(&title);

    let first: RefCell<Option<gtk4::Button>> = RefCell::new(None);
    for m in monitors {
        let button = gtk4::Button::with_label(&m.name);
        button.add_css_class("suggested-action");
        button.set_tooltip_text(Some(&format!("Share {}", m.name)));
        let (chosen, window, m) = (chosen.clone(), window.clone(), m.clone());
        button.connect_clicked(move |_| {
            *chosen.borrow_mut() = Some(m.clone());
            window.close();
        });
        card.append(&button);
        first.borrow_mut().get_or_insert(button);
    }
    let cancel = gtk4::Button::with_label(CANCEL);
    {
        let window = window.clone();
        cancel.connect_clicked(move |_| window.close());
    }
    card.append(&cancel);
    window.set_child(Some(&card));

    // Esc is Cancel.
    let keys = gtk4::EventControllerKey::new();
    {
        let window = window.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                window.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    window.add_controller(keys);

    // While the card shows, the shell counts it as a system prompt, so no
    // teaching mark is ever drawn over it. Said before the card maps (and
    // waited for, briefly); its closing is said too, and the shell also
    // sees this program's bus name go.
    window.connect_map(|_| tell_shell(true));
    window.connect_unmap(|_| tell_shell(false));

    // No answer in a minute is Cancel.
    {
        let window = window.clone();
        glib::timeout_add_local_once(TIMEOUT, move || window.close());
    }
    window.present();
    if let Some(b) = first.borrow().as_ref() {
        b.grab_focus();
    }
}

/// `SharePickerOpen(open)` on the shell. Best effort: no shell, no marks.
fn tell_shell(open: bool) {
    let Ok(conn) =
        gtk4::gio::bus_get_sync(gtk4::gio::BusType::Session, None::<&gtk4::gio::Cancellable>)
    else {
        return;
    };
    if let Err(e) = conn.call_sync(
        Some(shellctl::BUS_NAME),
        shellctl::PATH,
        shellctl::INTERFACE,
        shellctl::SHARE_PICKER_OPEN,
        Some(&(open,).to_variant()),
        None,
        gtk4::gio::DBusCallFlags::NO_AUTO_START,
        500,
        None::<&gtk4::gio::Cancellable>,
    ) {
        eprintln!("pikko-share-picker: the shell wasn't told: {e}");
    }
}

fn add_css() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let css = gtk4::CssProvider::new();
    css.load_from_string(
        "window.pikko-picker-window { background: transparent; }\n\
         .pikko-picker { background: rgba(46, 43, 51, 0.96); color: #F4E6D2; \
           border-radius: 16px; padding: 24px; min-width: 380px; font-family: Inter; }\n\
         .pikko-picker .words { font-family: Sora; font-size: 13.5pt; font-weight: 600; }\n\
         .pikko-picker button { border-radius: 10px; padding: 8px 16px; }\n\
         .pikko-picker button.suggested-action { background: #C98E62; color: #16141A; }\n\
         .pikko-picker *:focus-visible { outline: 2px solid #8CCBEA; }",
    );
    gtk4::style_context_add_provider_for_display(
        &display,
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
