//! Plutos Browser's web process extension (Task 45f).
//!
//! WebKit loads it into every page's web process. It does one thing: every
//! [`EVERY_S`] seconds, and once when a page is made, it tells the page's view
//! how much memory its web process uses (`Pss:` of `/proc/self/smaps_rollup`,
//! which the sandbox's own `/proc` shows), as the user message
//! [`MEMORY_MESSAGE`] with a `u64` in kB. The browser uses it to stop a tab
//! that runs away in the back, and only tells the person when it is the tab
//! they see (`pikko_browser::sleep`). WebKit itself has no way to say which
//! process is which tab's.
//!
//! It reads no page content, runs no script and changes nothing in the page.

use std::ffi::{c_char, c_void};
use std::ptr;

use glib_sys::{gboolean, gpointer};
use gobject_sys::GObject;

/// The user message's name.
pub const MEMORY_MESSAGE: &str = "pikko-memory-kb";
const MEMORY_MESSAGE_C: &std::ffi::CStr = c"pikko-memory-kb";

/// How often each page reports.
pub const EVERY_S: u32 = 5;

unsafe extern "C" {
    fn webkit_user_message_new(
        name: *const c_char,
        parameters: *mut glib_sys::GVariant,
    ) -> *mut c_void;
    fn webkit_web_page_send_message_to_view(
        page: *mut c_void,
        message: *mut c_void,
        cancellable: *mut c_void,
        callback: *mut c_void,
        user_data: gpointer,
    );
}

/// `Pss:` of `smaps_rollup`, in kB.
fn pss_kb(text: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix("Pss:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
}

unsafe fn report(page: *mut c_void) {
    let Some(kb) = std::fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .as_deref()
        .and_then(pss_kb)
    else {
        return;
    };
    // SAFETY: page is a live WebKitWebPage (the weak pointer is checked by the
    // caller); the message and its floating GVariant are consumed by the send.
    unsafe {
        let parameters = glib_sys::g_variant_new_uint64(kb);
        let message = webkit_user_message_new(MEMORY_MESSAGE_C.as_ptr(), parameters);
        webkit_web_page_send_message_to_view(
            page,
            message,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
    }
}

/// One page's timer: a weak pointer to the page, cleared by GObject when the
/// page goes.
unsafe extern "C" fn tick(slot: gpointer) -> gboolean {
    // SAFETY: slot is the Box<gpointer> made in page_created, alive until
    // free_slot.
    unsafe {
        let page = *(slot as *mut gpointer);
        if page.is_null() {
            return glib_sys::G_SOURCE_REMOVE;
        }
        report(page);
    }
    glib_sys::G_SOURCE_CONTINUE
}

unsafe extern "C" fn free_slot(slot: gpointer) {
    // SAFETY: slot is the Box<gpointer> made in page_created; this is its only
    // free (the timer's destroy notify).
    unsafe {
        let slot = slot as *mut gpointer;
        if !(*slot).is_null() {
            gobject_sys::g_object_remove_weak_pointer(*slot as *mut GObject, slot);
        }
        drop(Box::from_raw(slot));
    }
}

unsafe extern "C" fn page_created(_extension: gpointer, page: gpointer, _data: gpointer) {
    // SAFETY: page is the WebKitWebPage the signal passes; the slot lives until
    // the timer's destroy notify.
    unsafe {
        let slot: *mut gpointer = Box::into_raw(Box::new(page));
        gobject_sys::g_object_add_weak_pointer(page as *mut GObject, slot);
        report(page);
        glib_sys::g_timeout_add_seconds_full(
            glib_sys::G_PRIORITY_DEFAULT,
            EVERY_S,
            Some(tick),
            slot as gpointer,
            Some(free_slot),
        );
    }
}

/// WebKit's entry point.
///
/// # Safety
/// Called once by WebKit with its `WebKitWebProcessExtension`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn webkit_web_process_extension_initialize(extension: gpointer) {
    type PageCreated = unsafe extern "C" fn(gpointer, gpointer, gpointer);
    // SAFETY: GCallback is the untyped form GObject calls back with the
    // signal's own arguments (extension, page, user data).
    unsafe {
        let handler: unsafe extern "C" fn() =
            std::mem::transmute::<PageCreated, unsafe extern "C" fn()>(page_created);
        gobject_sys::g_signal_connect_data(
            extension as *mut GObject,
            c"page-created".as_ptr(),
            Some(handler),
            ptr::null_mut(),
            None,
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pss() {
        assert_eq!(pss_kb("Rss: 10 kB\nPss:      98765 kB\n"), Some(98765));
        assert_eq!(pss_kb("Rss: 10 kB\n"), None);
    }

    #[test]
    fn the_name_is_the_same_in_both_forms() {
        assert_eq!(MEMORY_MESSAGE_C.to_str().unwrap(), MEMORY_MESSAGE);
    }
}
