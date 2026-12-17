//! pikko-browser: Plutos Browser. `pikko-browser [--private-window] [URL]`.
//! (Task 45a adds `--doctor`, Task 45b the window and chrome.)

use gtk4::prelude::*;

fn main() -> gtk4::glib::ExitCode {
    // SAFETY: first thing in main, before GTK, WebKit or any other thread.
    unsafe { pikko_web_host::view::scrub_inspector_env() };
    pikko_browser::build().run()
}
