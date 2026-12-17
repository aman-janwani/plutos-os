//! Open in Firefox (Task 45j). Stub for the failing run.

use std::ffi::OsStr;

use pikko_browser_core::handoff::{Handoff, Needs};

pub const MISSING: &str = "";
pub const BAR: &str = "";
pub const OPEN_IN_FIREFOX: &str = "";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirefoxError {
    NotWeb,
    Missing,
    Failed,
}

pub fn bar_for(_url: &str) -> Option<Needs> {
    None
}

pub fn run(_h: &Handoff, _search_path: Option<&OsStr>) -> Result<(), FirefoxError> {
    Err(FirefoxError::Failed)
}

pub fn refusal_handoff(_url: Option<&str>, _private: bool) -> Handoff {
    Handoff { program: "", args: Vec::new() }
}

pub fn open_in_firefox(_url: &str, _private: bool) -> Result<(), FirefoxError> {
    Err(FirefoxError::Failed)
}

pub fn open_firefox(_url: Option<&str>, _private: bool) -> Result<(), FirefoxError> {
    Err(FirefoxError::Failed)
}

#[cfg(feature = "test-hooks")]
pub fn hook_main(_args: impl Iterator<Item = String>) -> Option<std::process::ExitCode> {
    None
}

impl std::fmt::Display for FirefoxError {
    fn fmt(&self, _f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Ok(())
    }
}
