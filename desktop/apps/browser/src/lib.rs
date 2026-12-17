//! Plutos Browser: Plutos's own web browser on Ubuntu's WebKitGTK. The
//! decisions live in `pikko-browser-core`; this crate is the GTK and WebKit
//! side.

pub mod bridge;
pub mod restore;
pub mod tabs;
#[cfg(feature = "test-hooks")]
pub mod testctl;
pub mod views;
pub mod window;
