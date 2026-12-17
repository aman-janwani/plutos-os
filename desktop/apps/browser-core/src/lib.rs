//! Plutos Browser's pure parts: no GTK, no display, builds on every
//! platform, so they test anywhere and a later Mac port is mostly a new view
//! layer.
//!
//! Task 45j stub: `origin` is Task 45b's (only `Origin::from_url` and its
//! `Display` are used here); 45b's file replaces it.

pub mod handoff;
pub mod origin;

pub use origin::Origin;
