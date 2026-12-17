//! Placeholder until Task 45c: only what the sleep policy names, as 45c
//! defines it. 45c's `Tabs` replaces this file.

/// A tab, for as long as it is open. Ids start at 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u32);

/// What the rest of the browser needs to know about a tab: which is in
/// front, and what keeps it awake (tab sleep, Task 45f).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabState {
    pub id: TabId,
    /// It has a live web view (not asleep).
    pub awake: bool,
    pub front: bool,
    /// When it was last shown (or opened), in the browser's milliseconds.
    pub last_shown_ms: u64,
    /// It plays sound.
    pub playing: bool,
    /// The assistant works in it: invoked within the last 2 minutes (Task 45g
    /// sets this).
    pub assistant: bool,
    /// Its page asks before it is closed (`try_close` was answered no).
    pub asks_before_close: bool,
}
