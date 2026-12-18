//! Plutos Browser's pure half: no GTK, no WebKit, so it tests without a
//! display and builds on every platform.
//!
//! Task 45b owns `origin`; until its branch lands, the copy here is the
//! smallest one 45d needs (ASCII hosts only). Task 45c owns `bookmarks`, with
//! the same caveat.

pub mod bookmarks;
pub mod downloads;
pub mod origin;
pub mod permissions;
pub mod zoom;

pub use origin::Origin;
