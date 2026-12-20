//! Open in Firefox, the browser's side (Task 45j): Firefox is asked of
//! systemd as a unit of its own, with exactly the hand-off's words (no shell
//! between) and an app's environment on the apps' Wayland socket; a missing
//! Firefox or apps' socket says so; the bar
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

/// The browser's own environment: its own Wayland socket (`wayland-0`), a
/// launch token of its own and variables of Plutos's that are its alone.
fn env_with(path: &Path) -> Vec<(String, String)> {
    [
        ("PATH", path.display().to_string()),
        ("HOME", "/home/me".to_owned()),
        ("LANG", "ta_IN.UTF-8".to_owned()),
        ("WAYLAND_DISPLAY", "wayland-0".to_owned()),
        ("XDG_ACTIVATION_TOKEN", "old-token".to_owned()),
        ("DESKTOP_STARTUP_ID", "old-token".to_owned()),
        ("PIKKO_BROWSER_TEST_SANDBOX", "off".to_owned()),
        ("PLUTOS_PAP_SOCKET", "/run/user/1000/plutos/pap".to_owned()),
        ("INVOCATION_ID", "the-browsers-own".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

/// The apps' socket is `wayland-7`; this launch's token is `tok-1`.
fn plan(url: &str, private: bool, env: &[(String, String)]) -> Result<Launch, FirefoxError> {
    compat::launch_plan(
        &handoff(url, private).unwrap(),
        env,
        Some("wayland-7"),
        Some("tok-1"),
        0x1234abcd,
    )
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
    assert_eq!(l.unit, "app-pikko-firefox@1234abcd.service");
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
fn firefox_gets_the_apps_socket_never_the_browsers_own() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let l = plan("https://example.com/", false, &env_with(&bin)).unwrap();
    let get = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    // The apps' socket, not the browser's `wayland-0`, and only once.
    assert_eq!(get("WAYLAND_DISPLAY"), Some("wayland-7"));
    assert_eq!(
        l.env.iter().filter(|(n, _)| n == "WAYLAND_DISPLAY").count(),
        1
    );
    // This launch's token (so Firefox comes to the front), not the
    // browser's old one.
    assert_eq!(get("XDG_ACTIVATION_TOKEN"), Some("tok-1"));
    assert_eq!(get("DESKTOP_STARTUP_ID"), Some("tok-1"));
    // The person's own settings go along.
    assert_eq!(get("HOME"), Some("/home/me"));
    assert_eq!(get("LANG"), Some("ta_IN.UTF-8"));
    // Plutos's own variables and the browser unit's never do.
    for gone in [
        "PIKKO_BROWSER_TEST_SANDBOX",
        "PLUTOS_PAP_SOCKET",
        "INVOCATION_ID",
    ] {
        assert_eq!(get(gone), None, "{gone} reached Firefox");
    }
    assert!(
        l.env
            .iter()
            .all(|(n, _)| !n.starts_with("PIKKO_") && !n.starts_with("PLUTOS_"))
    );
}

#[test]
fn no_apps_socket_means_no_firefox_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    let h = handoff("https://example.com/", false).unwrap();
    let err = compat::launch_plan(&h, &env_with(&bin), None, None, 1).unwrap_err();
    assert_eq!(err, FirefoxError::NoScreen);
    assert_eq!(
        err.to_string(),
        "Plutos can't find the screen connection for apps, so Firefox wasn't opened."
    );
}

#[test]
fn apps_socket_comes_from_apps_env_only() {
    let dir = tempfile::tempdir().unwrap();
    let rt = dir.path();
    assert_eq!(compat::apps_display_in(rt), None, "no file, no socket");
    fs::create_dir_all(rt.join("pikko")).unwrap();
    let write = |text: &str| fs::write(rt.join("pikko/apps.env"), text).unwrap();
    write("WAYLAND_DISPLAY=wayland-3\n");
    assert_eq!(compat::apps_display_in(rt).as_deref(), Some("wayland-3"));
    // A path, another variable or a damaged line is never taken.
    for bad in [
        "WAYLAND_DISPLAY=/run/user/1000/pikko-wl/wayland-0\n",
        "WAYLAND_DISPLAY=wayland-\n",
        "WAYLAND_DISPLAY=../wayland-0\n",
        "DISPLAY=:0\n",
        "",
    ] {
        write(bad);
        assert_eq!(compat::apps_display_in(rt), None, "{bad:?}");
    }
}

#[test]
fn a_firefox_that_cannot_run_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_firefox(dir.path());
    fs::set_permissions(bin.join("firefox"), fs::Permissions::from_mode(0o644)).unwrap();
    let err = plan("https://example.com/", false, &env_with(&bin)).unwrap_err();
    assert_eq!(err, FirefoxError::Missing);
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
        compat::open_in_firefox("file:///etc/passwd", false, None),
        Err(FirefoxError::NotWeb)
    );
    assert_eq!(
        compat::open_in_firefox("-P", true, None),
        Err(FirefoxError::NotWeb)
    );
    assert_eq!(
        compat::open_in_firefox("about:blank", false, None),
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
