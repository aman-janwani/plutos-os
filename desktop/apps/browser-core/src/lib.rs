//! Plutos Browser's pure parts: no GTK, so they test without a display and
//! a Mac port later is mostly a new view layer.
//!
//! On this branch (Task 45e) only `filters` is here; Task 45b adds `origin`
//! and the crate's other modules.

pub mod filters;

pub use filters::{FilterError, MAX_FILTER_BYTES, MAX_RULES, filter_id, validate_filter};
