//! The page context's memory limit, with and without our web process
//! extension (Task 45f). Pure: no display needed.

use std::fs;

use pikko_browser::sleep::{
    EXTENSION_FILE, FALLBACK_KILL_THRESHOLD, has_extension, memory_pressure_settings,
};

#[test]
fn with_the_extension_webkit_never_kills() {
    let mut s = memory_pressure_settings(true);
    assert_eq!(s.memory_limit(), 1024);
    assert_eq!(s.kill_threshold(), 0.0);
    assert_eq!(s.conservative_threshold(), 0.8);
    assert_eq!(s.strict_threshold(), 0.9);
}

#[test]
fn without_it_webkit_kills_at_one_and_a_half_times_the_limit() {
    // No reports means the browser can't stop a runaway page itself: WebKit
    // does, for every tab, rather than nothing doing it at all.
    let mut s = memory_pressure_settings(false);
    assert_eq!(FALLBACK_KILL_THRESHOLD, 1.5);
    assert_eq!(s.kill_threshold(), 1.5);
    assert_eq!(s.strict_threshold(), 0.9);
}

#[test]
fn the_extension_is_found_only_as_its_own_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!has_extension(dir.path()));
    fs::write(dir.path().join("libother.so"), b"x").unwrap();
    assert!(!has_extension(dir.path()));
    fs::write(dir.path().join(EXTENSION_FILE), b"x").unwrap();
    assert!(has_extension(dir.path()));
    assert!(!has_extension(&dir.path().join("missing")));
}
