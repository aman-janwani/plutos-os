//! Plutos Browser: Plutos's own web browser on Ubuntu's WebKitGTK, never
//! patched, with WebKit's bubblewrap sandbox always on
//! (docs/design/2026-12-17-plutos-browser-design.md). Linux only.
//!
//! Task 45i, saved passwords (D1): [`passwords`] keeps sign-ins in the system
//! keyring and offers to save one after a person submits a form; [`fill`]
//! watches the page from its own script world and fills a sign-in only after a
//! person clicks it in the fill window, which the assistant never sees.

pub mod fill;
pub mod passwords;
pub mod private;
