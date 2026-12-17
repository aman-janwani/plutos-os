//! Plutos Browser's core: what needs no display. GTK-free, so it builds and
//! tests on every platform (a Mac port later is mostly a new view layer).
//!
//! Task 45f brings [`sleep`]: when a background tab is put to sleep, and how
//! much memory the computer has left. Tabs, history, origins and the rest
//! arrive in their own tasks (45b, 45c, ...).

pub mod sleep;
mod tabs;

pub use sleep::{Memory, SleepPolicy, read_memory};
pub use tabs::{TabId, TabState};
