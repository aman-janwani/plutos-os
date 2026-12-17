//! Stub for the failing run.
pub const SANDBOX_VARIABLES: [&str; 1] = ["WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS"];

/// # Safety
/// Call first thing in `main`.
pub unsafe fn scrub_env() {}
