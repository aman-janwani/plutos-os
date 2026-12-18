//! pikko-browser: Plutos Browser. `pikko-browser [https://…]`; a second
//! launch brings the running window forward (GApplication id
//! `org.pikkoos.Browser`).

use gtk4::prelude::*;

fn main() -> gtk4::glib::ExitCode {
    // SAFETY: first thing in main, before GTK, WebKit or any other thread.
    // (Task 45a's `scrub_env` also removes the sandbox switch.)
    unsafe {
        pikko_web_host::view::scrub_inspector_env();
        std::env::remove_var("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS");
    }
    pikko_browser::build().run()
}
