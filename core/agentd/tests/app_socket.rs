//! The Mac app's side of the real agentd: its messages over the socket, and
//! `--with-app`, which ends agentd with the app that started it.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use pikko_agent::app::Practice;
use serde_json::{Value, json};

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// agentd on a pretend system, listening and with a pipe as its stdin.
fn start(socket: &Path, extra: &[&str], env: &[(&str, &Path)]) -> Guard {
    let child = Command::new(env!("CARGO_BIN_EXE_agentd"))
        .arg("--socket")
        .arg(socket)
        .arg("--fake-system")
        .args(extra)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let guard = Guard(child);
    let end = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(socket).is_err() {
        assert!(Instant::now() < end, "agentd did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    guard
}

fn ask(socket: &Path, line: &Value) -> Value {
    let mut s = UnixStream::connect(socket).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply:?}"))
}

fn exit_within(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let end = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn app_state_over_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let _d = start(&socket, &[], &[]);
    let status = ask(&socket, &json!({"type": "status"}));
    let features = status["data"]["features"].as_array().unwrap();
    assert!(features.contains(&json!("app")), "{status}");

    let state = json!({"type": "app", "op": "state"});
    let first = ask(&socket, &state);
    assert_eq!(first["type"], "app", "{first}");
    assert_eq!(first["data"]["reply"], "state", "{first}");
    assert_eq!(first["data"]["folders"], Value::Null);
    let set = json!({"type": "app", "op": "set_folders", "folders": ["downloads"]});
    assert_eq!(
        ask(&socket, &set),
        json!({"type": "app", "data": {"reply": "ok"}})
    );
    let after = ask(&socket, &state);
    assert_eq!(after["data"]["folders"], json!(["downloads"]), "{after}");
    assert!(dir.path().join("app.json").is_file());
}

#[test]
fn with_app_exits_when_stdin_closes() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let mut d = start(&socket, &["--with-app"], &[]);
    // It stays while the app holds the pipe, whatever the app writes to it.
    d.0.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    assert_eq!(exit_within(&mut d.0, Duration::from_millis(500)), None);

    // An open connection, as the app's own, doesn't hold it back.
    let _open = UnixStream::connect(&socket).unwrap();
    drop(d.0.stdin.take());
    let status = exit_within(&mut d.0, Duration::from_secs(2)).expect("agentd stayed behind");
    assert_eq!(status.code(), Some(0), "{status}");
    assert!(!socket.exists(), "the socket is cleaned up");
}

#[test]
fn without_the_flag_a_closed_stdin_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let mut d = start(&socket, &[], &[]);
    drop(d.0.stdin.take());
    assert_eq!(exit_within(&mut d.0, Duration::from_secs(2)), None);
    assert_eq!(ask(&socket, &json!({"type": "status"}))["type"], "status");
}

#[test]
fn release_builds_ignore_the_practice_variables() {
    let set = |_: &str| Some("/practice".into());
    assert_ne!(Practice::read(true, &set), Practice::default());
    let release = Practice::read(false, &set);
    assert_eq!(release.files_home, None);
    assert_eq!(release.keychain_service, None);
}

#[cfg(debug_assertions)]
#[test]
fn a_practice_copy_saves_documents_in_the_practice_folder() {
    let dir = tempfile::tempdir().unwrap();
    let practice = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let _d = start(&socket, &[], &[("PIKKO_FILES_HOME", practice.path())]);
    let before = std::fs::read_dir(dir.path().join("fake-home/Documents"))
        .unwrap()
        .count();
    let made = ask(
        &socket,
        &json!({
            "type": "invoke",
            "tool": "docs.create",
            "args": {"kind": "doc", "prompt": "a note about my bakery"},
        }),
    );
    assert_eq!(made["type"], "done", "{made}");
    let saved = std::fs::read_dir(practice.path().join("Documents"))
        .unwrap()
        .count();
    assert_eq!(saved, 1, "{made}");
    let after = std::fs::read_dir(dir.path().join("fake-home/Documents"))
        .unwrap()
        .count();
    assert_eq!(after, before, "nothing in the usual home");
}
