//! Matching compositor windows to AT-SPI apps (R15). Pure: no bus, no
//! display. The helper is a binary crate, so the modules under test are
//! included from `src/` as they are.
#![allow(dead_code, unused_imports)]

#[path = "../src/logic.rs"]
mod logic;
#[path = "support/pikko_mods.rs"]
mod pikko;
#[path = "../src/walk.rs"]
mod walk;

use pikko::atspi::{AtspiApp, NodeRef};
use pikko::windows::{CompWindow, Match, match_windows, scope_app_id, to_listed};
use pikko_agent::computer::Rect;

const UUID: &str = "0f6c1c1e-5d2b-4c53-9a53-2b4f3c8d7e11";

fn win(id: u32, pid: i32, app_id: &str) -> CompWindow {
    CompWindow {
        id,
        pid,
        app_id: app_id.into(),
        title: "t".into(),
        rect: Rect {
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0,
        },
        output: "HEADLESS-1".into(),
        stacking: 3,
        state: 1,
    }
}

fn app(i: usize, pid: Option<i32>) -> AtspiApp {
    AtspiApp {
        root: NodeRef {
            bus: format!(":1.{i}"),
            path: "/root".into(),
        },
        name: format!("app{i}"),
        pid,
    }
}

fn no_scope(_: i32) -> Option<String> {
    None
}

#[test]
fn window_matches_by_pid() {
    let apps = [app(0, Some(100)), app(1, Some(200))];
    let (m, unmatched) = match_windows(&[win(7, 200, "whatever")], &apps, &no_scope);
    assert_eq!(m, vec![Match { window: 7, app: 1 }]);
    assert!(unmatched.is_empty());
}

#[test]
fn flatpak_window_matches_by_scope_app_id() {
    // The window's pid is the sandbox proxy's; the app's pid is its own.
    let apps = [app(0, Some(300)), app(1, Some(400))];
    let scope = |pid: i32| (pid == 400).then(|| "org.gnome.TextEditor".to_string());
    let (m, unmatched) = match_windows(&[win(5, 999, "org.gnome.TextEditor")], &apps, &scope);
    assert_eq!(m, vec![Match { window: 5, app: 1 }]);
    assert!(unmatched.is_empty());
}

#[test]
fn window_with_no_match_is_returned_for_hiding() {
    let apps = [app(0, Some(100)), app(1, None)];
    let scope = |_: i32| Some("org.example.Other".to_string());
    let (m, unmatched) = match_windows(
        &[win(1, 100, "a"), win(2, 555, "org.gnome.TextEditor")],
        &apps,
        &scope,
    );
    assert_eq!(m, vec![Match { window: 1, app: 0 }]);
    assert_eq!(unmatched, vec![2]);
}

#[test]
fn two_apps_for_one_pid_is_ambiguous_and_hides_both() {
    let apps = [app(0, Some(100)), app(1, Some(100))];
    let (m, unmatched) = match_windows(&[win(1, 100, "x"), win(2, 100, "y")], &apps, &no_scope);
    assert!(m.is_empty());
    assert_eq!(unmatched, vec![1, 2]);
}

#[test]
fn two_apps_with_one_scope_id_is_ambiguous_too() {
    let apps = [app(0, Some(10)), app(1, Some(11))];
    let scope = |_: i32| Some("org.gnome.TextEditor".to_string());
    let (m, unmatched) = match_windows(&[win(1, 999, "org.gnome.TextEditor")], &apps, &scope);
    assert!(m.is_empty());
    assert_eq!(unmatched, vec![1]);
}

#[test]
fn snap_window_matches_by_scope_name() {
    let line = format!(
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/snap.firefox.firefox-{UUID}.scope"
    );
    let name = scope_app_id(&line).expect("a snap scope");
    assert_eq!(name, "firefox");
    let apps = [app(0, Some(50)), app(1, Some(60))];
    let scope = |pid: i32| (pid == 60).then(|| name.clone());
    for app_id in ["firefox", "firefox_firefox"] {
        let (m, unmatched) = match_windows(&[win(9, 1, app_id)], &apps, &scope);
        assert_eq!(
            m,
            vec![Match { window: 9, app: 1 }],
            "window app id {app_id}"
        );
        assert!(unmatched.is_empty());
    }
    let (m, unmatched) = match_windows(&[win(9, 1, "chromium_chromium")], &apps, &scope);
    assert!(m.is_empty());
    assert_eq!(unmatched, vec![9]);
}

#[test]
fn listed_window_carries_the_compositor_fields() {
    let l = to_listed(&win(42, 77, "org.gnome.Nautilus"), "/usr/bin/nautilus");
    assert_eq!((l.pid, l.number, l.layer), (77, 42, 3));
    assert_eq!(
        l.bounds,
        Rect {
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0
        }
    );
    assert_eq!(
        (l.bundle.as_str(), l.exe.as_str(), l.alpha),
        ("org.gnome.Nautilus", "/usr/bin/nautilus", 1.0)
    );
}

/// The vectors in tests/fixtures/scope-ids.json: pikko-labwc names a
/// window's app by the same rule in C (patch 0012's plutos-agent.c, which
/// t_pap_protocol.sh runs over this same file through the test-hook
/// build), so the two can't drift. This is the Rust half.
#[test]
fn scope_vectors_agree_in_rust_and_c() {
    let doc: serde_json::Value = serde_json::from_str(include_str!("fixtures/scope-ids.json"))
        .expect("the vector file is JSON");
    let vectors = doc["vectors"].as_array().expect("a vectors array");
    assert!(vectors.len() >= 40, "only {} vectors", vectors.len());
    for v in vectors {
        let cgroup = v["cgroup"].as_str().expect("cgroup is a string");
        let want = match &v["id"] {
            serde_json::Value::Null => None,
            serde_json::Value::String(s) => Some(s.as_str()),
            other => panic!("id is a string or null, not {other}"),
        };
        assert_eq!(
            scope_app_id(cgroup).as_deref(),
            want,
            "{}: {cgroup:?}",
            v["why"]
        );
    }
}

/// A Flatpak app's scope gives its app id and a Snap's gives the snap's
/// name: the identities the compositor's rights table is keyed by.
#[test]
fn flatpak_and_snap_scopes_give_their_ids() {
    let at =
        |leaf: &str| format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{leaf}\n");
    assert_eq!(
        scope_app_id(&at("app-flatpak-org.pikkoos.PapFlat-4242.scope")).as_deref(),
        Some("org.pikkoos.PapFlat")
    );
    assert_eq!(
        scope_app_id(&at(&format!("snap.papsnap.papsnap-{UUID}.scope"))).as_deref(),
        Some("papsnap")
    );
}

/// An app the dock starts runs in `app-pikko-<id>@<rand>.service`
/// (pikko-shell-core's `app_unit_name`), or, when only GIO could start it,
/// in `app-pikko-<id>-<8 decimal digits>.scope`: either names the app by
/// its desktop id, as the compositor's rights table is keyed.
#[test]
fn a_dock_launched_app_gets_its_id() {
    let at =
        |leaf: &str| format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{leaf}\n");
    let service = at("app-pikko-org.pikkoos.Notes@0a1b2c3d.service");
    assert_eq!(scope_app_id(&service).as_deref(), Some("org.pikkoos.Notes"));
    assert_eq!(
        scope_app_id(&at("app-pikko-org.pikkoos.Notes-01234567.scope")).as_deref(),
        Some("org.pikkoos.Notes")
    );
    assert_eq!(
        scope_app_id(&at("app-pikko-my\\x2dapp\\x40x@00000001.service")).as_deref(),
        Some("my-app@x")
    );
    // The unit names an older shell gave name nothing, as before.
    assert_eq!(
        scope_app_id(&at("app-pikko-org.pikkoos.Notes-0a1b2c3d.service")),
        None
    );
    assert_eq!(
        scope_app_id(&at("app-pikko-org.pikkoos.Notes-0a1b2c3d.scope")),
        None
    );

    // The window's process isn't the AT-SPI app's (a proxy): the app's
    // scope id pairs them, as for a Flatpak app.
    let id = scope_app_id(&service).unwrap();
    let apps = [app(0, Some(300)), app(1, Some(400))];
    let scope = |pid: i32| (pid == 400).then(|| id.clone());
    let (m, unmatched) = match_windows(&[win(5, 999, "org.pikkoos.Notes")], &apps, &scope);
    assert_eq!(m, vec![Match { window: 5, app: 1 }]);
    assert!(unmatched.is_empty());
    // A process id match still comes first, and an id two apps share
    // still matches nothing (R15).
    let (m, _) = match_windows(&[win(6, 300, "org.pikkoos.Notes")], &apps, &scope);
    assert_eq!(m, vec![Match { window: 6, app: 0 }]);
    let both = |_: i32| Some(id.clone());
    let (m, unmatched) = match_windows(&[win(7, 999, "org.pikkoos.Notes")], &apps, &both);
    assert!(m.is_empty());
    assert_eq!(unmatched, vec![7]);
}
