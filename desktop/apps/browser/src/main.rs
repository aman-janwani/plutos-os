//! pikko-browser: the Plutos Browser window. A second launch brings the
//! running window forward (GApplication id `org.pikkoos.Browser`).

use gtk4::prelude::*;

fn main() -> gtk4::glib::ExitCode {
    // SAFETY: first thing in main, before GTK, WebKit or any other thread.
    unsafe {
        pikko_web_host::view::scrub_inspector_env();
        // No sandbox, no web pages: WebKit's own switch to turn it off is
        // never honoured (Task 45a's `scrub_env` takes this over).
        std::env::remove_var("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS");
    }
    pikko_browser::window::build().run()
}
