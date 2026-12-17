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
    let guard = Guard(launch(socket, extra, env));
    let end = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(socket).is_err() {
        assert!(Instant::now() < end, "agentd did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    guard
}

fn launch(socket: &Path, extra: &[&str], env: &[(&str, &Path)]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_agentd"))
        .arg("--socket")
        .arg(socket)
        .arg("--fake-system")
        .args(extra)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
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

/// Like a Keychain dialog nobody answers: the look for the key never comes
/// back. Debug builds only, as the pretend store's delay is.
#[cfg(debug_assertions)]
#[test]
fn with_app_exits_even_when_the_key_store_never_answers() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let env = [
        ("PIKKO_TEST_KEY_DELAY_MS", Path::new("600000")),
        ("PIKKO_APP_GONE_MS", Path::new("4000")),
    ];
    let mut d = start(&socket, &["--with-app"], &env);
    let state = ask(&socket, &json!({"type": "app", "op": "state"}));
    assert_eq!(state["data"]["cloud_key"], false, "{state}");

    drop(d.0.stdin.take());
    // Until it has ended, no second agentd starts beside it.
    let mut second = Guard(launch(&socket, &[], &[]));
    let refused = exit_within(&mut second.0, Duration::from_secs(3));
    assert_eq!(refused.and_then(|s| s.code()), Some(1), "two agentds");
    assert_eq!(d.0.try_wait().unwrap(), None, "the first had already gone");

    let status = exit_within(&mut d.0, Duration::from_secs(10)).expect("agentd stayed behind");
    assert_eq!(status.code(), Some(0), "{status}");
    assert!(!socket.exists(), "the socket is cleaned up");
}

/// Being told to stop waits for blocking work, however long it takes, and
/// keeps the socket until then.
#[cfg(debug_assertions)]
#[test]
fn told_to_stop_it_still_waits_for_blocking_work() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let env = [
        ("PIKKO_TEST_KEY_DELAY_MS", Path::new("3000")),
        ("PIKKO_APP_GONE_MS", Path::new("1")),
    ];
    let mut d = start(&socket, &["--with-app"], &env);
    let asked = Instant::now();
    ask(&socket, &json!({"type": "app", "op": "state"}));
    let pid = libc::pid_t::try_from(d.0.id()).unwrap();
    // SAFETY: the child is ours and hasn't been waited for.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    assert_eq!(exit_within(&mut d.0, Duration::from_millis(1000)), None);
    assert!(socket.exists(), "a second agentd could start");
    let status = exit_within(&mut d.0, Duration::from_secs(10)).expect("agentd stayed");
    assert!(
        asked.elapsed() >= Duration::from_secs(3),
        "work was cut off"
    );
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
    // agentd listens before its pretend home is there; an answer means it is.
    ask(&socket, &json!({"type": "status"}));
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

fn wait_for_text(file: &Path, words: &str, within: Duration) -> String {
    let end = Instant::now() + within;
    loop {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        if text.contains(words) {
            return text;
        }
        assert!(
            Instant::now() < end,
            "{words:?} never reached the log: {text:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `--log`: what agentd says goes to the file, which agentd keeps to 1 MB
/// itself, an old big one too.
#[test]
fn with_a_log_what_agentd_says_goes_to_a_file_of_at_most_1_mb() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    let log = dir.path().join("logs/agentd.log");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "an old line\n".repeat(200_000)).unwrap();
    // A damaged folder file makes agentd say so.
    std::fs::write(dir.path().join("app.json"), "{not json").unwrap();
    let log_arg = log.to_str().unwrap();
    let _d = start(&socket, &["--with-app", "--log", log_arg], &[]);
    ask(&socket, &json!({"type": "app", "op": "state"}));
    let text = wait_for_text(
        &log,
        "I couldn't read which folders the app may use",
        Duration::from_secs(5),
    );
    assert!(text.len() <= 1024 * 1024, "{}", text.len());
    assert!(text.starts_with("an old line\n"), "{:?}", &text[..20]);
}

/// The last words before agentd ends reach the log.
#[test]
fn with_a_log_the_words_before_exit_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentd.sock");
    std::fs::write(&socket, "not a socket").unwrap();
    let log = dir.path().join("agentd.log");
    let mut child = launch(&socket, &["--log", log.to_str().unwrap()], &[]);
    let status = exit_within(&mut child, Duration::from_secs(10)).expect("agentd stayed");
    assert_eq!(status.code(), Some(1), "{status}");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("I couldn't start listening"), "{text:?}");
}
