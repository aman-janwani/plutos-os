//! Open in Firefox, the browser's side (Task 45j): Firefox is asked of
//! systemd as a unit of its own, with exactly the hand-off's words (no shell
//! between) and an app's environment; a missing Firefox says so; the bar
//! shows only on listed sites; the refusal screen's button takes the same
//! path. Starting the unit for real is `t_browser_firefox.sh`'s.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use pikko_browser::compat::{self, FirefoxError, Launch};
use pikko_browser_core::handoff::{Needs, handoff};

/// A folder holding an executable `firefox`.
fn fake_firefox(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let f = bin.join("firefox");
    fs::write(&f, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn env_with(path: &Path) -> Vec<(String, String)> {
    [
        ("PATH", path.display().to_string()),
        ("HOME", "/home/me".to_owned()),
        ("LANG", "ta_IN.UTF-8".to_owned()),
        ("WAYLAND_DISPLAY", "wayland-apps".to_owned()),
        ("XDG_ACTIVATION_TOKEN", "old-token".to_owned()),
        ("PIKKO_BROWSER_TEST_SANDBOX", "off".to_owned()),
        ("INVOCATION_ID", "the-browsers-own".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

fn plan(url: &str, private: bool, env: &[(String, String)]) -> Result<Launch, FirefoxError> {
    compat::launch_plan(&handoff(url, private).unwrap(), env, 0x1234abcd)
}

#[test]
fn firefox_gets_a_unit_of_its_own_with_only_the_address() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let l = plan(
        "https://me:pw@example.com/a b?x=1;rm -rf ~#$(id)",
        false,
        &env_with(&bin),
    )
    .unwrap();
    // Its own service, named for Firefox (never the browser's unit).
    assert_eq!(l.unit, "app-pikko-firefox-1234abcd.service");
    assert_eq!(l.program, bin.join("firefox").display().to_string());
    // The words exactly: no shell runs them (`;`, `$( )` and `~` stay
    // inside the one address word).
    assert_eq!(
        l.argv,
        [
            "firefox",
            "https://example.com/a%20b?x=1;rm%20-rf%20~#$(id)"
        ]
    );
}

#[test]
fn firefox_gets_an_apps_environment_not_the_browsers_own() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let l = plan("https://example.com/", false, &env_with(&bin)).unwrap();
    let get = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(get("WAYLAND_DISPLAY"), Some("wayland-apps"));
    assert_eq!(get("HOME"), Some("/home/me"));
    assert_eq!(get("LANG"), Some("ta_IN.UTF-8"));
    for gone in [
        "PIKKO_BROWSER_TEST_SANDBOX",
        "INVOCATION_ID",
        "XDG_ACTIVATION_TOKEN",
    ] {
        assert_eq!(get(gone), None, "{gone} reached Firefox");
    }
}

#[test]
fn private_runs_a_private_window() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let l = plan("https://example.com/", true, &env_with(&bin)).unwrap();
    assert_eq!(
        l.argv,
        ["firefox", "--private-window", "https://example.com/"]
    );
}

#[test]
fn firefox_missing_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let err = plan("https://example.com/", false, &env_with(&empty)).unwrap_err();
    assert_eq!(err, FirefoxError::Missing);
    assert_eq!(err.to_string(), "Firefox isn't installed.");
    assert_eq!(compat::MISSING, "Firefox isn't installed.");
}

#[test]
fn no_unit_means_no_firefox_and_says_so() {
    assert_eq!(
        FirefoxError::NoUnit.to_string(),
        "Firefox couldn't be started apart from Plutos Browser, so it wasn't opened."
    );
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
