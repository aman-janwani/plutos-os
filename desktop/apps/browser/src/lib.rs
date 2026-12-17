//! Plutos Browser: Plutos's own web browser on Ubuntu's WebKitGTK, never
//! patched, with WebKit's bubblewrap sandbox always on
//! (docs/design/2026-12-17-plutos-browser-design.md). Linux only.
//!
//! Task 45a, the sandbox check: [`env::scrub_env`] runs first in `main`;
//! [`doctor`] finds the browser's web process and checks it has its own pid
//! namespace and `Seccomp: 2`; [`PageGate`] turns that into the rule "no
//! sandbox, no web pages". `pikko-browser --doctor [--json]` prints it.

pub mod doctor;
pub mod env;

/// The browser's own page (its chrome, Task 45b), embedded from
/// `dist/apps/browser` by build.rs.
pub mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

use doctor::SandboxReport;

/// Whether this computer may show web pages, from the first web process's
/// [`SandboxReport`]: "No sandbox, no web pages" (design 3.1). On `Refuse`
/// the browser shows "This computer can't run web pages safely." and offers
/// Firefox (Task 45b).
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
