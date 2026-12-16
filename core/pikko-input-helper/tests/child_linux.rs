//! The Linux helper binary, started the way agentd starts it: a child with
//! its end of a socket pair as fd 3. Nothing here needs a Wayland display:
//! the helper is pointed at a socket path that does not exist.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use pikko_agent::computer::{ChildLauncher, Launch};

const HELPER: &str = env!("CARGO_BIN_EXE_pikko-input-helper");
const NEED_SESSION: &str = "I need the Plutos desktop session.";

/// A fresh empty HOME so a developer's own never-show file never leaks in.
fn scratch_home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikko-helper-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn helper_cmd(home: &Path, display: Option<&str>) -> Command {
    let mut cmd = Command::new(HELPER);
    cmd.env_clear()
        .env("HOME", home)
        .env("XDG_SESSION_TYPE", "wayland");
    if let Some(d) = display {
        cmd.env("WAYLAND_DISPLAY", d);
    }
    cmd
}

fn wait_for_exit(
    child: &mut std::process::Child,
    within: Duration,
) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    while start.elapsed() < within {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Launches the helper like agentd, with the trusted display and session set
/// through this test process's environment (the launcher passes it on).
fn launch_with_env(
    home: &Path,
    display: &str,
) -> (std::os::unix::net::UnixStream, std::process::Child) {
    // SAFETY: only this file's tests that call this set these; they set the
    // same values, so concurrent test threads never see a conflicting one.
    unsafe {
        std::env::set_var("HOME", home);
        std::env::set_var("XDG_SESSION_TYPE", "wayland");
        std::env::set_var("WAYLAND_DISPLAY", display);
    }
    let (ours, child) = ChildLauncher::new(HELPER).launch().unwrap();
    (ours, child.expect("a real child"))
}

/// The frames' fd must be a socket of its own: without one, no helper.
#[test]
fn a_wrong_pap_fd_is_refused() {
    let home = scratch_home("papfd");
    for fd in ["3", "77", "x"] {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let mut cmd = helper_cmd(&home, Some("/nonexistent/pikko-wl/wayland-0"));
        let (_ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let raw = theirs.as_raw_fd();
        // SAFETY: between fork and exec only dup2 and fcntl, which are
        // async-signal-safe, on a socket this test owns.
        unsafe {
            cmd.pre_exec(move || {
                let ok = if raw == 3 {
                    libc::fcntl(3, libc::F_SETFD, 0) != -1
                } else {
                    libc::dup2(raw, 3) != -1
                };
                if ok {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        let out = cmd.args(["--fd", "3", "--pap-fd", fd]).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{fd}: {}", text(&out));
    }
}

/// agentd's way since Task 22: both pairs, and the line works as before.
#[test]
fn helper_with_fd4_answers_over_fd3() {
    let home = scratch_home("fd4");
    let (_ours, mut first) = launch_with_env(&home, "/nonexistent/pikko-wl/wayland-0");
    let _ = first.kill();
    let l = ChildLauncher::new(HELPER)
        .with_pap_fd(true)
        .launch_pap()
        .unwrap();
    let (mut line, mut child) = (l.line, l.child.expect("a real child"));
    assert!(l.pap.is_some());
    line.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    line.write_all(b"{\"id\":7,\"op\":\"pap_end\"}\n").unwrap();
    let mut answer = String::new();
    BufReader::new(line.try_clone().unwrap())
        .read_line(&mut answer)
        .unwrap();
    assert!(
        answer.contains("\"id\":7") && answer.contains("done"),
        "{answer}"
    );
    drop(line);
    assert!(wait_for_exit(&mut child, Duration::from_secs(5)).is_some());
}

#[test]
fn helper_starts_on_linux_and_answers_over_fd3() {
    let home = scratch_home("fd3");
    let (mut ours, mut child) = launch_with_env(&home, "/nonexistent/pikko-wl/wayland-0");
    ours.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    ours.write_all(b"{\"id\":7,\"op\":\"screens\"}\n").unwrap();
    let mut answer = String::new();
    BufReader::new(ours.try_clone().unwrap())
        .read_line(&mut answer)
        .unwrap();
    assert_eq!(
        answer,
        "{\"id\":7,\"kind\":\"error\",\"value\":{\"error\":\"unreachable\"}}\n"
    );

    // Events come from the shell (Task 22); with no shell on the bus the
    // helper says so in plain words.
    ours.write_all(b"{\"id\":8,\"op\":\"events\"}\n").unwrap();
    let mut answer = String::new();
    BufReader::new(ours.try_clone().unwrap())
        .read_line(&mut answer)
        .unwrap();
    assert!(
        answer.contains("I can't reach the Plutos desktop's guard, so I stopped."),
        "{answer}"
    );

    drop(ours);
    if wait_for_exit(&mut child, Duration::from_secs(5)).is_none() {
        let _ = child.kill();
        panic!("helper did not exit");
    }
}

#[test]
fn helper_exits_when_the_pair_closes() {
    let home = scratch_home("close");
    let (ours, mut child) = launch_with_env(&home, "/nonexistent/pikko-wl/wayland-0");
    drop(ours);
    let status = wait_for_exit(&mut child, Duration::from_secs(5));
    if status.is_none() {
        let _ = child.kill();
    }
    assert!(
        status.is_some_and(|s| s.success()),
        "exits cleanly once agentd's end closes: {status:?}"
    );
}

#[test]
fn broken_never_show_file_stops_the_helper() {
    let home = scratch_home("broken");
    std::fs::create_dir_all(home.join(".config/pikko")).unwrap();
    std::fs::write(home.join(".config/pikko/never-show.toml"), "bundle_ids = 3").unwrap();
    let out = helper_cmd(&home, Some("/nonexistent/wayland-0"))
        .args(["--fd", "3"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("never-show.toml"), "{}", text(&out));
}

#[test]
fn selftest_without_display_says_why_in_plain_words() {
    let home = scratch_home("nodisplay");
    let out = helper_cmd(&home, None).arg("--selftest").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains(NEED_SESSION), "{}", text(&out));

    // A session that is not Wayland says the same.
    let out = helper_cmd(&home, Some("/nonexistent/wayland-0"))
        .env("XDG_SESSION_TYPE", "x11")
        .arg("--selftest")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out).contains(NEED_SESSION), "{}", text(&out));
}

#[test]
fn selftest_reports_an_unreachable_display_as_a_problem() {
    let home = scratch_home("unreachable");
    let out = helper_cmd(&home, Some("/nonexistent/wayland-0"))
        .arg("--selftest")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("permissions:") && !text(&out).contains("permissions: ok"),
        "{}",
        text(&out)
    );
}

#[test]
fn relative_display_name_is_refused() {
    let home = scratch_home("relative");
    // A bare name would be the apps' socket (or nothing): refused for both modes.
    for args in [vec!["--selftest"], vec!["--fd", "3"]] {
        let out = helper_cmd(&home, Some("wayland-0"))
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", text(&out));
        assert!(
            text(&out).contains(NEED_SESSION),
            "{args:?}: {}",
            text(&out)
        );
    }
}

#[test]
fn drive_prints_one_json_line_per_request() {
    let home = scratch_home("drive");
    let helper = Path::new(HELPER);
    let drive = helper.parent().unwrap().join("examples/drive");
    if !drive.exists() {
        // `cargo test --test child_linux` does not build examples.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let built = Command::new(cargo)
            .args(["build", "--example", "drive", "--manifest-path"])
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
            .status()
            .unwrap();
        assert!(built.success(), "building the drive example");
    }
    let out = Command::new(&drive)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_SESSION_TYPE", "wayland")
        .env("WAYLAND_DISPLAY", "/nonexistent/wayland-0")
        .env("PIKKO_INPUT_HELPER", helper)
        .args([r#"{"op":"screens"}"#, r#"{"op":"events"}"#])
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", drive.display()));
    assert!(out.status.success(), "{}", text(&out));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    for line in &lines {
        let v: serde_json::Value = serde_json::from_str(line).expect(line);
        assert_eq!(v["kind"], "error", "{line}");
    }
    assert!(lines[0].contains("unreachable"), "{}", lines[0]);
    assert!(
        lines[1].contains("I can't reach the Plutos desktop's guard, so I stopped."),
        "{}",
        lines[1]
    );
}
