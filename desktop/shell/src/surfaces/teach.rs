//! The teach layer (PAP Task 31, spec "On-screen teaching overlays"): the
//! marks Plutos draws to show a person where to click (an arrow, a ring, a
//! note, numbered steps). One web surface per screen, covering the whole
//! screen (it ignores the menu bar's and the dock's reserved space), over
//! everything (the overlay layer), and only while there are marks.
//!
//! - **Clicks pass through everywhere:** its input region is empty from the
//!   start, and the host never takes a clickable area from its page.
//! - **No keyboard:** `KeyboardMode::None`, always.
//! - **Not protected:** it is not in the protected-surface registry, so
//!   computer control may act at a point under a mark (the marks show
//!   where to click, they are not Plutos's own controls).
//! - **Never read by the assistant:** it publishes no PAP tree (the bridge
//!   lists it nowhere, and the compositor makes scenes only for the dock,
//!   the menu bar, the app grid and the home), the helper reads no shell
//!   layer surface through AT-SPI, and it is hidden for every picture the
//!   helper takes (`TeachHide`, see `crate::host::teach`).
//!
//! The marks come from the input helper over `TeachMarks` and are drawn by
//! `pikko://shell/teach/`.

use gtk4::gdk;
use gtk4_layer_shell::{KeyboardMode, Layer};
use pikko_web_host::layer::{Edges, LayerSpec};

/// The layer-shell namespace of every teach layer.
pub const NAMESPACE: &str = "pikko-teach";

/// The teach layer on `monitor`: the whole screen, over everything, with
/// no keyboard.
pub fn spec(monitor: &gdk::Monitor) -> LayerSpec {
    LayerSpec {
        layer: Layer::Overlay,
        anchors: Edges::ALL,
        exclusive: -1,
        keyboard: KeyboardMode::None,
        monitor: Some(monitor.clone()),
        namespace: NAMESPACE,
    }
}
