//! The app's own agentd: started, watched and stopped. Every test works in
//! a folder of its own (`Paths::dev`), never on the person's socket, Keychain
//! item, Homebrew service or ~/Library folders.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use pikko_ipc::{AppReply, AppRequest, Request, Response, StatusInfo};
use plutos_mac::client::AgentClient;
use plutos_mac::paths::Paths;
use plutos_mac::peer::program_of;
use plutos_mac::supervisor::{
    AgentHealth, RETRY_WAITS, STOP_WAIT, Supervisor, Trouble, Who, end_leftover, who_answers,
};
use tokio::sync::watch;

/// The real agentd from `core`, built once for these tests.
fn real_agentd() -> &'static Path {
    static AGENTD: OnceLock<PathBuf> = OnceLock::new();
    AGENTD.get_or_init(|| {
        if let Some(p) = std::env::var_os("PLUTOS_TEST_AGENTD") {
            return PathBuf::from(p);
        }
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core");
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "-p",
                "agentd",
                "--bin",
                "agentd",
                "--manifest-path",
            ])
            .arg(core.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(core.join("target"))
            .status()
            .expect("cargo runs");
        assert!(status.success(), "agentd builds");
        core.join("target/debug/agentd").canonicalize().unwrap()
    })
}

/// A folder of its own, with `bin/agentd` the given shell script.
struct Rig {
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        // Short, so the socket path fits.
        let dir = tempfile::Builder::new().prefix("pm").tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        Rig { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn paths(&self) -> Paths {
        let mut paths = Paths::dev(self.path());
        paths.bundle_bin = self.path().join("bin");
        paths
    }

    fn agentd(&self, body: &str) {
        self.script("bin/agentd", body);
    }

    fn script(&self, name: &str, body: &str) {
        let file = self.path().join(name);
        let tmp = file.with_extension("new");
        std::fs::write(&tmp, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Replaced in one step, so a start never sees half a script.
        std::fs::rename(&tmp, &file).unwrap();
    }

    /// `bin/agentd` that is the real agentd on a pretend system.
    fn real(&self) {
        self.agentd(&format!(
            "exec '{}' --fake-system \"$@\"",
            real_agentd().display()
        ));
    }

    fn starts(&self) -> usize {
        std::fs::read_to_string(self.path().join("starts"))
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    /// A line for scripts that counts each start.
    fn count_start(&self) -> String {
        format!("echo start >> '{}'", self.path().join("starts").display())
    }
}

fn wait_for(
    rx: &watch::Receiver<AgentHealth>,
    within: Duration,
    want: impl Fn(&AgentHealth) -> bool,
) -> AgentHealth {
    let end = Instant::now() + within;
    loop {
        let now = rx.borrow().clone();
        if want(&now) {
            return now;
        }
        assert!(Instant::now() < end, "still {now:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

#[test]
fn starts_agentd_and_becomes_ready() {
    let rig = Rig::new();
    rig.real();
    let paths = rig.paths();
    let socket = paths.socket.clone();
    let (sup, rx) = Supervisor::start(paths);
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);

    // Ready means it answers, the app's messages too.
    let client = AgentClient::new(&socket);
    let status = block_on(client.request(Request::Status)).unwrap();
    let Response::Status(info) = status else {
        panic!("{status:?}")
    };
    assert!(info.features.iter().any(|f| f == "app"), "{info:?}");
    let mut replies = Vec::new();
    block_on(client.run(AppRequest::State, |r| replies.push(r))).unwrap();
    assert!(matches!(replies[..], [AppReply::State(_)]), "{replies:?}");

    sup.shutdown();
    assert!(!socket.exists(), "agentd ended and removed its socket");
}

#[test]
fn three_failed_starts_are_trouble() {
    let rig = Rig::new();
    rig.agentd(&format!("{}\nexit 1", rig.count_start()));
    let started = Instant::now();
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(20), |h| {
        *h == AgentHealth::Trouble(Trouble::WontStart)
    });
    let took = started.elapsed();
    // The first start, then one after each wait: 0.2 s, 1 s and 3 s.
    assert_eq!(rig.starts(), 1 + RETRY_WAITS.len());
    assert_eq!(
        RETRY_WAITS,
        [
            Duration::from_millis(200),
            Duration::from_secs(1),
            Duration::from_secs(3)
        ]
    );
    let waited: Duration = RETRY_WAITS.iter().sum();
    assert!(took >= waited, "{took:?}");
    assert!(took < waited + Duration::from_secs(5), "{took:?}");

    // And then it rests: no more starts until asked.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(rig.starts(), 1 + RETRY_WAITS.len());
    sup.shutdown();
}

#[test]
fn try_again_starts_over() {
    let rig = Rig::new();
    rig.agentd(&format!("{}\nexit 1", rig.count_start()));
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(20), |h| {
        *h == AgentHealth::Trouble(Trouble::WontStart)
    });
    rig.real();
    sup.try_again();
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    sup.shutdown();
}

#[test]
fn a_restart_exit_is_not_a_failure() {
    let rig = Rig::new();
    // Five restarts in a row, more than the failures allowed, then agentd.
    rig.agentd(&format!(
        "{}\n[ \"$(wc -l < '{}')\" -le 5 ] && exit 75\nexec '{}' --fake-system \"$@\"",
        rig.count_start(),
        rig.path().join("starts").display(),
        real_agentd().display()
    ));
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    assert_eq!(rig.starts(), 6);
    sup.shutdown();
}

#[test]
fn the_deciding_function_knows_who_answers() {
    let own = Path::new("/Applications/Plutos.app/Contents/MacOS/agentd");
    assert_eq!(
        who_answers(
            Some(Path::new("/opt/homebrew/Cellar/pikko/0.4.0/bin/agentd")),
            own
        ),
        Who::Homebrew {
            brew: PathBuf::from("/opt/homebrew/bin/brew")
        }
    );
    assert_eq!(
        who_answers(
            Some(Path::new("/usr/local/Cellar/pikko/0.3.1/bin/agentd")),
            own
        ),
        Who::Homebrew {
            brew: PathBuf::from("/usr/local/bin/brew")
        }
    );
    assert_eq!(who_answers(Some(own), own), Who::OwnLeftover);
    assert_eq!(
        who_answers(Some(Path::new("/usr/local/bin/agentd")), own),
        Who::Another
    );
    assert_eq!(who_answers(None, own), Who::Another);
}

#[test]
fn a_homebrew_agentd_is_left_alone() {
    let rig = Rig::new();
    rig.agentd(&format!(
        "touch '{}'\nexec '{}' --fake-system \"$@\"",
        rig.path().join("started").display(),
        real_agentd().display()
    ));
    // A pretend Homebrew: `brew` notes what it was asked.
    std::fs::create_dir_all(rig.path().join("Cellar/pikko/0.4.0/bin")).unwrap();
    rig.script(
        "bin/brew",
        &format!("echo \"$@\" > '{}'", rig.path().join("brew-args").display()),
    );
    let paths = rig.paths();
    // Something listens, and says it is Homebrew's agentd.
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let homebrew = rig.path().join("Cellar/pikko/0.4.0/bin/agentd");
    let (sup, rx) = Supervisor::start_seeing(paths, move |_| Some(homebrew.clone()));
    let got = wait_for(&rx, Duration::from_secs(10), |h| {
        matches!(h, AgentHealth::Trouble(_))
    });
    assert_eq!(
        got,
        AgentHealth::Trouble(Trouble::Homebrew {
            brew: rig.path().join("bin/brew")
        })
    );
    std::thread::sleep(Duration::from_secs(3));
    assert!(!rig.path().join("started").exists(), "no child was started");
    assert!(!rig.path().join("brew-args").exists(), "brew wasn't run");

    // "Stop it": brew is asked, and once that agentd is gone ours starts.
    sup.stop_homebrew();
    let args = rig.path().join("brew-args");
    let end = Instant::now() + Duration::from_secs(10);
    while !args.exists() {
        assert!(Instant::now() < end, "brew was never run");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        std::fs::read_to_string(&args).unwrap(),
        "services stop pikko\n"
    );
    drop(listener);
    std::fs::remove_file(&rig.paths().socket).unwrap();
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    assert!(rig.path().join("started").exists());
    sup.shutdown();
}

#[test]
fn a_leftover_of_our_own_is_ended() {
    // A process that isn't our child, as a leftover agentd wouldn't be.
    let out = Command::new("/bin/sh")
        .args(["-c", "/bin/sleep 60 >/dev/null 2>&1 & echo $!"])
        .output()
        .unwrap();
    let pid: i32 = String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    assert!(alive(pid));
    // Until the shell's copy has become `sleep`.
    let end = Instant::now() + Duration::from_secs(5);
    while program_of(pid).as_deref() != Some(Path::new("/bin/sleep")) {
        assert!(Instant::now() < end, "{:?}", program_of(pid));
        std::thread::sleep(Duration::from_millis(10));
    }

    // Not ours: left alone.
    assert!(!end_leftover(pid, Path::new("/bin/cat")));
    assert!(alive(pid));

    let started = Instant::now();
    assert!(end_leftover(pid, Path::new("/bin/sleep")));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!alive(pid));
}

/// Plays agentd for the test below when started with `PLUTOS_FAKE_AGENTD`
/// set: answers `Status`, and once its stdin closes takes 1.5 s to finish
/// "the current file" before it exits. Otherwise it does nothing.
#[test]
fn fake_agentd_role() {
    let Some(dir) = std::env::var_os("PLUTOS_FAKE_AGENTD").map(PathBuf::from) else {
        return;
    };
    use std::io::{BufRead, BufReader, Write};
    let socket = dir.join("agentd.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut write = stream.try_clone().unwrap();
                for line in BufReader::new(stream).lines() {
                    if line.is_err() {
                        return;
                    }
                    let status = Response::Status(StatusInfo {
                        protocol: pikko_ipc::PROTOCOL_VERSION,
                        version: "0.4.0".into(),
                        device_only: true,
                        cloud_configured: false,
                        safe_mode: None,
                        locked: false,
                        cloud_in_use: false,
                        features: vec!["app".into()],
                        cap_usd_per_month: None,
                    });
                    let mut out = serde_json::to_string(&status).unwrap();
                    out.push('\n');
                    let _ = write.write_all(out.as_bytes());
                }
            });
        }
    });
    let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
    std::fs::write(dir.join("stdin-closed"), "").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::write(dir.join("current-file"), "finished").unwrap();
    let _ = std::fs::remove_file(&socket);
    std::process::exit(0);
}

#[test]
fn shutdown_closes_the_pipe_and_waits_for_the_current_file() {
    // agentd may take 10 s for requests and 2 s more for blocking calls.
    assert!(STOP_WAIT >= Duration::from_secs(15));
    let rig = Rig::new();
    rig.agentd(&format!(
        "PLUTOS_FAKE_AGENTD='{}' exec '{}' fake_agentd_role --exact --nocapture --test-threads=1",
        rig.path().display(),
        std::env::current_exe().unwrap().display()
    ));
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(20), |h| *h == AgentHealth::Ready);
    assert!(!rig.path().join("stdin-closed").exists());

    let started = Instant::now();
    sup.shutdown();
    let took = started.elapsed();
    assert!(
        rig.path().join("stdin-closed").exists(),
        "the pipe was closed"
    );
    assert_eq!(
        std::fs::read_to_string(rig.path().join("current-file")).unwrap(),
        "finished",
        "shutdown came back before agentd had finished"
    );
    assert!(took >= Duration::from_millis(1400), "{took:?}");
    assert!(took < STOP_WAIT, "{took:?}");
}

#[test]
fn the_log_keeps_no_more_than_1_mb() {
    let rig = Rig::new();
    let paths = rig.paths();
    let log = paths.log.clone();
    // An old log that has grown too big, and a start that writes 3 MB more.
    std::fs::write(&log, "an old line\n".repeat(200_000)).unwrap();
    rig.agentd(&format!(
        "yes 'a line agentd wrote' | head -c 3000000 >&2\nexec '{}' --fake-system \"$@\"",
        real_agentd().display()
    ));
    let (sup, rx) = Supervisor::start(paths);
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let len = std::fs::metadata(&log).unwrap().len();
        if len <= 1024 * 1024 {
            break;
        }
        assert!(Instant::now() < end, "the log is still {len} bytes");
        std::thread::sleep(Duration::from_millis(50));
    }
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("a line agentd wrote\n"),
        "agentd's output is in the log"
    );
    assert!(
        text.starts_with("a line agentd wrote\n") || text.starts_with("an old line\n"),
        "trimmed at a line: {:?}",
        &text[..40]
    );
    sup.shutdown();

    // The app's own log is in ~/Library/Logs/Plutos (only the path is looked at).
    assert!(
        Paths::real()
            .log
            .ends_with("Library/Logs/Plutos/agentd.log")
    );
}
