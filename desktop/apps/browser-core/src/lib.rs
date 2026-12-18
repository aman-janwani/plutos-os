//! Plutos Browser's pure core (docs/design/2026-12-17-plutos-browser-design.md):
//! no GTK, so it tests without a display and builds on every platform.

pub mod origin;

pub use origin::Origin;
