//! Plutos Browser: our own web browser on Ubuntu's WebKitGTK, never patched.
//!
//! One window: the browser's own buttons (the "chrome") are a Plutos web app
//! at `pikko://app/browser/`, in pikko-web-host's context; each page is a
//! native WebKit view placed over the chrome's page area, in a context and a
//! lasting network session of its own ([`views::PageViews`]). The two never
//! share a context, a session or a script. Linux only.
#![allow(clippy::collapsible_if, clippy::type_complexity)]

pub mod area;
pub mod bridge;
pub mod errors;
pub mod views;
pub mod window;

/// Whether this computer may show web pages. Task 45a's sandbox check
/// decides it from the first web process ("No sandbox, no web pages"); on
/// `Refuse` no page view is ever made and the chrome says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageGate {
    Allow,
    Refuse,
}
