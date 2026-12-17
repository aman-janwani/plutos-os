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
    AgentHealth, HOMEBREW_BREWS, Hooks, READY_LONG_ENOUGH, RESTARTS_PER_MINUTE, RETRY_WAITS,
    STOP_WAIT, Supervisor, Trouble, Who, end_leftover, who_answers,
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

    /// The line that makes this test program play agentd (see `fake_agentd_role`).
    fn role(&self, mode: &str) -> String {
        format!(
            "PLUTOS_FAKE_AGENTD='{}' PLUTOS_FAKE_MODE={mode} exec '{}' fake_agentd_role --exact --nocapture --test-threads=1",
            self.path().display(),
            std::env::current_exe().unwrap().display()
        )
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

    /// Hooks that see `who` on the socket and allow only this rig's brew.
    fn hooks(&self, who: PathBuf) -> Hooks {
        Hooks {
            see: Box::new(move |_| Some(who.clone())),
            brews: vec![self.path().join("bin/brew")],
        }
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

fn wont_start(h: &AgentHealth) -> bool {
    *h == AgentHealth::Trouble(Trouble::WontStart)
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

fn alive(pid: i32) -> bool {
    let r = unsafe { libc::kill(pid, 0) };
    r == 0
}

/// Starts `line` with sh, so it isn't this test's child (as a leftover
/// agentd wouldn't be), and gives its pid.
fn orphan(line: &str) -> i32 {
    let out = Command::new("/bin/sh")
        .args([
            "-c",
            &format!("{line} >/dev/null 2>&1 </dev/null & echo $!"),
        ])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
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
    wait_for(&rx, Duration::from_secs(20), wont_start);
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
    wait_for(&rx, Duration::from_secs(20), wont_start);
    rig.real();
    sup.try_again();
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    sup.shutdown();
}

#[test]
fn a_restart_exit_is_not_a_failure() {
    let rig = Rig::new();
    // As many restarts as a minute allows, then as many failures as are
    // allowed, then agentd. Had the restarts counted, it would never start.
    let starts = rig.path().join("starts");
    rig.agentd(&format!(
        "{count}\nn=$(wc -l < '{starts}')\n[ $n -le {r} ] && exit 75\n[ $n -le {f} ] && exit 1\nexec '{agentd}' --fake-system \"$@\"",
        count = rig.count_start(),
        starts = starts.display(),
        r = RESTARTS_PER_MINUTE,
        f = RESTARTS_PER_MINUTE + RETRY_WAITS.len(),
        agentd = real_agentd().display()
    ));
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    assert_eq!(rig.starts(), RESTARTS_PER_MINUTE + RETRY_WAITS.len() + 1);
    sup.shutdown();
}

#[test]
fn always_restarting_is_trouble() {
    let rig = Rig::new();
    rig.agentd(&format!("{}\nexit 75", rig.count_start()));
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(30), wont_start);
    // The restarts a minute allows, then each one more is a failure.
    assert_eq!(rig.starts(), RESTARTS_PER_MINUTE + 1 + RETRY_WAITS.len());
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(rig.starts(), RESTARTS_PER_MINUTE + 1 + RETRY_WAITS.len());
    sup.shutdown();
}

#[test]
fn a_crash_soon_after_ready_still_counts() {
    // Ready, then gone half a second later, every time.
    assert!(READY_LONG_ENOUGH >= Duration::from_secs(60));
    let rig = Rig::new();
    rig.agentd(&rig.role("crash"));
    let (sup, rx) = Supervisor::start(rig.paths());
    wait_for(&rx, Duration::from_secs(30), wont_start);
    assert_eq!(rig.starts(), 1 + RETRY_WAITS.len());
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
fn a_linked_bundle_agentd_never_makes_homebrews_ours() {
    let rig = Rig::new();
    let cellar = rig.path().join("Cellar/pikko/0.4.0/bin");
    std::fs::create_dir_all(&cellar).unwrap();
    let homebrew = cellar.join("agentd");
    std::fs::write(&homebrew, "a program").unwrap();
    // A dev or misbuilt bundle whose agentd is a link to Homebrew's.
    let own = rig.path().join("bin/agentd");
    std::os::unix::fs::symlink(&homebrew, &own).unwrap();
    assert_eq!(
        who_answers(Some(&homebrew), &own),
        Who::Homebrew {
            brew: rig.path().join("bin/brew")
        }
    );
    // A link elsewhere isn't ours either: ours is the file itself.
    let other = rig.path().join("other-agentd");
    std::fs::write(&other, "another program").unwrap();
    let linked = rig.path().join("linked-agentd");
    std::os::unix::fs::symlink(&other, &linked).unwrap();
    assert_eq!(who_answers(Some(&other), &linked), Who::Another);
    // The same file is ours, under any name that is that file.
    let hard = rig.path().join("bin/hard-agentd");
    std::fs::hard_link(&other, &hard).unwrap();
    assert_eq!(who_answers(Some(&other), &hard), Who::OwnLeftover);
}

#[test]
fn only_the_usual_homebrew_places_are_run() {
    assert_eq!(
        HOMEBREW_BREWS,
        ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
    );
}

/// Something listens and "is" Homebrew's agentd, with this rig's brew.
fn homebrew_rig(brew: &str) -> (Rig, std::os::unix::net::UnixListener) {
    let rig = Rig::new();
    rig.agentd(&format!(
        "touch '{}'\nexec '{}' --fake-system \"$@\"",
        rig.path().join("started").display(),
        real_agentd().display()
    ));
    std::fs::create_dir_all(rig.path().join("Cellar/pikko/0.4.0/bin")).unwrap();
    rig.script(
        "bin/brew",
        &format!(
            "echo \"$@\" > '{}'\n{brew}",
            rig.path().join("brew-args").display()
        ),
    );
    let listener = std::os::unix::net::UnixListener::bind(rig.paths().socket).unwrap();
    (rig, listener)
}

fn homebrew_agentd(rig: &Rig) -> PathBuf {
    rig.path().join("Cellar/pikko/0.4.0/bin/agentd")
}

#[test]
fn a_homebrew_agentd_is_left_alone() {
    let (rig, listener) = homebrew_rig("exit 0");
    let hooks = rig.hooks(homebrew_agentd(&rig));
    let (sup, rx) = Supervisor::start_with(rig.paths(), hooks);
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
    std::fs::remove_file(rig.paths().socket).unwrap();
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    assert!(rig.path().join("started").exists());
    sup.shutdown();
}

#[test]
fn a_brew_that_fails_is_told() {
    let (rig, _listener) = homebrew_rig("exit 1");
    let hooks = rig.hooks(homebrew_agentd(&rig));
    let (sup, rx) = Supervisor::start_with(rig.paths(), hooks);
    wait_for(&rx, Duration::from_secs(10), |h| {
        matches!(h, AgentHealth::Trouble(Trouble::Homebrew { .. }))
    });
    sup.stop_homebrew();
    let got = wait_for(&rx, Duration::from_secs(10), |h| {
        matches!(h, AgentHealth::Trouble(Trouble::HomebrewWontStop { .. }))
    });
    assert_eq!(
        got,
        AgentHealth::Trouble(Trouble::HomebrewWontStop {
            brew: rig.path().join("bin/brew")
        })
    );
    // It stays told while Homebrew's agentd is there.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(*rx.borrow(), got);
    assert!(!rig.path().join("started").exists());
    sup.shutdown();
}

#[test]
fn a_brew_outside_the_usual_places_is_never_run() {
    let (rig, _listener) = homebrew_rig("exit 0");
    let homebrew = homebrew_agentd(&rig);
    // The usual places only: this rig's brew isn't one of them.
    let hooks = Hooks {
        see: Box::new(move |_| Some(homebrew.clone())),
        ..Hooks::default()
    };
    let (sup, rx) = Supervisor::start_with(rig.paths(), hooks);
    wait_for(&rx, Duration::from_secs(10), |h| {
        matches!(h, AgentHealth::Trouble(Trouble::Homebrew { .. }))
    });
    sup.stop_homebrew();
    wait_for(&rx, Duration::from_secs(10), |h| {
        matches!(h, AgentHealth::Trouble(Trouble::HomebrewWontStop { .. }))
    });
    assert!(!rig.path().join("brew-args").exists(), "brew was run");
    sup.shutdown();
}

#[test]
fn a_leftover_of_our_own_is_ended() {
    let pid = orphan("/bin/sleep 60");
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

/// `bin/agentd` is this test program under another name (the same file), and
/// a copy of it already runs, playing agentd in `mode`. Gives its pid.
fn leftover(rig: &Rig, mode: &str) -> i32 {
    std::fs::hard_link(
        std::env::current_exe().unwrap(),
        rig.path().join("bin/agentd"),
    )
    .unwrap();
    let pid = orphan(&format!(
        "PLUTOS_FAKE_AGENTD='{}' PLUTOS_FAKE_MODE={mode} exec '{}' fake_agentd_role --exact --nocapture --test-threads=1",
        rig.path().display(),
        rig.path().join("bin/agentd").display()
    ));
    let end = Instant::now() + Duration::from_secs(10);
    while std::os::unix::net::UnixStream::connect(rig.paths().socket).is_err() {
        assert!(Instant::now() < end, "the leftover never listened");
        std::thread::sleep(Duration::from_millis(20));
    }
    pid
}

#[test]
fn a_leftover_that_still_answers_is_ended_at_once() {
    let rig = Rig::new();
    let pid = leftover(&rig, "answer");
    let (sup, _rx) = Supervisor::start(rig.paths());
    let end = Instant::now() + Duration::from_secs(8);
    while alive(pid) {
        assert!(Instant::now() < end, "the leftover was not ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    sup.shutdown();
}

#[test]
fn quitting_while_a_leftover_finishes_is_quick() {
    let rig = Rig::new();
    // It accepts and never answers, as an agentd finishing up does; it is
    // given the time that takes before it is asked to end.
    let pid = leftover(&rig, "silent");
    let (sup, _rx) = Supervisor::start(rig.paths());
    std::thread::sleep(Duration::from_millis(3500));
    assert!(alive(pid), "it wasn't given its time");
    let started = Instant::now();
    sup.shutdown();
    let took = started.elapsed();
    unsafe { libc::kill(pid, libc::SIGKILL) };
    assert!(took < Duration::from_secs(2), "{took:?}");
}

/// Plays agentd for the tests above when started with `PLUTOS_FAKE_AGENTD`
/// set; otherwise it does nothing. `PLUTOS_FAKE_MODE`:
/// - `finish`: answers `Status`; once its stdin closes, takes 1.5 s to finish
///   "the current file", then exits.
/// - `crash`: answers `Status`, and exits 1 half a second after the first.
/// - `answer`: answers `Status` until it is ended.
/// - `silent`: accepts connections and never answers, until it is ended.
#[test]
fn fake_agentd_role() {
    let Some(dir) = std::env::var_os("PLUTOS_FAKE_AGENTD").map(PathBuf::from) else {
        return;
    };
    use std::io::{BufRead, BufReader, Write};
    let mode = std::env::var("PLUTOS_FAKE_MODE").unwrap_or_default();
    let mut starts = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("starts"))
        .unwrap();
    writeln!(starts, "start").unwrap();
    let socket = dir.join("agentd.sock");
    let _ = std::fs::remove_file(&socket);
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let silent = mode == "silent";
    let crash = mode == "crash";
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            if silent {
                held.push(stream);
                continue;
            }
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
                    if crash {
                        std::thread::sleep(Duration::from_millis(500));
                        std::process::exit(1);
                    }
                }
            });
        }
    });
    if mode != "finish" {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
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
    rig.agentd(&rig.role("finish"));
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
fn agentd_is_given_the_log_to_keep() {
    let rig = Rig::new();
    let paths = rig.paths();
    rig.agentd(&format!(
        "echo \"$@\" > '{}'\nexit 1",
        rig.path().join("args").display()
    ));
    let (sup, rx) = Supervisor::start(paths.clone());
    wait_for(&rx, Duration::from_secs(20), wont_start);
    sup.shutdown();
    assert_eq!(
        std::fs::read_to_string(rig.path().join("args")).unwrap(),
        format!(
            "--with-app --socket {} --log {}\n",
            paths.socket.display(),
            paths.log.display()
        )
    );
}

#[test]
fn the_log_keeps_no_more_than_1_mb() {
    let rig = Rig::new();
    let paths = rig.paths();
    let log = paths.log.clone();
    // An old log that has grown too big.
    std::fs::write(&log, "an old line\n".repeat(200_000)).unwrap();
    // A damaged folder file makes agentd say so, in the log.
    std::fs::write(rig.path().join("app.json"), "{not json").unwrap();
    rig.real();
    let (sup, rx) = Supervisor::start(paths.clone());
    wait_for(&rx, Duration::from_secs(60), |h| *h == AgentHealth::Ready);
    assert!(std::fs::metadata(&log).unwrap().len() <= 1024 * 1024);
    block_on(AgentClient::new(&paths.socket).run(AppRequest::State, |_| {})).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let text = loop {
        let text = std::fs::read_to_string(&log).unwrap();
        if text.contains("I couldn't read which folders the app may use") {
            break text;
        }
        assert!(Instant::now() < end, "agentd's words aren't in the log");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(text.len() <= 1024 * 1024, "{}", text.len());
    assert!(text.starts_with("an old line\n"), "{:?}", &text[..20]);
    sup.shutdown();

    // The app's own log is in ~/Library/Logs/Plutos (only the path is looked at).
    assert!(
        Paths::real()
            .log
            .ends_with("Library/Logs/Plutos/agentd.log")
    );
}
