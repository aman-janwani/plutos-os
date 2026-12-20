//! `pap` mode (Task 44c): the host waits for the helper's socket without
//! using the CPU, passes only checked messages both ways, tells the browser
//! to stop when the helper goes, and ends with the browser.
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn native(w: &mut impl Write, v: &Value) {
    let b = serde_json::to_vec(v).unwrap();
    w.write_all(&(b.len() as u32).to_ne_bytes()).unwrap();
    w.write_all(&b).unwrap();
    w.flush().unwrap();
}

/// The host's messages to the browser, read on a thread of their own.
fn from_host(mut out: ChildStdout) -> mpsc::Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let mut len = [0u8; 4];
            if out.read_exact(&mut len).is_err() {
                return;
            }
            let mut b = vec![0u8; u32::from_ne_bytes(len) as usize];
            if out.read_exact(&mut b).is_err() {
                return;
            }
            if tx.send(serde_json::from_slice(&b).unwrap()).is_err() {
                return;
            }
        }
    });
    rx
}

/// CPU ticks and voluntary context switches of every thread of `pid`.
fn usage(pid: u32) -> (u64, u64) {
    let mut ticks = 0;
    let mut switches = 0;
    for t in std::fs::read_dir(format!("/proc/{pid}/task")).unwrap() {
        let dir = t.unwrap().path();
        let stat = std::fs::read_to_string(dir.join("stat")).unwrap_or_default();
        let rest = &stat[stat.rfind(')').map_or(0, |i| i + 1)..];
        let f: Vec<&str> = rest.split_whitespace().collect();
        // utime and stime: fields 14 and 15 of stat, 12 and 13 after ')'.
        ticks += f.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        ticks += f.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
        for line in status.lines() {
            if let Some(n) = line.strip_prefix("voluntary_ctxt_switches:") {
                switches += n.trim().parse::<u64>().unwrap_or(0);
            }
        }
    }
    (ticks, switches)
}

fn runtime_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pap-host-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The host with the add-on's route on (`[pap] browser_addon = true`), as
/// these tests of the route want it.
fn start(runtime: &Path) -> (Child, ChildStdin, mpsc::Receiver<Value>) {
    start_route(runtime, true)
}

/// The host, with agentd's config file under `runtime` saying whether the
/// add-on's route is on (none at all when it is off: the default).
fn start_route(runtime: &Path, on: bool) -> (Child, ChildStdin, mpsc::Receiver<Value>) {
    let config = runtime.join("config");
    let _ = std::fs::remove_dir_all(&config);
    if on {
        std::fs::create_dir_all(config.join("pikko")).unwrap();
        std::fs::write(
            config.join("pikko/config.toml"),
            "[pap]\nbrowser_addon = true\n",
        )
        .unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_pikko-browser-host"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("XDG_CONFIG_HOME", &config)
        .env_remove("PIKKO_SOCKET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let out = from_host(child.stdout.take().unwrap());
    native(&mut input, &json!({"type": "pap"}));
    (child, input, out)
}

fn read_helper(s: &mut impl Read) -> Value {
    let mut len = [0u8; 4];
    s.read_exact(&mut len).unwrap();
    let mut b = vec![0u8; u32::from_le_bytes(len) as usize];
    s.read_exact(&mut b).unwrap();
    serde_json::from_slice(&b).unwrap()
}

fn write_helper(s: &mut impl Write, v: &Value) {
    let b = serde_json::to_vec(v).unwrap();
    s.write_all(&(b.len() as u32).to_le_bytes()).unwrap();
    s.write_all(&b).unwrap();
}

/// The host, settled for a moment, then idle for `secs`: at most one CPU
/// tick and three wake-ups over it, every thread together.
fn idle(child: &Child, secs: u64, what: &str) {
    std::thread::sleep(Duration::from_millis(300));
    let before = usage(child.id());
    std::thread::sleep(Duration::from_secs(secs));
    let after = usage(child.id());
    assert!(
        after.0 - before.0 <= 1,
        "CPU ticks {what}: {before:?} -> {after:?}"
    );
    assert!(
        after.1 - before.1 <= 3,
        "wake-ups {what}: {before:?} -> {after:?}"
    );
}

/// Where the helper's socket goes, its folder made as the helper makes it
/// (only this person's).
fn socket_folder(runtime: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let socket = runtime.join("pikko/pap/browser.sock");
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    for dir in [runtime.join("pikko"), runtime.join("pikko/pap")] {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    socket
}

#[test]
fn host_idle_uses_no_cpu() {
    let runtime = runtime_dir("idle");
    let (mut child, mut input, out) = start(&runtime);
    // Settled, nobody reading: the host must sleep, not look.
    idle(&child, 2, "while nobody reads");
    // Another program makes a file where the host watches: it looks once,
    // and sleeps again.
    std::fs::write(runtime.join("something-else"), b"x").unwrap();
    std::fs::write(runtime.join("something-more"), b"x").unwrap();
    idle(&child, 1, "after an unrelated file");

    // The helper starts reading: the host connects at once.
    let socket = socket_folder(&runtime);
    let listener = UnixListener::bind(&socket).unwrap();
    let began = Instant::now();
    let (mut helper, _) = listener.accept().unwrap();
    assert!(began.elapsed() < Duration::from_secs(2));
    helper
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    // Helper to browser: checked, passed on.
    let observe = json!({"type": "observe", "sites": ["https://mail.example.com"]});
    write_helper(&mut helper, &observe);
    assert_eq!(out.recv_timeout(Duration::from_secs(5)).unwrap(), observe);
    // Browser to helper: a message out of shape is dropped; a good one goes.
    native(
        &mut input,
        &json!({"type": "doc", "doc": 1, "window": 2, "url": "https://mail.example.com/", "front": true, "zoom": 1.0, "scale": 1.0, "site": "x"}),
    );
    let doc = json!({"type": "doc", "doc": 1, "window": 2, "url": "https://mail.example.com/", "front": true, "zoom": 1.0, "scale": 1.0});
    native(&mut input, &doc);
    assert_eq!(read_helper(&mut helper), doc);

    // The helper stops reading: the browser is told to stop.
    drop(helper);
    drop(listener);
    std::fs::remove_file(&socket).unwrap();
    assert_eq!(
        out.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"type": "stop"})
    );
    // And it waits again without using the CPU.
    idle(&child, 1, "after the helper went");
    std::fs::write(runtime.join("pikko/pap/unrelated"), b"x").unwrap();
    idle(&child, 1, "after another unrelated file");

    // The browser closes its port: the host ends.
    drop(input);
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < by, "the host didn't end with the browser");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&runtime);
}

#[test]
fn an_oversized_message_from_the_browser_ends_the_host() {
    let runtime = runtime_dir("big");
    let (mut child, mut input, _out) = start(&runtime);
    let too_long = (pap_page::browser::MAX_FROM_BROWSER_BYTES + 1) as u32;
    input.write_all(&too_long.to_ne_bytes()).unwrap();
    input.flush().unwrap();
    let by = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < by, "the host kept going");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_host_turned_away_waits_longer_each_time() {
    let runtime = runtime_dir("refused");
    let (child, _input, _out) = start(&runtime);
    let socket = socket_folder(&runtime);
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    // A helper that turns every host away at once.
    let began = Instant::now();
    let mut times = Vec::new();
    while began.elapsed() < Duration::from_millis(3200) {
        match listener.accept() {
            Ok((s, _)) => {
                times.push(began.elapsed());
                drop(s);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    // At once, then after 0.5 s, 1 s and 2 s more: never in a loop.
    assert!(
        (2..=4).contains(&times.len()),
        "connections in 3.2 s: {times:?}"
    );
    for w in times.windows(2) {
        assert!(w[1] - w[0] >= Duration::from_millis(400), "{times:?}");
    }
    idle(&child, 1, "while turned away");
}

#[test]
fn a_socket_others_may_use_is_never_connected_to() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = runtime_dir("open");
    let (_child, _input, _out) = start(&runtime);
    let socket = socket_folder(&runtime);
    std::fs::set_permissions(
        socket.parent().unwrap(),
        std::fs::Permissions::from_mode(0o777),
    )
    .unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        listener.accept().is_err(),
        "connected to a socket others may use"
    );
}

/// ADR-0043: with the add-on's route off (the default: no config file, or
/// no `browser_addon = true`), the host never connects, even to a socket
/// that is there, and stays idle; turned on, it connects once the helper
/// opens its socket again.
#[test]
fn with_the_route_off_the_host_never_connects() {
    let runtime = runtime_dir("route-off");
    let (child, _input, _out) = start_route(&runtime, false);
    let socket = socket_folder(&runtime);
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert!(listener.accept().is_err(), "connected with the route off");
    idle(&child, 1, "with the route off");
    // A config that says anything but true is off too.
    let config = runtime.join("config/pikko");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.toml"),
        "[pap]\nbrowser_addon = \"yes\"\n",
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert!(
        listener.accept().is_err(),
        "connected with an unclear setting"
    );
    // Turned on, and the helper opens its socket again: connected.
    std::fs::write(config.join("config.toml"), "[pap]\nbrowser_addon = true\n").unwrap();
    drop(listener);
    std::fs::remove_file(&socket).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        if listener.accept().is_ok() {
            break;
        }
        assert!(Instant::now() < by, "never connected with the route on");
        std::thread::sleep(Duration::from_millis(20));
    }
}
