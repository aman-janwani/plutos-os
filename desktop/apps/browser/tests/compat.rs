//! Open in Firefox, the browser's side (Task 45j): Firefox is started with
//! exactly the hand-off's words, no shell between; a missing Firefox says
//! so; the bar shows only on listed sites; the refusal screen's button takes
//! the same path. A fake `firefox` on a search path of the test's own
//! records the words it got, one per line, NUL-terminated.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pikko_browser::compat::{self, FirefoxError};
use pikko_browser_core::handoff::{Needs, handoff};

/// A folder holding a fake `firefox` that writes its arguments (and how
/// many times it ran) to `got`.
fn fake_firefox(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let got = dir.join("got");
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done >>'{got}.tmp'\necho run >>'{got}.runs'\n/bin/mv '{got}.tmp' '{got}'\n",
        got = got.display()
    );
    let f = bin.join("firefox");
    fs::write(&f, script).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn wait_args(dir: &Path) -> Vec<String> {
    let got = dir.join("got");
    let start = Instant::now();
    while !got.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the fake firefox never ran"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let raw = fs::read(&got).unwrap();
    raw.split(|b| *b == 0)
        .filter(|w| !w.is_empty())
        .map(|w| String::from_utf8(w.to_vec()).unwrap())
        .collect()
}

#[test]
fn runs_firefox_with_only_the_address() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let h = handoff("https://me:pw@example.com/a b?x=1;rm -rf ~#$(id)", false).unwrap();
    compat::run(&h, Some(bin.as_os_str())).expect("Firefox started");
    // One word, exactly the address: no shell ran it (`;`, `$( )` and `~`
    // arrive as they were, escaped by the address's own rules).
    assert_eq!(
        wait_args(dir.path()),
        ["https://example.com/a%20b?x=1;rm%20-rf%20~#$(id)"]
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("got.runs")).unwrap(),
        "run\n"
    );
}

#[test]
fn private_runs_a_private_window() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let h = handoff("https://example.com/", true).unwrap();
    compat::run(&h, Some(bin.as_os_str())).expect("Firefox started");
    assert_eq!(
        wait_args(dir.path()),
        ["--private-window", "https://example.com/"]
    );
}

#[test]
fn firefox_missing_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let h = handoff("https://example.com/", false).unwrap();
    let err = compat::run(&h, Some(empty.as_os_str())).unwrap_err();
    assert_eq!(err, FirefoxError::Missing);
    assert_eq!(err.to_string(), "Firefox isn't installed.");
    assert_eq!(compat::MISSING, "Firefox isn't installed.");
}

#[test]
fn not_a_web_page_is_never_handed_over() {
    assert_eq!(
        compat::open_in_firefox("file:///etc/passwd", false),
        Err(FirefoxError::NotWeb)
    );
    assert_eq!(
        compat::open_in_firefox("-P", true),
        Err(FirefoxError::NotWeb)
    );
    assert_eq!(
        compat::open_in_firefox("about:blank", false),
        Err(FirefoxError::NotWeb)
    );
}

#[test]
fn bar_only_on_known_sites() {
    assert_eq!(
        compat::bar_for("https://www.netflix.com/title/1"),
        Some(Needs::Drm)
    );
    assert_eq!(
        compat::bar_for("https://meet.google.com/x"),
        Some(Needs::Calls)
    );
    assert_eq!(compat::bar_for("https://example.com/"), None);
    assert_eq!(compat::bar_for("about:blank"), None);
    assert_eq!(compat::bar_for("file:///home/me/netflix.com"), None);
    assert_eq!(
        compat::BAR,
        "This site needs features Plutos Browser doesn't have yet. Open in Firefox?"
    );
    assert_eq!(compat::OPEN_IN_FIREFOX, "Open in Firefox");
}

#[test]
fn refusal_screen_button_takes_the_same_path() {
    // With the address the person asked for: the same hand-off as the menu's.
    let h = compat::refusal_handoff(Some("https://example.com/a"), false);
    assert_eq!(
        (h.program, h.args),
        ("firefox", vec!["https://example.com/a".to_owned()])
    );
    let h = compat::refusal_handoff(Some("https://example.com/a"), true);
    assert_eq!(h.args, ["--private-window", "https://example.com/a"]);
    // No address, or one that isn't a web page: Firefox alone, never the
    // address.
    for url in [None, Some("file:///etc/passwd"), Some("-P x")] {
        let h = compat::refusal_handoff(url, false);
        assert_eq!((h.program, h.args.len()), ("firefox", 0), "{url:?}");
        let h = compat::refusal_handoff(url, true);
        assert_eq!(h.args, ["--private-window"], "{url:?}");
    }
}
