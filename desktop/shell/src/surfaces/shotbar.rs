//! The screenshot bar (design 9.2.13): a small bar at the bottom centre with
//! Area, Window, Screen, Record and Close, opened by Shift+Print
//! (`pikko-shellctl screenshot-bar`). A panel ([`super::panel`]) over the
//! main screen, page `pikko://shell/shotbar/`; its view is freed as soon as
//! it closes.
//!
//! - Area: the page draws a full-screen overlay and the user drags a
//!   rectangle; the shell crops the screen's picture to it (`CaptureRect`).
//!   Esc cancels.
//! - Window: shown only when the shell knows window geometry (it does not
//!   yet: SP2's toplevel info), so the button is hidden. When it is there, a
//!   window is cropped only when it is fully visible, else the page says
//!   "Bring the window to the front first."
//! - Screen: Print's code path. Record: [`crate::services::recorder`]; the
//!   button becomes Stop while it runs.
//!
//! The bar closes before any picture is taken, so it is never in it. A
//! picture goes to `~/Pictures/Screenshots` and nowhere else.
//!
//! The teaching marks (PAP Task 31, [`super::teach`]) stay in a picture or
//! recording the person makes here: they are part of what the person sees
//! and may want to keep or share. Only the input helper's pictures, which
//! the assistant reads, are taken with them hidden (`TeachHide`).

/// The layer-shell namespace of the screenshot bar.
pub const NAMESPACE: &str = "pikko-shotbar";
/// Shown when Window mode is asked for before window geometry exists.
pub const WINDOW_NOT_READY: &str = "Window capture isn't ready yet.";
/// Shown when a window can't be cropped because part of it is hidden.
// Used once the toplevels carry geometry (SP2); until then Window is hidden.
#[allow(dead_code)]
pub const BRING_TO_FRONT: &str = "Bring the window to the front first.";
