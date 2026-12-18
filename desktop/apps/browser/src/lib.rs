//! Plutos Browser: Plutos's own web browser on Ubuntu's WebKitGTK, never
//! patched, with WebKit's bubblewrap sandbox always on
//! (docs/design/2026-12-17-plutos-browser-design.md). Linux only.
//!
//! Task 45a, the sandbox check: [`env::scrub_env`] runs first in `main`;
//! [`doctor`] finds the browser's web process and checks it has its own pid
//! namespace and `Seccomp: 2`; [`PageGate`] turns that into the rule "no
//! sandbox, no web pages". `pikko-browser --doctor [--json]` prints it.
//!
//! Task 45b, the window: the browser's own buttons (the "chrome") are a
//! Plutos web app at `pikko://app/browser/`, in pikko-web-host's context;
//! each page is a native WebKit view placed over the chrome's page area, in
//! a context and a lasting network session of its own ([`views::PageViews`]).
//! The two never share a context, a session or a script.
//!
//! Task 45c, tabs: [`tabs::PageTabs`] keeps one WebKit view per tab in step
//! with `pikko_browser_core::tabs::Tabs`, saves the session, records history
//! and asks before a form is sent again; [`restore`] brings tabs back after a
//! crash or an update.
//!
//! Task 45d, tools: [`downloads`], [`find`], [`permissions`], [`popover`],
//! [`print`] and [`reader`] (and the bookmarks and zoom calls in
//! [`window`]); in test-hooks builds the rig's bus object (`test_hooks`).
#![allow(clippy::collapsible_if, clippy::type_complexity)]

pub mod area;
pub mod bridge;
pub mod doctor;
pub mod downloads;
pub mod env;
pub mod errors;
pub mod find;
pub mod permissions;
pub mod popover;
pub mod print;
pub mod reader;
pub mod restore;
pub mod tabs;
#[cfg(feature = "test-hooks")]
mod test_hooks;
#[cfg(feature = "test-hooks")]
pub mod testctl;
pub mod views;
pub mod window;

/// The browser's own page (its chrome), embedded from `dist/apps/browser`
/// by build.rs.
pub mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

use doctor::SandboxReport;

/// Whether this computer may show web pages, from the first web process's
/// [`SandboxReport`]: "No sandbox, no web pages" (design 3.1). On `Refuse`
/// the browser shows "This computer can't run web pages safely." and offers
/// Firefox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageGate {
    Allow,
    Refuse,
}

impl From<&SandboxReport> for PageGate {
    fn from(report: &SandboxReport) -> PageGate {
        if report.safe() {
            PageGate::Allow
        } else {
            PageGate::Refuse
        }
    }
}

impl PageGate {
    /// The window's rule: pages load only when there is at least one web
    /// process below the browser and every one of them is in the sandbox
    /// (the chrome's and the page views' alike).
    pub fn from_all(reports: &[SandboxReport]) -> PageGate {
        if !reports.is_empty() && reports.iter().all(SandboxReport::safe) {
            PageGate::Allow
        } else {
            PageGate::Refuse
        }
    }
}
