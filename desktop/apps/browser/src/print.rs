//! Printing (Task 45d): GTK's print dialog for the front tab, through
//! `webkit6::PrintOperation`. A page's own `window.print()` opens the same
//! dialog (WebKit's default), never a print without it.

use std::rc::Rc;

use gtk4::glib;
use webkit6::PrintOperation;

use crate::window::Browser;

pub fn print(b: &Rc<Browser>) {
    let Some(page) = b.page() else { return };
    let op = PrintOperation::new(&page);
    op.connect_failed(|_, e| glib::g_warning!("pikko-browser", "printing failed: {e}"));
    op.run_dialog(Some(&b.window));
}
