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
    /// Its media plays, with sound or muted.
    pub playing: bool,
    /// The assistant works in it: invoked within the last 2 minutes (Task 45g
    /// sets this).
    pub assistant: bool,
    /// Its page asks before it is closed (`try_close` was answered no).
    pub asks_before_close: bool,
    /// Its camera, microphone or screen is in use (a call, even a silent one).
    pub capturing: bool,
    /// It is sending a body (a POST, PUT or PATCH not yet answered).
    pub uploading: bool,
    /// Text was entered in it (an input event on a text field or editable
    /// content), or the assistant set a value, since its page last loaded.
    pub typed: bool,
    /// The person pinned it (Task 45c sets this).
    pub pinned: bool,
    /// It opened a popup that is still open, or is that popup (a payment or a
    /// sign-in waits on the other; Task 45c sets this).
    pub paired: bool,
}
