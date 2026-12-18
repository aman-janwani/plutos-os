//! The teach layer's marks (PAP Task 31), as the host sends them to the
//! page in `teach_marks`. Rectangles are in the surface's own points; the
//! shell turns the helper's screen points into them for each screen.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What a mark draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/")]
pub enum TeachKind {
    /// An arrow that points at the rectangle from outside it.
    Arrow,
    /// A ring around the rectangle.
    Highlight,
    /// Plain text near the rectangle.
    Note,
    /// One numbered step of a path (its number is `n`).
    Steps,
}

/// A rectangle in points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/")]
pub struct TeachRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// One mark. `text` is shown only for a note, and always as text; `n` is a
/// step's number (1 and up), 0 for every other kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/src/gen/")]
pub struct TeachMark {
    pub kind: TeachKind,
    pub rect: TeachRect,
    pub text: String,
    pub n: u32,
}
