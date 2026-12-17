//! Placeholder until Task 45c: only the tab's id, which the sleep policy
//! names. 45c's `Tabs` replaces this file.

/// One tab, for as long as the window lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabId(pub u32);
