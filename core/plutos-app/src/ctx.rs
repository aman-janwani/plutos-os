//! What a call is handled with: which window sent it, a way to tell the
//! page something later, and the host's own password field.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{Ordering, compiler_fence};

use serde_json::Value;

/// Something the person typed in the host's own password field. It has no
/// `Debug`, `Display`, `Clone` or `Serialize`, so it can't be logged, copied
/// or sent to a page by accident, and its memory is zeroed when dropped.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(text: &str) -> Secret {
        Secret(text.as_bytes().to_vec())
    }

    /// The text, for the call that stores or uses it and nothing else.
    pub fn expose(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // Volatile, so the writes are not optimised away.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        compiler_fence(Ordering::SeqCst);
    }
}

/// What the host's password field is waiting for.
pub type SecretFuture = Pin<Box<dyn Future<Output = Option<Secret>>>>;

/// The host side of a window, as an app sees it.
pub trait Host {
    /// Sends `{"event": event, "data": data}` to the window's page.
    fn emit(&self, event: &str, data: Value);

    /// Asks the person for a password in the host's own field, drawn over
    /// the window and never in the page (a page's calls carry no secret).
    /// `title` heads it; `field` names the field. `None` when they cancel or
    /// the host has no field.
    fn ask_secret(&self, title: &str, field: &str) -> SecretFuture {
        let _ = (title, field);
        Box::pin(std::future::ready(None))
    }
}

/// One call's context.
#[derive(Clone)]
pub struct AppCtx {
    win_id: u32,
    host: Rc<dyn Host>,
}

impl AppCtx {
    pub fn new(win_id: u32, host: Rc<dyn Host>) -> Self {
        AppCtx { win_id, host }
    }

    /// The window's number, never reused in this process (an app may keep
    /// one small session per window under it).
    pub fn win_id(&self) -> u32 {
        self.win_id
    }

    /// Tells this window's page `event`, with `data`.
    pub fn emit(&self, event: &str, data: Value) {
        self.host.emit(event, data);
    }

    /// Asks the person for a password in the host's own field (see
    /// [`Host::ask_secret`]).
    pub fn ask_secret(&self, title: &str, field: &str) -> SecretFuture {
        self.host.ask_secret(title, field)
    }
}
