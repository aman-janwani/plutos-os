//! The sandbox check and `pikko-browser --doctor` (design 3.1 and 3.2).
//!
//! WebKitGTK runs each web process under bubblewrap: a new pid namespace and
//! a seccomp filter. The check finds the browser's web process in `/proc`
//! (bubblewrap sits between them, so it walks up the parents), and the
//! sandbox counts as on only when that process has its own pid namespace and
//! `Seccomp: 2` (a filter). Anything else, including no web process at all,
//! is off: "No sandbox, no web pages."
//!
//! The doctor also prints WebKit's version (to check against
//! <https://webkitgtk.org/security.html>), a few of WebKit's feature flags and
//! which GStreamer decoders are installed.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::glib;
use serde_json::{Map, Value, json};
use webkit6::prelude::*;

/// The web process's executable name.
const WEB_PROCESS: &str = "WebKitWebProcess";
/// The kernel cuts `comm` (and status's `Name:`) to 15 bytes.
const COMM_LEN: usize = 15;
/// How far up the parents the walk goes before giving up (bubblewrap adds two).
const MAX_DEPTH: usize = 32;
/// How long the doctor waits for its web process to load `about:blank`.
const WAIT: Duration = Duration::from_secs(10);
/// `pikko-browser --doctor`'s exit status when the sandbox is off.
pub const EXIT_SANDBOX_OFF: u8 = 3;

/// WebKit's feature list entries the doctor reports (identifiers from
/// WebKit's UnifiedWebPreferences): WebRTC, encrypted media, WebGPU and site
/// isolation.
pub const FEATURES: [&str; 4] = [
    "PeerConnectionEnabled",
    "EncryptedMediaAPIEnabled",
    "WebGPUEnabled",
    "SiteIsolationEnabled",
];

/// The decoders the doctor looks for: (the name it reports, the GStreamer
/// factories that count). H.264 and AAC come only with `gstreamer1.0-libav`.
pub const CODECS: [(&str, &[&str]); 4] = [
    ("avdec_h264", &["avdec_h264"]),
    ("avdec_aac", &["avdec_aac"]),
    ("vp9dec", &["vp9dec", "vpxdec"]),
    ("opusdec", &["opusdec"]),
];

/// What the check found about the browser's web process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxReport {
    /// The web process's pid, if one runs below the browser.
    pub web_process: Option<u32>,
    /// It is in a pid namespace of its own (not the browser's).
    pub own_pid_namespace: bool,
    /// The `Seccomp:` mode in its status (2 is a filter); `None` if unknown.
    pub seccomp: Option<u8>,
}

impl SandboxReport {
    /// The sandbox is on: a web process in its own pid namespace with a
    /// seccomp filter (`Seccomp: 2`). Anything less is off.
    pub fn safe(&self) -> bool {
        self.web_process.is_some() && self.own_pid_namespace && self.seccomp == Some(2)
    }
}

/// The value of `key:` in a `/proc/<pid>/status` text.
fn field<'a>(status: &'a str, key: &str) -> Option<&'a str> {
    status.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k == key).then_some(v.trim())
    })
}

fn status(proc_root: &Path, pid: u32) -> Option<String> {
    fs::read_to_string(proc_root.join(pid.to_string()).join("status")).ok()
}

fn ppid(status: &str) -> Option<u32> {
    field(status, "PPid")?.parse().ok()
}

/// How many pid namespaces deep the process is (the length of `NSpid:`).
fn pid_ns_depth(status: &str) -> Option<usize> {
    let n = field(status, "NSpid")?.split_whitespace().count();
    (n > 0).then_some(n)
}

fn pid_ns_link(proc_root: &Path, pid: u32) -> Option<PathBuf> {
    fs::read_link(proc_root.join(pid.to_string()).join("ns/pid")).ok()
}

/// Is `pid` a WebKit web process? By its command line's first word, or, when
/// that can't be read, by its (cut) name.
fn is_web_process(proc_root: &Path, pid: u32, status: &str) -> bool {
    let cmdline = fs::read(proc_root.join(pid.to_string()).join("cmdline")).unwrap_or_default();
    let argv0 = cmdline.split(|b| *b == 0).next().unwrap_or_default();
    if !argv0.is_empty() {
        let name = argv0.rsplit(|b| *b == b'/').next().unwrap_or_default();
        return name == WEB_PROCESS.as_bytes();
    }
    field(status, "Name") == Some(&WEB_PROCESS[..COMM_LEN])
}

/// Is `ancestor` one of `status`'s parents (through bubblewrap)?
fn descends_from(proc_root: &Path, status: &str, ancestor: u32) -> bool {
    let mut parent = ppid(status);
    for _ in 0..MAX_DEPTH {
        match parent {
            Some(p) if p == ancestor => return true,
            Some(p) if p > 1 => parent = status_of_parent(proc_root, p),
            _ => return false,
        }
    }
    false
}

fn status_of_parent(proc_root: &Path, pid: u32) -> Option<u32> {
    ppid(&status(proc_root, pid)?)
}

/// Finds the first (lowest pid) `WebKitWebProcess` below `browser_pid` in
/// `proc_root` (normally `/proc`), and checks its sandbox: its `ns/pid` link
/// against the browser's (or, when a link can't be read, whether its `NSpid:`
/// is deeper than the browser's), and its `Seccomp:` mode.
pub fn probe(browser_pid: u32, proc_root: &Path) -> SandboxReport {
    probe_all(browser_pid, proc_root)
        .into_iter()
        .next()
        .unwrap_or(SandboxReport {
            web_process: None,
            own_pid_namespace: false,
            seccomp: None,
        })
}

/// Every `WebKitWebProcess` below `browser_pid`, lowest pid first, each
/// checked as [`probe`] checks the first. The window uses it so that the
/// page views' own web process is checked, not only the chrome's.
pub fn probe_all(browser_pid: u32, proc_root: &Path) -> Vec<SandboxReport> {
    let Ok(entries) = fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut pids: Vec<u32> = entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    pids.into_iter()
        .filter_map(|pid| {
            let st = status(proc_root, pid)?;
            (is_web_process(proc_root, pid, &st) && descends_from(proc_root, &st, browser_pid))
                .then(|| check(browser_pid, proc_root, pid, &st))
        })
        .collect()
}

/// One web process's sandbox (`web` is its status text).
fn check(browser_pid: u32, proc_root: &Path, pid: u32, web: &str) -> SandboxReport {
    let own_pid_namespace = match (
        pid_ns_link(proc_root, browser_pid),
        pid_ns_link(proc_root, pid),
    ) {
        (Some(mine), Some(its)) => mine != its,
        _ => {
            let mine = status(proc_root, browser_pid)
                .as_deref()
                .and_then(pid_ns_depth);
            matches!((mine, pid_ns_depth(web)), (Some(m), Some(w)) if w > m)
        }
    };
    SandboxReport {
        web_process: Some(pid),
        own_pid_namespace,
        seccomp: field(web, "Seccomp").and_then(|v| v.parse().ok()),
    }
}

/// What `pikko-browser --doctor` reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doctor {
    /// WebKitGTK's version (major, minor, micro), as loaded.
    pub webkit: (u32, u32, u32),
    pub sandbox: SandboxReport,
    /// [`FEATURES`], each with whether it is on in the window's page settings.
    pub features: Vec<(String, bool)>,
    /// [`CODECS`], each with whether a decoder for it is installed.
    pub codecs: Vec<(String, bool)>,
}

/// The hidden argument that runs [`probe_child_main`] (never shown in usage).
pub const PROBE_ARG: &str = "--doctor-probe";

/// Gathers the report. The live check runs in a child process (this program
/// with [`PROBE_ARG`]): when WebKit's sandbox can't start (Ubuntu's
/// user-namespace limit with no profile), WebKit aborts the whole process
/// ("Failed to fully launch dbus-proxy"), so the doctor outlives it and says
/// "off". Needs a graphical session: without one it says so on stderr and
/// reports the sandbox off (and WebKit's version as 0.0.0).
pub fn run_doctor() -> Doctor {
    let codecs = codecs();
    if let Err(e) = gtk4::init() {
        eprintln!("pikko-browser: can't start GTK ({e}), so no web process could be checked");
        return Doctor {
            webkit: (0, 0, 0),
            sandbox: parse_probe_output(""),
            features: FEATURES.iter().map(|f| (f.to_string(), false)).collect(),
            codecs,
        };
    }
    let webkit = (
        webkit6::functions::major_version(),
        webkit6::functions::minor_version(),
        webkit6::functions::micro_version(),
    );
    // The settings every page view of the window gets, so the features
    // reported are the browser's own.
    let features = features(Some(&crate::views::web_settings()));
    Doctor {
        webkit,
        sandbox: probe_in_child(),
        features,
        codecs,
    }
}

/// How long the doctor waits for its probe child.
const CHILD_WAIT: Duration = Duration::from_secs(15);

/// Runs this program with [`PROBE_ARG`] and reads the last JSON line it
/// prints. A child that dies (WebKit's abort), takes longer than
/// [`CHILD_WAIT`] or prints no report reports the sandbox off, with the
/// reason on stderr. `G_MESSAGES_DEBUG` is cleared so GLib keeps quiet on
/// stdout. stdout is read on a thread, so a web process that keeps the pipe
/// open after the child is gone can't hang the doctor. The window runs it
/// too, before it makes any web view.
pub fn probe_in_child() -> SandboxReport {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let off = |why: String| {
        eprintln!("pikko-browser: {why}, so the sandbox is off");
        parse_probe_output("")
    };
    let spawned = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .arg(PROBE_ARG)
            .env_remove("G_MESSAGES_DEBUG")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
    });
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => return off(format!("can't run the check ({e})")),
    };
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let deadline = Instant::now() + CHILD_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return off(format!(
                    "the check took longer than {}s",
                    CHILD_WAIT.as_secs()
                ));
            }
            Err(e) => return off(format!("can't wait for the check ({e})")),
        }
    };
    if !status.success() {
        return off(format!(
            "the check's web process could not start ({status})"
        ));
    }
    // The child is gone: what it printed is in the pipe, or follows at once.
    let mut lines = Vec::new();
    while let Ok(line) = rx.recv_timeout(Duration::from_millis(200)) {
        lines.push(line);
    }
    let report = parse_probe_output(&lines.join("\n"));
    if report.web_process.is_none() {
        eprintln!("pikko-browser: the check found no web process, so the sandbox is off");
    }
    report
}

/// The probe child's output: one line of JSON.
pub fn probe_output(report: &SandboxReport) -> String {
    let v = json!({
        "web_process": report.web_process,
        "own_pid_namespace": report.own_pid_namespace,
        "seccomp": report.seccomp,
    });
    format!("{v}\n")
}

/// Reads the last JSON line of [`probe_output`]. Anything else (nothing, a crash, a missing or
/// mistyped field) is no web process, so the sandbox is off.
pub fn parse_probe_output(out: &str) -> SandboxReport {
    let none = SandboxReport {
        web_process: None,
        own_pid_namespace: false,
        seccomp: None,
    };
    // Only the last JSON line counts: anything printed before it is noise.
    let last = out
        .lines()
        .map(str::trim)
        .rfind(|l| l.starts_with('{'))
        .unwrap_or("");
    let Ok(v) = serde_json::from_str::<Value>(last) else {
        return none;
    };
    if ["web_process", "own_pid_namespace", "seccomp"]
        .iter()
        .any(|k| v.get(k).is_none())
    {
        return none;
    }
    let pid = match &v["web_process"] {
        Value::Null => None,
        Value::Number(n) => match n.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(p) => Some(p),
            None => return none,
        },
        _ => return none,
    };
    let Some(own_pid_namespace) = v["own_pid_namespace"].as_bool() else {
        return none;
    };
    let seccomp = match &v["seccomp"] {
        Value::Null => None,
        Value::Number(n) => match n.as_u64().and_then(|n| u8::try_from(n).ok()) {
            Some(m) => Some(m),
            None => return none,
        },
        _ => return none,
    };
    SandboxReport {
        web_process: pid,
        own_pid_namespace,
        seccomp,
    }
}

/// `pikko-browser --doctor-probe`: loads `about:blank` in a hidden view of its
/// own (its own context and an ephemeral session, so nothing is stored),
/// waits for its web process, probes it and prints [`probe_output`].
pub fn probe_child_main() -> std::process::ExitCode {
    if gtk4::init().is_err() {
        return std::process::ExitCode::from(1);
    }
    // Test hooks only: `PIKKO_BROWSER_TEST_PROBE=abort` dies as WebKit does
    // when bwrap is blocked; `=off` reports a web process outside the sandbox.
    if cfg!(feature = "test-hooks") {
        match std::env::var("PIKKO_BROWSER_TEST_PROBE").as_deref() {
            Ok("abort") => std::process::abort(),
            Ok("off") => {
                print!(
                    "{}",
                    probe_output(&SandboxReport {
                        web_process: Some(std::process::id()),
                        own_pid_namespace: false,
                        seccomp: Some(0),
                    })
                );
                return std::process::ExitCode::SUCCESS;
            }
            _ => {}
        }
    }
    let context = webkit6::WebContext::new();
    let session = webkit6::NetworkSession::new_ephemeral();
    // The settings every page view of the window gets, so the features
    // reported are the browser's own.
    let view = webkit6::WebView::builder()
        .web_context(&context)
        .network_session(&session)
        .settings(&crate::views::web_settings())
        .build();
    print!("{}", probe_output(&live_probe(&view)));
    std::process::ExitCode::SUCCESS
}

/// Loads `about:blank` in `view` and probes this process's web process once
/// the load has finished and the process shows in `/proc` (or after [`WAIT`]).
fn live_probe(view: &webkit6::WebView) -> SandboxReport {
    let finished = Rc::new(Cell::new(false));
    let f = finished.clone();
    let id = view.connect_load_changed(move |_, ev| {
        if ev == webkit6::LoadEvent::Finished {
            f.set(true);
        }
    });
    view.load_uri("about:blank");
    let me = std::process::id();
    let proc_root = Path::new("/proc");
    let ctx = glib::MainContext::default();
    // Wakes the loop so the deadline is checked even when nothing happens.
    let tick = glib::timeout_add_local(Duration::from_millis(50), || glib::ControlFlow::Continue);
    let deadline = Instant::now() + WAIT;
    let report = loop {
        ctx.iteration(true);
        if finished.get() {
            let r = probe(me, proc_root);
            if r.web_process.is_some() {
                break r;
            }
        }
        if Instant::now() >= deadline {
            if !finished.get() {
                eprintln!(
                    "pikko-browser: the check page didn't load in {}s",
                    WAIT.as_secs()
                );
            }
            break probe(me, proc_root);
        }
    };
    tick.remove();
    view.disconnect(id);
    report
}

fn features(settings: Option<&webkit6::Settings>) -> Vec<(String, bool)> {
    let list = webkit6::Settings::all_features();
    FEATURES
        .iter()
        .map(|id| {
            let on = list
                .as_ref()
                .and_then(|list| {
                    (0..list.length())
                        .filter_map(|i| list.get(i))
                        .find(|f| f.identifier().as_deref() == Some(*id))
                })
                .zip(settings)
                .is_some_and(|(feature, s)| s.is_feature_enabled(&feature));
            (id.to_string(), on)
        })
        .collect()
}

fn codecs() -> Vec<(String, bool)> {
    let ready = gstreamer::init().is_ok();
    CODECS
        .iter()
        .map(|(name, factories)| {
            let found = ready
                && factories
                    .iter()
                    .any(|f| gstreamer::ElementFactory::find(f).is_some());
            (name.to_string(), found)
        })
        .collect()
}

/// The doctor's report: plain words, or one line of JSON (`--json`):
/// `{"webkit":"2.52.6","sandbox":"on",...}`.
pub fn render(doctor: &Doctor, json: bool) -> String {
    let (major, minor, micro) = doctor.webkit;
    let version = format!("{major}.{minor}.{micro}");
    let s = &doctor.sandbox;
    let on = s.safe();
    if json {
        let pairs = |items: &[(String, bool)]| -> Map<String, Value> {
            items
                .iter()
                .map(|(name, v)| (name.clone(), Value::Bool(*v)))
                .collect()
        };
        let v = json!({
            "webkit": version,
            "sandbox": if on { "on" } else { "off" },
            "web_process": s.web_process,
            "own_pid_namespace": s.own_pid_namespace,
            "seccomp": s.seccomp,
            "features": pairs(&doctor.features),
            "codecs": pairs(&doctor.codecs),
        });
        return format!("{v}\n");
    }
    let mut out = String::from("Plutos Browser doctor\n");
    out.push_str(&format!(
        "WebKitGTK {version} (check it against https://webkitgtk.org/security.html)\n"
    ));
    let seccomp = match s.seccomp {
        Some(n) => format!("Seccomp {n}"),
        None => "Seccomp unknown".to_string(),
    };
    match s.web_process {
        None => out.push_str(
            "Sandbox: off (no web process started; on Ubuntu the usual cause is its user-namespace limit)\n",
        ),
        Some(pid) => {
            let ns = if s.own_pid_namespace {
                "its own pid namespace"
            } else {
                "the browser's pid namespace"
            };
            let word = if on { "on" } else { "off" };
            out.push_str(&format!(
                "Sandbox: {word} (web process {pid}: {ns}, {seccomp})\n"
            ));
        }
    }
    if !on {
        out.push_str("This computer can't run web pages safely.\n");
    }
    out.push_str("Features:\n");
    for (name, v) in &doctor.features {
        out.push_str(&format!("  {name}: {}\n", if *v { "on" } else { "off" }));
    }
    out.push_str("Codecs:\n");
    for (name, v) in &doctor.codecs {
        out.push_str(&format!(
            "  {name}: {}\n",
            if *v { "yes" } else { "missing" }
        ));
    }
    out
}
