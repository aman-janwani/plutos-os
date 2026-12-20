//! The environment the browser starts with. "No sandbox, no web pages"
//! (design 3.1): before anything else runs, the browser removes the variable
//! that turns WebKit's sandbox off, and the remote inspector's, so nothing in
//! the session's environment can weaken it.

/// Variables that would turn WebKit's bubblewrap sandbox off
/// (`WebProcessPoolGLib.cpp`). Removed in every build, test hooks included.
pub const SANDBOX_VARIABLES: [&str; 1] = ["WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS"];

/// Removes [`SANDBOX_VARIABLES`] and, in builds without test hooks,
/// `pikko_web_host::view::INSPECTOR_VARIABLES`.
///
/// # Safety
/// Changes the process environment: call it first thing in `main`, before any
/// other thread exists (so before GTK, GStreamer or WebKit start).
pub unsafe fn scrub_env() {
    for name in SANDBOX_VARIABLES {
        // SAFETY: the caller guarantees no other thread runs yet.
        unsafe { std::env::remove_var(name) };
    }
    // SAFETY: as above. It keeps the inspector variables in test-hooks builds.
    unsafe { pikko_web_host::view::scrub_inspector_env() };
}
