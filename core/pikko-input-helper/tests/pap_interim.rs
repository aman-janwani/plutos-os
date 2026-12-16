//! The stage 2 interim carrier, helper side (Task 12): framing, the peer
//! check, the listener's flag, invoke results and window matching. The
//! helper is a binary crate, so the modules are included from `src/`. The
//! kernel's peer check (`ProcPeers`) is Linux-only and stood in for here;
//! its decision (`AllowedExes::kind_of`) is the same code.
#![allow(dead_code, unused_imports)]

#[path = "../src/logic.rs"]
mod logic;
#[path = "../src/pap/mod.rs"]
mod pap;
#[path = "support/pikko_mods.rs"]
mod pikko;
#[path = "../src/walk.rs"]
mod walk;

use std::ffi::OsString;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pap::interim::{
    AllowedExes, ExeId, FULL_TRIES, LOG_EVERY, LogGate, MAX_MESSAGE, NativeSource, PREFIX_LEN,
    PeerKind, Peers, Pinned, Reassembler, SOCKET, SharedSources, SurfaceName, Taken, TooBig,
    frame_of, hello_surface, listen, listen_with, message, remove_if, shell_sources,
    window_sources,
};
use pap_schema::{Body, HEADER_LEN, encode_frame, encode_parts, pb};
use pap_tree::{Mirror, Node, Role};
use pikko::config::PikkoConfig;
use pikko::windows::CompWindow;
use pikko_agent::computer::{NeverShow, Rect};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

const NOTES: &str = "org.pikkoos.Notes";

fn hello(features: &[&str]) -> Vec<u8> {
    encode_frame(
        1,
        0,
        &Body::Hello(pb::Hello {
            features: features.iter().map(|s| (*s).to_owned()).collect(),
        }),
    )
}

/// A one-part snapshot of a window whose root is named `name`.
fn snapshot(name: &str) -> Vec<Vec<u8>> {
    let nodes = vec![
        Node {
            name: name.into(),
            children: vec![2],
            ..Node::new(1, Role::Window)
        },
        Node {
            name: "New note".into(),
            key: Some("notes.new".into()),
            ..Node::new(2, Role::Button)
        },
    ];
    let m = Mirror::from_tree(0, 1, nodes, None);
    let mut strings = pap_schema::StringTable::default();
    encode_parts(1, &m.to_snapshot(&mut strings))
}

fn source_with_tree(pid: i32, app: &str, name: &str) -> NativeSource {
    let (tx, _rx) = mpsc::channel(4);
    let mut s = NativeSource::new(pid, SurfaceName::App(app.into()), tx);
    for f in snapshot(name) {
        assert!(matches!(s.take(&frame_of(&f).unwrap()), Taken::Applied(_)));
    }
    s
}

fn window(id: u32, pid: i32, app: &str, title: &str) -> CompWindow {
    CompWindow {
        id,
        pid,
        app_id: app.into(),
        title: title.into(),
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        },
        output: "HDMI-A-1".into(),
        stacking: id,
        state: 0,
    }
}

// ---- framing -----------------------------------------------------------------

#[test]
fn frames_reassemble_across_reads() {
    let a = message(7, &hello(&["app_id=org.pikkoos.Notes"])).unwrap();
    let b = message(7, &snapshot("Notes")[0]).unwrap();
    let both: Vec<u8> = a.iter().chain(b.iter()).copied().collect();
    let want = vec![(7, a[PREFIX_LEN..].to_vec()), (7, b[PREFIX_LEN..].to_vec())];

    // Byte by byte, in odd chunks, and all at once: the same two messages.
    for chunk in [1, 3, 7, 29, both.len()] {
        let mut r = Reassembler::new(MAX_MESSAGE);
        let mut got = Vec::new();
        for piece in both.chunks(chunk) {
            got.extend(r.push(piece).unwrap());
            assert!(r.buffered() <= PREFIX_LEN + MAX_MESSAGE);
        }
        assert_eq!(got, want, "chunks of {chunk}");
        assert_eq!(r.buffered(), 0);
    }

    // A reader that reads `want()` bytes at a time holds at most one
    // message, and is asked for exactly what finishes it.
    let mut r = Reassembler::new(MAX_MESSAGE);
    assert_eq!(r.want(), PREFIX_LEN);
    assert!(r.push(&a[..PREFIX_LEN]).unwrap().is_empty());
    assert_eq!(r.want(), a.len() - PREFIX_LEN);

    // A length over the limit is refused as soon as its prefix is in: its
    // body is never buffered.
    let mut r = Reassembler::new(MAX_MESSAGE);
    let mut big = Vec::new();
    big.extend_from_slice(&7u32.to_le_bytes());
    big.extend_from_slice(&(MAX_MESSAGE as u32 + 1).to_le_bytes());
    assert_eq!(r.push(&big[..5]).unwrap(), vec![]);
    assert_eq!(r.push(&big[5..]), Err(TooBig(MAX_MESSAGE as u32 + 1)));
    assert_eq!(r.buffered(), 0);
    assert!(message(1, &vec![0; MAX_MESSAGE + 1]).is_none());

    // A frame must be whole and alone in its message, within the limits.
    let f = &snapshot("Notes")[0];
    assert!(frame_of(f).is_some());
    let mut extra = f.clone();
    extra.push(0);
    assert!(frame_of(&extra).is_none(), "bytes after the frame");
    assert!(frame_of(&f[..f.len() - 1]).is_none(), "a frame cut short");
}

#[test]
fn hello_names_one_surface_of_the_peers_kind() {
    let h = |f: &[&str]| pb::Hello {
        features: f.iter().map(|s| (*s).to_owned()).collect(),
    };
    assert_eq!(
        hello_surface(
            PeerKind::App,
            &h(&["text_delta", "app_id=org.pikkoos.Notes"])
        ),
        Some(SurfaceName::App(NOTES.into()))
    );
    assert_eq!(
        hello_surface(PeerKind::Shell, &h(&["shell=dock"])),
        Some(SurfaceName::Shell("dock".into()))
    );
    for (kind, f) in [
        (PeerKind::App, &["text_delta"][..]),
        // An app may not pose as the shell, nor the shell as an app.
        (PeerKind::App, &["shell=dock"][..]),
        (PeerKind::Shell, &["app_id=org.pikkoos.Notes"][..]),
        (
            PeerKind::App,
            &["app_id=org.pikkoos.Notes", "app_id=org.pikkoos.Files"][..],
        ),
        (PeerKind::App, &["app_id=../../etc"][..]),
        (PeerKind::App, &["app_id="][..]),
        (PeerKind::Shell, &["shell=Dock Bar"][..]),
        // Only the shell's four surfaces: a fifth name is refused.
        (PeerKind::Shell, &["shell=lock"][..]),
        (PeerKind::Shell, &["shell=testpage"][..]),
    ] {
        assert_eq!(hello_surface(kind, &h(f)), None, "{kind:?} {f:?}");
    }
    // The names `pikko_bridge::pap_surface_name` gives the shell's surfaces.
    for name in ["dock", "menubar", "appgrid", "home"] {
        assert_eq!(
            hello_surface(PeerKind::Shell, &h(&[&format!("shell={name}")])),
            Some(SurfaceName::Shell(name.into())),
            "{name}"
        );
    }
}

// ---- who may connect ---------------------------------------------------------

const APP_EXE: &str = "/usr/bin/pikko-app";
const SHELL_EXE: &str = "/usr/bin/pikko-shell";

fn allowed() -> AllowedExes {
    AllowedExes {
        app: APP_EXE.into(),
        shell: SHELL_EXE.into(),
    }
}

/// The installed binaries' device and inode.
fn installed(p: &Path) -> Option<(u64, u64)> {
    match p.to_str()? {
        APP_EXE => Some((8, 100)),
        SHELL_EXE => Some((8, 200)),
        _ => None,
    }
}

/// The helper's own program, in these tests.
const HELPER_EXE: &str = "/usr/bin/pikko-input-helper";

/// Answers every connecting peer as `client` (pid 4242), and the server of
/// a socket as `server` (None: unknown). This program is [`HELPER_EXE`].
struct FakePeers {
    client: ExeId,
    server: Option<ExeId>,
    /// Every probe finds the socket's queue full.
    full: bool,
    /// Run once, during the first probe (before its answer).
    during_probe: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Probes made.
    probes: std::sync::atomic::AtomicU32,
}

#[allow(non_snake_case)]
fn FakePeers(client: ExeId) -> FakePeers {
    FakePeers {
        client,
        server: None,
        full: false,
        during_probe: Mutex::new(None),
        probes: Default::default(),
    }
}

impl Peers for FakePeers {
    fn peer(&self, _fd: BorrowedFd<'_>) -> Option<(i32, ExeId)> {
        Some((4242, self.client.clone()))
    }
    fn server(&self, _fd: BorrowedFd<'_>) -> Option<(i32, ExeId)> {
        self.server.clone().map(|e| (4343, e))
    }
    fn me(&self) -> Option<ExeId> {
        Some(exe(HELPER_EXE, 300))
    }
    fn probe(&self, path: &Path) -> std::io::Result<std::os::unix::net::UnixStream> {
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(f) = self.during_probe.lock().unwrap().take() {
            f();
        }
        if self.full {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        pap::interim::connect_now(path)
    }
    fn stat(&self, p: &Path) -> Option<(u64, u64)> {
        installed(p)
    }
}

fn exe(path: &str, ino: u64) -> ExeId {
    ExeId {
        path: path.into(),
        dev: 8,
        ino,
    }
}

fn env(pairs: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<OsString> {
    move |k| {
        pairs
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| OsString::from(v))
    }
}

/// A config for a session whose runtime folder is `runtime`, with the
/// listener `flag` (None: the variable unset).
fn config(runtime: &Path, flag: Option<&str>) -> PikkoConfig {
    let mut pairs = vec![
        ("XDG_SESSION_TYPE", "wayland".to_string()),
        (
            "WAYLAND_DISPLAY",
            "/run/user/1/pikko-wl/wayland-0".to_string(),
        ),
        ("XDG_RUNTIME_DIR", runtime.display().to_string()),
    ];
    if let Some(f) = flag {
        pairs.push(("PIKKO_PAP_INTERIM", f.to_string()));
    }
    PikkoConfig::from_env(env(pairs), NeverShow::default()).unwrap()
}

/// A fresh runtime folder (short, for the socket path's length limit).
fn runtime(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("papi-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn read_message(s: &mut tokio::net::UnixStream) -> Option<(u32, Vec<u8>)> {
    let mut prefix = [0u8; PREFIX_LEN];
    s.read_exact(&mut prefix).await.ok()?;
    let tag = u32::from_le_bytes(prefix[..4].try_into().unwrap());
    let len = u32::from_le_bytes(prefix[4..].try_into().unwrap()) as usize;
    let mut body = vec![0; len];
    s.read_exact(&mut body).await.ok()?;
    Some((tag, body))
}

/// The connection ends (the helper closed it) within two seconds.
async fn closed(s: &mut tokio::net::UnixStream) -> bool {
    let mut b = [0u8; 64];
    matches!(
        tokio::time::timeout(Duration::from_secs(2), s.read(&mut b)).await,
        Ok(Ok(0) | Err(_))
    )
}

async fn wait_for(sources: &SharedSources, f: impl Fn(&pap::interim::Sources) -> bool) -> bool {
    for _ in 0..200 {
        if f(&sources.lock().unwrap()) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn wrong_exe_peer_is_dropped() {
    // The decision: the exact installed path and the very file there now.
    let a = allowed();
    assert_eq!(
        a.kind_of(&exe(APP_EXE, 100), installed),
        Some(PeerKind::App)
    );
    assert_eq!(
        a.kind_of(&exe(SHELL_EXE, 200), installed),
        Some(PeerKind::Shell)
    );
    for (e, why) in [
        (exe("/tmp/x/pikko-app", 100), "a link to it elsewhere"),
        (exe("/tmp/x/pikko-app", 555), "a copy named pikko-app"),
        (
            exe("/home/s/usr/bin/pikko-app", 100),
            "the path under another folder",
        ),
        (
            exe("/usr/bin/pikko-app (deleted)", 100),
            "a binary replaced since",
        ),
        (
            exe(APP_EXE, 999),
            "another file at that path (another mount namespace)",
        ),
        (exe(SHELL_EXE, 100), "the app's file at the shell's path"),
        (exe("/usr/bin/python3", 7), "anything else"),
    ] {
        assert_eq!(a.kind_of(&e, installed), None, "{why}");
    }

    // On the socket: a wrong program is dropped before its hello is read,
    // and gets no source.
    let rt = runtime("wrong");
    let sources: SharedSources = Arc::default();
    let peers = Arc::new(FakePeers(exe("/tmp/x/pikko-app", 555)));
    let mut cfg = config(&rt, Some("1"));
    cfg.interim_exes.app = APP_EXE.into();
    cfg.interim_exes.shell = SHELL_EXE.into();
    let l = listen(&cfg, sources.clone(), peers).unwrap().unwrap();
    let mut c = tokio::net::UnixStream::connect(l.path()).await.unwrap();
    let _ = c
        .write_all(&message(3, &hello(&["app_id=org.pikkoos.Notes"])).unwrap())
        .await;
    assert!(closed(&mut c).await, "the helper closes the connection");
    assert!(sources.lock().unwrap().is_empty());
    drop(l);

    // The right program is kept: it gets the helper's hello, and its
    // frames reach its own source only.
    let sources: SharedSources = Arc::default();
    let peers = Arc::new(FakePeers(exe(APP_EXE, 100)));
    let l = listen(&cfg, sources.clone(), peers).unwrap().unwrap();
    let mut c = tokio::net::UnixStream::connect(l.path()).await.unwrap();
    c.write_all(&message(3, &hello(&["app_id=org.pikkoos.Notes"])).unwrap())
        .await
        .unwrap();
    let (tag, h) = read_message(&mut c).await.unwrap();
    assert_eq!(tag, 3);
    assert!(matches!(frame_of(&h).unwrap().body, Body::Hello(_)));
    for f in snapshot("Notes") {
        c.write_all(&message(3, &f).unwrap()).await.unwrap();
    }
    assert!(
        wait_for(&sources, |s| s
            .get(4242, 3)
            .is_some_and(|n| n.root_name() == Some("Notes")))
        .await
    );
    assert_eq!(sources.lock().unwrap().get(4242, 3).unwrap().app_id, NOTES);

    // A message naming another surface drops the connection, and the
    // source goes with it.
    c.write_all(&message(4, &snapshot("Other")[0]).unwrap())
        .await
        .unwrap();
    assert!(closed(&mut c).await);
    assert!(wait_for(&sources, |s| s.is_empty()).await);

    // A hello that names no surface (or the shell, from the app) is dropped.
    let mut c = tokio::net::UnixStream::connect(l.path()).await.unwrap();
    c.write_all(&message(5, &hello(&["shell=dock"])).unwrap())
        .await
        .unwrap();
    assert!(closed(&mut c).await);
    assert!(sources.lock().unwrap().is_empty());
    drop(l);
    let _ = std::fs::remove_dir_all(&rt);
}

#[tokio::test]
async fn listener_absent_without_flag() {
    for flag in [None, Some("0"), Some(""), Some("yes")] {
        let rt = runtime("off");
        let cfg = config(&rt, flag);
        assert!(!cfg.pap_interim, "{flag:?}");
        let l = listen(&cfg, Arc::default(), Arc::new(FakePeers(exe(APP_EXE, 100)))).unwrap();
        assert!(l.is_none());
        assert!(!rt.join("pikko").exists(), "nothing is made: {flag:?}");
        let _ = std::fs::remove_dir_all(&rt);
    }

    // With the flag: the socket (0600) in its own folder (0700), gone again
    // when the listener stops.
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let rt = runtime("on");
    let cfg = config(&rt, Some("1"));
    assert!(cfg.pap_interim);
    let l = listen(&cfg, Arc::default(), Arc::new(FakePeers(exe(APP_EXE, 100))))
        .unwrap()
        .unwrap();
    let sock = rt.join(SOCKET);
    assert_eq!(l.path(), sock);
    let m = std::fs::symlink_metadata(&sock).unwrap();
    assert!(m.file_type().is_socket());
    assert_eq!(m.permissions().mode() & 0o777, 0o600);
    let dir = std::fs::metadata(sock.parent().unwrap()).unwrap();
    assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    drop(l);
    assert!(!sock.exists());
    let _ = std::fs::remove_dir_all(&rt);
}

// ---- who holds the socket ------------------------------------------------------

/// The socket file's inode.
fn ino(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(p).unwrap().ino()
}

/// Peers for a helper whose socket finds `server` already serving.
fn served_by(server: Option<ExeId>) -> Arc<FakePeers> {
    Arc::new(FakePeers {
        server,
        ..FakePeers(exe(APP_EXE, 100))
    })
}

/// Waits (up to 2 s) for `f`.
async fn until(f: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn a_squatter_is_refused_and_replaced() {
    // Another program of the user's, or one with the helper's name but not
    // its file, or one the kernel can't tell: the socket is taken back.
    for (why, server) in [
        ("another program", Some(exe("/usr/bin/python3", 7))),
        (
            "a copy elsewhere",
            Some(exe("/tmp/pikko-input-helper", 300)),
        ),
        ("the name, another file", Some(exe(HELPER_EXE, 301))),
        ("unknown", None),
    ] {
        let rt = runtime("squat");
        let cfg = config(&rt, Some("1"));
        let sock = rt.join(SOCKET);
        std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let squatter = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let theirs = ino(&sock);
        let l = listen(&cfg, Arc::default(), served_by(server))
            .unwrap()
            .unwrap();
        assert!(l.bound(), "{why}");
        assert_ne!(ino(&sock), theirs, "{why}: the socket is the helper's own");
        // Apps reach the helper, not the squatter.
        let _app = tokio::net::UnixStream::connect(&sock).await.unwrap();
        squatter.set_nonblocking(true).unwrap();
        assert!(squatter.accept().is_ok(), "{why}: the helper's own probe");
        assert!(
            squatter.accept().is_err(),
            "{why}: the squatter got a client"
        );
        drop(l);
        assert!(!sock.exists(), "{why}");
        let _ = std::fs::remove_dir_all(&rt);
    }
}

#[tokio::test]
async fn a_helper_waits_for_the_one_before_it() {
    let rt = runtime("retry");
    let cfg = config(&rt, Some("1"));
    let sock = rt.join(SOCKET);
    let old = listen(&cfg, Arc::default(), served_by(None))
        .unwrap()
        .unwrap();
    let first = ino(&sock);
    // The old helper serves it (it is this same program): the new one
    // neither takes it nor gives up.
    let new = listen_with(
        &cfg,
        Arc::default(),
        served_by(Some(exe(HELPER_EXE, 300))),
        Duration::from_millis(20),
    )
    .unwrap()
    .unwrap();
    assert!(!new.bound());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!new.bound());
    assert_eq!(ino(&sock), first, "the old helper keeps it");
    // The old one stops: the new one takes the socket by itself.
    drop(old);
    let mut took = false;
    for _ in 0..200 {
        if new.bound() {
            took = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(took, "the new helper never took the socket");
    assert!(sock.exists());
    drop(new);
    assert!(!sock.exists());
    let _ = std::fs::remove_dir_all(&rt);
}

#[tokio::test]
async fn a_helper_leaves_its_successors_socket() {
    let rt = runtime("succ");
    let cfg = config(&rt, Some("1"));
    let sock = rt.join(SOCKET);
    let old = listen(&cfg, Arc::default(), served_by(None))
        .unwrap()
        .unwrap();
    // A new helper took the path (here it didn't know the old one).
    let new = listen(&cfg, Arc::default(), served_by(None))
        .unwrap()
        .unwrap();
    assert!(new.bound());
    let theirs = ino(&sock);
    drop(old);
    assert!(
        sock.exists(),
        "the old helper removed its successor's socket"
    );
    assert_eq!(ino(&sock), theirs);
    drop(new);
    assert!(!sock.exists());
    let _ = std::fs::remove_dir_all(&rt);
}

#[tokio::test]
async fn a_squatter_cant_stall_the_helper_with_a_full_queue() {
    let rt = runtime("full");
    let cfg = config(&rt, Some("1"));
    let sock = rt.join(SOCKET);
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    let _squatter = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let theirs = ino(&sock);
    let peers = Arc::new(FakePeers {
        full: true,
        ..FakePeers(exe(APP_EXE, 100))
    });
    let retry = Duration::from_millis(30);
    let l = listen_with(&cfg, Arc::default(), peers.clone(), retry)
        .unwrap()
        .unwrap();
    // A full queue may be a helper busy for a moment: not taken at once...
    assert!(!l.bound());
    assert_eq!(ino(&sock), theirs);
    // ...but a queue that stays full is taken after FULL_TRIES tries.
    assert!(until(|| l.bound()).await, "the helper waited forever");
    assert_eq!(
        peers.probes.load(std::sync::atomic::Ordering::SeqCst),
        FULL_TRIES + 1,
        "FULL_TRIES full answers, then the one it takes"
    );
    assert_ne!(ino(&sock), theirs);
    drop(l);
    assert!(!sock.exists());
    let _ = std::fs::remove_dir_all(&rt);
}

/// The same with a real squatter (Linux: a listener with the shortest
/// queue, filled by itself, that never accepts).
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_real_full_queue_is_taken_back() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let rt = runtime("realfull");
    let cfg = config(&rt, Some("1"));
    let sock = rt.join(SOCKET);
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    // SAFETY: plain socket calls on a descriptor we own.
    let _squatter = unsafe {
        let fd = OwnedFd::from_raw_fd(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0));
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (d, b) in addr.sun_path.iter_mut().zip(sock.as_os_str().as_bytes()) {
            *d = *b as libc::c_char;
        }
        let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
        assert_eq!(libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), len), 0);
        assert_eq!(libc::listen(fd.as_raw_fd(), 0), 0);
        fd
    };
    let mut queued = Vec::new();
    while let Ok(s) = pap::interim::connect_now(&sock) {
        queued.push(s);
        assert!(queued.len() < 64, "the queue never filled");
    }
    let theirs = ino(&sock);
    let l = listen_with(
        &cfg,
        Arc::default(),
        served_by(None),
        Duration::from_millis(30),
    )
    .unwrap()
    .unwrap();
    assert!(until(|| l.bound()).await, "the helper waited forever");
    assert_ne!(ino(&sock), theirs);
    drop(l);
    let _ = std::fs::remove_dir_all(&rt);
}

#[test]
fn only_the_file_probed_is_removed() {
    let rt = runtime("rmif");
    let f = rt.join("s");
    std::fs::write(&f, b"").unwrap();
    let first = Pinned::of(&f).unwrap();
    assert!(first.is_at(&f));
    // Replaced: while the first is held, the new file can't get its inode
    // number (Linux hands a freed one out again at once).
    std::fs::remove_file(&f).unwrap();
    std::fs::write(&f, b"").unwrap();
    assert!(!first.is_at(&f));
    assert!(!remove_if(&f, &first), "another file is left alone");
    assert!(f.exists());
    let second = Pinned::of(&f).unwrap();
    assert!(remove_if(&f, &second));
    assert!(!f.exists());
    assert!(remove_if(&f, &second), "nothing there: free");
    let _ = std::fs::remove_dir_all(&rt);
}

#[tokio::test]
async fn a_socket_bound_during_the_probe_is_not_removed() {
    // Two helpers race on a stale file: while this one probes it, the
    // other removes it and binds its own. This one must not unlink that.
    let rt = runtime("race");
    let cfg = config(&rt, Some("1"));
    let sock = rt.join(SOCKET);
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    let other: Arc<Mutex<Option<std::os::unix::net::UnixListener>>> = Arc::default();
    let (o, p) = (other.clone(), sock.clone());
    let peers = Arc::new(FakePeers {
        during_probe: Mutex::new(Some(Box::new(move || {
            std::fs::remove_file(&p).unwrap();
            *o.lock().unwrap() = Some(std::os::unix::net::UnixListener::bind(&p).unwrap());
        }))),
        ..FakePeers(exe(APP_EXE, 100))
    });
    let l = listen_with(&cfg, Arc::default(), peers, Duration::from_secs(60))
        .unwrap()
        .unwrap();
    assert!(other.lock().unwrap().is_some(), "the race was run");
    let theirs = ino(&sock);
    assert!(!l.bound());
    assert!(sock.exists(), "the other helper's socket was unlinked");
    drop(l);
    assert_eq!(ino(&sock), theirs, "and left alone on exit");
    let _ = std::fs::remove_dir_all(&rt);
}

#[tokio::test]
async fn a_helper_claims_its_path_again_when_the_file_is_replaced() {
    let rt = runtime("rebind");
    let cfg = config(&rt, Some("1"));
    let sock = rt.join(SOCKET);
    let retry = Duration::from_millis(30);
    let l = listen_with(&cfg, Arc::default(), served_by(None), retry)
        .unwrap()
        .unwrap();
    // Someone unlinks it and binds their own: the helper's socket is an
    // orphan nobody can reach. Within a RETRY it takes the path back.
    std::fs::remove_file(&sock).unwrap();
    let squatter = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let theirs = ino(&sock);
    assert!(
        until(|| sock.exists() && ino(&sock) != theirs && l.bound()).await,
        "the helper never claimed its path again"
    );
    // Apps reach the helper again, not the squatter (its queue holds only
    // the helper's probe).
    squatter.set_nonblocking(true).unwrap();
    while squatter.accept().is_ok() {}
    let _app = std::os::unix::net::UnixStream::connect(&sock).unwrap();
    assert!(squatter.accept().is_err(), "the squatter got the app");
    drop(l);
    assert!(!sock.exists());

    // If it is another helper's now, it waits, and leaves it on exit.
    let l = listen_with(
        &cfg,
        Arc::default(),
        served_by(Some(exe(HELPER_EXE, 300))),
        retry,
    )
    .unwrap()
    .unwrap();
    assert!(l.bound());
    std::fs::remove_file(&sock).unwrap();
    let _helper = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let theirs = ino(&sock);
    assert!(until(|| !l.bound()).await, "it kept serving an orphan");
    drop(l);
    assert_eq!(ino(&sock), theirs);
    let _ = std::fs::remove_dir_all(&rt);
}

#[test]
fn a_refused_program_is_logged_once_a_minute() {
    let gate = LogGate::default();
    let t = std::time::Instant::now();
    let py = Path::new("/usr/bin/python3");
    assert!(gate.allow(py, t));
    assert!(!gate.allow(py, t + Duration::from_secs(5)));
    assert!(gate.allow(Path::new("/tmp/other"), t + Duration::from_secs(5)));
    assert!(!gate.allow(py, t + LOG_EVERY - Duration::from_millis(1)));
    assert!(gate.allow(py, t + LOG_EVERY));
}

// ---- invokes -----------------------------------------------------------------

#[tokio::test]
async fn invoke_result_resolves_pending() {
    let (tx, mut out) = mpsc::channel(4);
    let mut s = NativeSource::new(42, SurfaceName::App(NOTES.into()), tx);
    for f in snapshot("Notes") {
        s.take(&frame_of(&f).unwrap());
    }
    let inv = |id| pb::Invoke {
        request_id: id,
        action: 1,
        ..Default::default()
    };
    let mut r7 = s.send_invoke(inv(7)).unwrap();
    let mut r8 = s.send_invoke(inv(8)).unwrap();
    assert_eq!(out.recv().await.unwrap().request_id, 7);
    assert_eq!(out.recv().await.unwrap().request_id, 8);
    // An id that is waiting is never sent again.
    assert_eq!(
        s.send_invoke(inv(7)).unwrap_err(),
        pap::interim::InvokeError::Again
    );

    let result = |seq, id| {
        encode_frame(
            seq,
            seq - 1,
            &Body::InvokeResult(pb::InvokeResult {
                request_id: id,
                status: pb::InvokeStatus::Done as i32,
                result_seq: 1,
                ..Default::default()
            }),
        )
    };
    let seq = s.mirror.seq();
    assert!(matches!(
        s.take(&frame_of(&result(seq + 1, 7)).unwrap()),
        Taken::Applied(_)
    ));
    assert_eq!(r7.try_recv().unwrap().request_id, 7);
    assert!(
        matches!(
            r8.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ),
        "8 is still waiting"
    );
    // A second answer for 7, and one for an id never sent, change nothing.
    s.take(&frame_of(&result(seq + 2, 7)).unwrap());
    s.take(&frame_of(&result(seq + 3, 99)).unwrap());
    assert_eq!(s.pending.len(), 1);
    assert!(s.pending.contains_key(&8));
    assert!(matches!(
        r8.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));

    // When the source goes, what still waits ends unanswered.
    drop(s);
    assert!(matches!(
        r8.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

// ---- windows -----------------------------------------------------------------

#[test]
fn ambiguous_window_match_uses_bridge() {
    let a = window(1, 50, NOTES, "Shopping");
    let b = window(2, 50, NOTES, "Homework");
    let mut sources = pap::interim::Sources::default();

    // Two Notes windows of one pid; the root's name matches neither.
    assert!(sources.add(50, 1, source_with_tree(50, NOTES, "Notes")));
    assert!(window_sources(&sources, &[a.clone(), b.clone()]).is_empty());

    // It matches exactly one title: that window.
    sources.remove(50, 1);
    assert!(sources.add(50, 1, source_with_tree(50, NOTES, "Homework")));
    let m = window_sources(&sources, &[a.clone(), b.clone()]);
    assert_eq!(m.len(), 1);
    assert_eq!(m[&2], (50, 1));

    // One window of that pid and app: it, whatever the name.
    let m = window_sources(&sources, std::slice::from_ref(&a));
    assert_eq!(m[&1], (50, 1));

    // Another pid's window, or another app's, is never matched.
    let other_pid = window(3, 51, NOTES, "Homework");
    let other_app = window(4, 50, "org.pikkoos.Files", "Homework");
    assert!(window_sources(&sources, &[other_pid, other_app]).is_empty());

    // Two sources claiming the one window: neither is used.
    assert!(sources.add(50, 2, source_with_tree(50, NOTES, "Homework")));
    assert!(window_sources(&sources, std::slice::from_ref(&b)).is_empty());

    // A source with no tree yet is not used.
    let mut sources = pap::interim::Sources::default();
    let (tx, _rx) = mpsc::channel(1);
    assert!(sources.add(
        50,
        1,
        NativeSource::new(50, SurfaceName::App(NOTES.into()), tx)
    ));
    assert!(window_sources(&sources, &[a]).is_empty());
}

#[test]
fn shell_source_is_keyed_by_its_surface_and_has_no_window() {
    let mut sources = pap::interim::Sources::default();
    let (tx, _rx) = mpsc::channel(1);
    let mut dock = NativeSource::new(60, SurfaceName::Shell("dock".into()), tx);
    for f in snapshot("Dock") {
        dock.take(&frame_of(&f).unwrap());
    }
    assert!(sources.add(60, 1, dock));
    assert_eq!(
        shell_sources(&sources),
        vec![("shell.dock".to_string(), (60, 1))]
    );
    // Even a window of the shell's pid is never its window.
    assert!(window_sources(&sources, &[window(1, 60, "", "Dock")]).is_empty());
}
