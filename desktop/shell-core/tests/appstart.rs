//! Task 31: the dock's apps start as transient services of their own, so
//! a process an app forks at once is never left in the shell's cgroup
//! (the scope used to be made after the app had started).

use pikko_shell_core::appstart::{AppFile, app_env, app_exec_argv, app_unit_name};

fn words(s: &[&str]) -> Vec<String> {
    s.iter().map(|w| (*w).to_owned()).collect()
}

fn file(path: &str) -> AppFile {
    AppFile {
        path: path.to_owned(),
        uri: format!("file://{path}"),
    }
}

/// systemd's `app-LAUNCHER-ID@RANDOM.service`: the compositor and the
/// helper read ID back from the unit's cgroup (the vectors in
/// core/pikko-input-helper/tests/fixtures/scope-ids.json have these names).
#[test]
fn the_unit_is_an_app_service_whose_name_gives_the_desktop_id() {
    assert_eq!(
        app_unit_name("org.gnome.TextEditor.desktop", 0xabc),
        "app-pikko-org.gnome.TextEditor@00000abc.service"
    );
    assert_eq!(
        app_unit_name("org.pikkoos.Notes.desktop", 0x0a1b_2c3d),
        "app-pikko-org.pikkoos.Notes@0a1b2c3d.service"
    );
    assert_eq!(
        app_unit_name("notes.desktop", 0x1a2b_3c4d),
        "app-pikko-notes@1a2b3c4d.service"
    );
    // "-" and "@" separate the parts, so they are escaped; so is anything odd.
    assert_eq!(
        app_unit_name("my app-1.desktop", 1),
        "app-pikko-my\\x20app\\x2d1@00000001.service"
    );
    assert_eq!(
        app_unit_name("my-app@x.desktop", 1),
        "app-pikko-my\\x2dapp\\x40x@00000001.service"
    );
}

#[test]
fn field_codes_without_files_go() {
    for code in [
        "%f", "%F", "%u", "%U", "%i", "%c", "%k", "%d", "%D", "%n", "%N", "%v", "%m",
    ] {
        assert_eq!(
            app_exec_argv(&words(&["gedit", code, "--new"]), &[]),
            Some(words(&["gedit", "--new"])),
            "{code}"
        );
    }
    assert_eq!(
        app_exec_argv(&words(&["printf", "100%%"]), &[]),
        Some(words(&["printf", "100%"]))
    );
}

#[test]
fn files_fill_their_field_codes() {
    let one = [file("/home/u/a b.txt")];
    assert_eq!(
        app_exec_argv(&words(&["gedit", "%f"]), &one),
        Some(words(&["gedit", "/home/u/a b.txt"]))
    );
    assert_eq!(
        app_exec_argv(&words(&["gedit", "%U"]), &one),
        Some(words(&["gedit", "file:///home/u/a b.txt"]))
    );
    let two = [file("/a"), file("/b")];
    assert_eq!(
        app_exec_argv(&words(&["x", "%F"]), &two),
        Some(words(&["x", "/a", "/b"]))
    );
    assert_eq!(
        app_exec_argv(&words(&["x", "%u"]), &two),
        Some(words(&["x", "file:///a"]))
    );
}

#[test]
fn what_is_not_understood_starts_nothing_this_way() {
    // A field code inside a word, an unknown one, files with nowhere to go,
    // or no program: None (the caller falls back to GIO).
    assert_eq!(
        app_exec_argv(&words(&["x", "--file=%f"]), &[file("/a")]),
        None
    );
    assert_eq!(app_exec_argv(&words(&["x", "%z"]), &[]), None);
    assert_eq!(app_exec_argv(&words(&["x"]), &[file("/a")]), None);
    assert_eq!(app_exec_argv(&words(&["%f"]), &[]), None);
    assert_eq!(app_exec_argv(&[], &[]), None);
    assert_eq!(app_exec_argv(&words(&[""]), &[]), None);
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn apps_get_the_shells_environment_on_the_apps_socket() {
    let base = env(&[
        ("HOME", "/home/u"),
        ("LANG", "ta_IN.UTF-8"),
        ("GTK_IM_MODULE", "ibus"),
        ("WAYLAND_DISPLAY", "/run/user/1000/pikko/trusted/wayland-0"),
        ("WAYLAND_SOCKET", "7"),
        ("PIKKO_TRUSTED_DIR", "/run/user/1000/pikko/trusted"),
        ("LABWC_PID", "42"),
        ("XDG_ACTIVATION_TOKEN", "old"),
        ("DESKTOP_STARTUP_ID", "old"),
        ("NOTIFY_SOCKET", "/run/user/1000/systemd/notify"),
        ("INVOCATION_ID", "abc"),
        ("JOURNAL_STREAM", "8:1"),
        ("MANAGERPID", "1"),
        ("SYSTEMD_EXEC_PID", "9"),
        ("LISTEN_FDS", "1"),
        ("MEMORY_PRESSURE_WATCH", "/sys/fs/cgroup/x/memory.pressure"),
        ("MEMORY_PRESSURE_WRITE", "c29tZQ=="),
        ("bad name", "x"),
        ("=x", "y"),
    ]);
    let got = app_env(&base, "wayland-1", Some("tok-1"));
    assert_eq!(
        got,
        env(&[
            ("HOME", "/home/u"),
            ("LANG", "ta_IN.UTF-8"),
            ("GTK_IM_MODULE", "ibus"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("XDG_ACTIVATION_TOKEN", "tok-1"),
            ("DESKTOP_STARTUP_ID", "tok-1"),
        ])
    );
    let got = app_env(&base[..1], "wayland-1", None);
    assert_eq!(
        got,
        env(&[("HOME", "/home/u"), ("WAYLAND_DISPLAY", "wayland-1")])
    );
}
