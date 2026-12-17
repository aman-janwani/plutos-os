//! Plutos Browser: Plutos's own web browser on Ubuntu's WebKitGTK.
//!
//! This branch (Task 45e) carries private windows and tracker blocking.
//! The window, its chrome and the sandbox check come from Tasks 45a and
//! 45b; until they merge, [`build`] is a stand-in that opens one page per
//! window so the private window and the tracker list can be tested.

pub mod filters;
pub mod private;
pub mod views;

use std::cell::OnceCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use webkit6::prelude::*;

pub use private::{PRIVATE_APP_ID, open_private_window};
use views::{PageViews, Profile};

/// The browser's application id (Task 45b's `AppId::Browser`).
pub const APP_ID: &str = "org.pikkoos.Browser";

/// What the command line asks for: `pikko-browser [--private-window] [URL]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Opening {
    pub private: bool,
    pub url: Option<String>,
}

/// Reads the arguments after the program's name. Only http and https
/// addresses are taken; anything else is left out.
pub fn parse_args(args: &[String]) -> Opening {
    let mut out = Opening::default();
    for a in args {
        match a.as_str() {
            "--private-window" => out.private = true,
            u if private::is_web_address(u) => out.url = Some(u.to_owned()),
            other => eprintln!(
                "pikko-browser: left out an argument: {}",
                other.chars().take(40).collect::<String>()
            ),
        }
    }
    out
}

/// The application (stand-in until Task 45b's window and chrome merge). A
/// second start hands its command line to the running browser.
pub fn build() -> gtk4::Application {
    let app = gtk4::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let profile = Profile::default_dirs();
    // The lasting session is made only when an ordinary window opens: a
    // browser started for a private window never opens the profile.
    let lasting: Rc<OnceCell<PageViews>> = Rc::new(OnceCell::new());

    app.connect_startup(move |app| {
        let action = gio::SimpleAction::new("new-private-window", None);
        let a = app.downgrade();
        action.connect_activate(move |_, _| {
            if let Some(app) = a.upgrade() {
                open_private_window(&app);
            }
        });
        app.add_action(&action);
    });
    app.connect_shutdown(|_| filters::forget_run_only());

    app.connect_command_line(move |app, cmd| {
        let args: Vec<String> = cmd
            .arguments()
            .into_iter()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let opening = parse_args(&args);
        if opening.private {
            private::open_private_window_at(app, opening.url.as_deref());
        } else {
            // The tracker list starts with the first window: in the
            // profile's cache for an ordinary one (a private one starts it
            // for that run only, see `filters::start_private`).
            filters::start(&profile.cache);
            let views = lasting.get_or_init(|| PageViews::new(&profile));
            open_window(app, views, opening.url.as_deref());
        }
        glib::ExitCode::SUCCESS
    });
    app
}

/// An ordinary window with one page: Task 45b's window replaces it.
fn open_window(app: &gtk4::Application, views: &PageViews, url: Option<&str>) {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Plutos Browser")
        .default_width(1200)
        .default_height(800)
        .build();
    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    column.append(&filters::notice());
    let view = views.create();
    view.set_hexpand(true);
    view.set_vexpand(true);
    column.append(&view);
    window.set_child(Some(&column));
    let url = url.unwrap_or("about:blank").to_owned();
    let weak = view.downgrade();
    filters::when_ready(move || {
        if let Some(v) = weak.upgrade() {
            v.load_uri(&url);
        }
    });
    window.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_are_opened_from_the_command_line() {
        let a = |v: &[&str]| parse_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            a(&["--private-window", "https://example.com/"]),
            Opening {
                private: true,
                url: Some("https://example.com/".into())
            }
        );
        assert_eq!(a(&["file:///etc/passwd"]).url, None);
        assert_eq!(a(&["javascript:alert(1)"]).url, None);
        assert_eq!(
            a(&["HTTP://example.com/"]).url.as_deref(),
            Some("HTTP://example.com/")
        );
        assert!(!a(&[]).private);
    }
}
