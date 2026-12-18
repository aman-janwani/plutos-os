//! Plutos Browser: Plutos's own web browser on Ubuntu's WebKitGTK, never
//! patched. The chrome is a Plutos web page in a chrome-context view; each
//! tab is a WebKit view in the pages' own context and lasting session.
//! Nothing a page does reaches the chrome's context. Linux only.
//!
//! Task 45d's parts: `downloads`, `find`, `permissions`, `popover`, `print`
//! and `reader` (and the bookmarks calls in `bridge`). `views`, `window` and
//! `bridge` are small stubs of Task 45b's (one tab, fixed chrome rows) until
//! that branch lands.
#![allow(clippy::collapsible_if, clippy::type_complexity)]

mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

mod bridge;
pub mod downloads;
pub mod find;
pub mod permissions;
pub mod popover;
pub mod print;
pub mod reader;
#[cfg(feature = "test-hooks")]
mod test_hooks;
pub mod views;
mod window;

pub use window::{Browser, build};
