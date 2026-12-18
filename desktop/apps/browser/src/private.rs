//! Private windows (Task 45e). Only the app id is here so far: Task 45e adds
//! `open_private_window` and the rest.

/// The toplevel app id of a private window. It is on the built-in never-show
/// list, so the assistant never sees the window.
pub const PRIVATE_APP_ID: &str = "org.pikkoos.Browser.Private";
