//! What a call is handled with: which window sent it, and a way to tell the
//! page something later.

use std::rc::Rc;

use serde_json::Value;

/// The host side of a window, as an app sees it.
pub trait Host {
    /// Sends `{"event": event, "data": data}` to the window's page.
    fn emit(&self, event: &str, data: Value);

    /// Whether the window still has its page: one that was closed, crashed
    /// or put away with a hidden app hears nothing.
    fn is_open(&self) -> bool {
        true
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

    /// Whether this window's page is still there to hear an event. An app
    /// that keeps a window's context to tell it things later drops it once
    /// this is false.
    pub fn is_open(&self) -> bool {
        self.host.is_open()
    }
}
