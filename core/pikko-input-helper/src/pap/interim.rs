//! The stage 2 interim carrier, helper side (Task 12): Plutos's own apps
//! and shell send their PAP trees to the helper on a Unix socket, until the
//! compositor carries them. Since Task 22 it carries any app's (`consumer`),
//! into the same [`NativeSource`]s; a window with a tree from both is read
//! from its ring. This carrier stays until every app has a ring.
//!
//! - The listener exists only when `PikkoConfig.pap_interim` is on
//!   (`PIKKO_PAP_INTERIM=1`, which agentd sets from `[pap] interim`). With
//!   it off nothing is created: no folder, no socket file.
//! - The socket is `$XDG_RUNTIME_DIR/pikko/pap/interim.sock` (folder 0700,
//!   socket 0600). Only a helper holds it: a socket file another program
//!   answers on (or nobody does) is removed and bound again; while another
//!   helper answers (one still shutting down) this one tries again every
//!   [`RETRY`] rather than going without. A helper removes the file when it
//!   stops only if it is still the one it bound. The hosts check the other
//!   way too: they send nothing until the server is the installed helper.
//! - A peer is kept only if it runs the installed `pikko-app` or
//!   `pikko-shell` ([`AllowedExes::kind_of`]): `SO_PEERCRED` names its pid,
//!   `SO_PEERPIDFD` pins that process, `/proc/<pid>/exe` must be exactly the
//!   installed path *and* the same file (device and inode) as the installed
//!   binary, and the pidfd must still be alive after the read (so the pid
//!   was not reused meanwhile). Anything that can't be told for sure is
//!   turned away.
//! - Messages both ways are `[u32 surface_tag][u32 len][payload]`, little
//!   endian, `len` at most [`MAX_MESSAGE`] (one PAP frame of the largest
//!   part). The reader never buffers more than one message.
//!   - Host to helper: PAP frames. The first is a `Hello` frame (the only
//!     place Hello frames are used, F48) whose features name the surface:
//!     `app_id=<id>` from `pikko-app`, `shell=<surface>` from `pikko-shell`.
//!   - Helper to host: a `Hello` frame first (the helper's features); later
//!     a `Hello` frame again asks for the whole tree once more (the helper's
//!     copy fell out of step), and anything else is one encoded
//!     `pb::Invoke` (it never starts with the frame magic).
//! - One connection is one surface: every message on it carries the tag of
//!   its Hello, and a message with another tag drops the connection. Its
//!   frames go only to the source of (peer pid, that tag), through the
//!   decoder's and the mirror's usual limits.
//! - A source lives as long as its connection: when the app closes it (a
//!   window closed, or its view destroyed while the app is hidden), the
//!   source and its tree are removed, and pending invokes end unanswered.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pap_schema::{Body, Frame, HEADER_LEN, MAX_PART_BYTES, decode_frame, encode_frame, pb};
use pap_tree::{Applied, Mirror, MirrorError, RectI};
use prost::Message;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{mpsc, oneshot};

use crate::pikko::config::{InterimExes, PikkoConfig, RingLimits};
use crate::pikko::windows::CompWindow;

/// The socket, under `$XDG_RUNTIME_DIR`.
pub const SOCKET: &str = "pikko/pap/interim.sock";
/// The tag and length before each message.
pub const PREFIX_LEN: usize = 8;
/// The longest message: one frame of the largest part.
pub const MAX_MESSAGE: usize = HEADER_LEN + MAX_PART_BYTES;
/// The most sources (surfaces) at once, over every app.
pub const MAX_SOURCES: usize = 32;
/// The most invokes of one source waiting for their result.
pub const MAX_PENDING: usize = 256;
/// Invokes queued for one source's connection.
pub const INVOKE_QUEUE: usize = 32;
/// A peer that hasn't said hello by then is dropped.
pub const HELLO_WITHIN: Duration = Duration::from_secs(5);
/// What the helper reads (its Hello).
pub const FEATURES: &[&str] = &["snapshot_parts", "text_delta"];
/// The key of a shell surface's node under the desktop root (F15).
pub const SHELL_KEY: &str = "shell.";

const APP_ID: &str = "app_id=";
const SHELL: &str = "shell=";

// ---- framing ----------------------------------------------------------------

/// `[tag][len][payload]`. None for a payload over [`MAX_MESSAGE`].
pub fn message(tag: u32, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() > MAX_MESSAGE {
        return None;
    }
    let len = u32::try_from(payload.len()).ok()?;
    let mut out = Vec::with_capacity(PREFIX_LEN + payload.len());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    Some(out)
}

/// A message's length is over the limit: the connection is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooBig(pub u32);

/// Puts messages back together from reads of any size. It holds at most
/// one unfinished message (its prefix is checked before its body is
/// taken), and a reader that reads at most [`want`](Self::want) bytes at a
/// time never makes it hold more than `PREFIX_LEN + max` bytes.
#[derive(Debug)]
pub struct Reassembler {
    buf: Vec<u8>,
    max: usize,
}

impl Reassembler {
    pub fn new(max: usize) -> Reassembler {
        Reassembler {
            buf: Vec::new(),
            max,
        }
    }

    /// How many more bytes finish the prefix or message under way.
    pub fn want(&self) -> usize {
        if self.buf.len() < PREFIX_LEN {
            return PREFIX_LEN - self.buf.len();
        }
        let len = prefix_len(&self.buf);
        (PREFIX_LEN + len).saturating_sub(self.buf.len()).max(1)
    }

    /// Bytes held for an unfinished message.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Takes `bytes`; returns the messages they finish, as (tag, payload).
    /// A length over the limit is an error as soon as its prefix is in.
    pub fn push(&mut self, mut bytes: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, TooBig> {
        let mut out = Vec::new();
        while !bytes.is_empty() {
            let need = if self.buf.len() < PREFIX_LEN {
                PREFIX_LEN - self.buf.len()
            } else {
                PREFIX_LEN + prefix_len(&self.buf) - self.buf.len()
            };
            let take = need.min(bytes.len());
            self.buf.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.buf.len() < PREFIX_LEN {
                continue;
            }
            let len = prefix_len(&self.buf);
            if len > self.max {
                self.buf.clear();
                return Err(TooBig(u32::try_from(len).unwrap_or(u32::MAX)));
            }
            if self.buf.len() == PREFIX_LEN + len {
                let tag = u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
                let payload = self.buf.split_off(PREFIX_LEN);
                self.buf.clear();
                out.push((tag, payload));
            }
        }
        Ok(out)
    }
}

fn prefix_len(b: &[u8]) -> usize {
    u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize
}

/// A payload as one whole PAP frame within the usual limits (a body of at
/// most `MAX_PART_BYTES`, at most `MAX_PART_NODES` nodes), with nothing
/// after it.
pub fn frame_of(payload: &[u8]) -> Option<Frame> {
    let f = decode_frame(payload, MAX_PART_BYTES).ok()?;
    (payload.len() == HEADER_LEN + f.header.body_len as usize).then_some(f)
}

/// The helper's Hello frame.
pub fn hello_frame() -> Vec<u8> {
    encode_frame(
        1,
        0,
        &Body::Hello(pb::Hello {
            features: FEATURES.iter().map(|s| (*s).to_owned()).collect(),
        }),
    )
}

// ---- who may connect --------------------------------------------------------

/// Which installed program a peer runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerKind {
    /// `pikko-app`: an app's windows.
    App,
    /// `pikko-shell`: the shell's layer surfaces.
    Shell,
}

/// The program a process runs: `/proc/<pid>/exe` as read, and the device
/// and inode of the file it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeId {
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
}

/// The installed programs that may connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedExes {
    pub app: PathBuf,
    pub shell: PathBuf,
}

impl From<&InterimExes> for AllowedExes {
    fn from(e: &InterimExes) -> AllowedExes {
        AllowedExes {
            app: e.app.clone(),
            shell: e.shell.clone(),
        }
    }
}

impl AllowedExes {
    /// What `exe` is, if it is one of the installed programs: its path is
    /// exactly the installed path, and it is the very file there now
    /// (`stat` answers the device and inode of a path). A copy or link
    /// elsewhere, a binary replaced since it started (`… (deleted)`), or
    /// another file mounted at that path in another namespace is none.
    pub fn kind_of(
        &self,
        exe: &ExeId,
        stat: impl Fn(&Path) -> Option<(u64, u64)>,
    ) -> Option<PeerKind> {
        let same =
            |allowed: &Path| exe.path == allowed && stat(allowed) == Some((exe.dev, exe.ino));
        if same(&self.app) {
            Some(PeerKind::App)
        } else if same(&self.shell) {
            Some(PeerKind::Shell)
        } else {
            None
        }
    }
}

/// Tells who is on the other end of a connection.
pub trait Peers: Send + Sync + 'static {
    /// The process on the other end of an accepted connection `fd`, and the
    /// program it runs; None when it can't be told for sure.
    fn peer(&self, fd: BorrowedFd<'_>) -> Option<(i32, ExeId)>;

    /// The process serving the socket a connection `fd` reached (for the
    /// kernel, the same question as [`peer`](Self::peer)).
    fn server(&self, fd: BorrowedFd<'_>) -> Option<(i32, ExeId)> {
        self.peer(fd)
    }

    /// This program.
    fn me(&self) -> Option<ExeId>;

    /// Connects to the socket at `path` to ask who serves it (never waits:
    /// a full queue is `WouldBlock`).
    fn probe(&self, path: &Path) -> std::io::Result<std::os::unix::net::UnixStream> {
        connect_now(path)
    }

    /// The device and inode of `p` (following links).
    fn stat(&self, p: &Path) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
    }
}

/// The real check, from the kernel (Linux).
#[cfg(target_os = "linux")]
pub struct ProcPeers;

#[cfg(target_os = "linux")]
impl Peers for ProcPeers {
    fn peer(&self, fd: BorrowedFd<'_>) -> Option<(i32, ExeId)> {
        proc_peer(fd)
    }

    fn me(&self) -> Option<ExeId> {
        use std::os::unix::fs::MetadataExt;
        let path = std::fs::read_link("/proc/self/exe").ok()?;
        let meta = std::fs::metadata("/proc/self/exe").ok()?;
        Some(ExeId {
            path,
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
}

/// The process on the other end of `fd` (an accepted connection, or one we
/// made: then the process that listens), pinned with a pidfd while its
/// `/proc` entries are read. Same user only.
///
/// `SO_PEERPIDFD` needs Linux 6.5; Plutos targets Ubuntu 26.04, whose
/// kernel has it, so without it every peer is refused (fail closed).
#[cfg(target_os = "linux")]
pub fn proc_peer(fd: BorrowedFd<'_>) -> Option<(i32, ExeId)> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::MetadataExt;
    /// asm-generic's number (x86_64 and aarch64), Linux 6.5 and later.
    const SO_PEERPIDFD: libc::c_int = 77;
    let fd = fd.as_raw_fd();
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid for writes of their sizes.
    let r = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    // SAFETY: geteuid has no preconditions.
    if r != 0 || cred.pid <= 0 || cred.uid != unsafe { libc::geteuid() } {
        return None;
    }
    let mut pidfd: libc::c_int = -1;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: as above.
    let r = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            SO_PEERPIDFD,
            (&raw mut pidfd).cast(),
            &mut len,
        )
    };
    if r != 0 || pidfd < 0 {
        return None;
    }
    // SAFETY: the kernel just gave us this descriptor; we own it.
    let pidfd = unsafe { OwnedFd::from_raw_fd(pidfd) };
    let link = format!("/proc/{}/exe", cred.pid);
    let path = std::fs::read_link(&link).ok()?;
    let meta = std::fs::metadata(&link).ok()?;
    // Still the process that connected: then the pid wasn't reused while
    // /proc was read.
    // SAFETY: a signal-0 probe on a pidfd we own; null info is allowed.
    let alive = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            0,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    } == 0;
    alive.then(|| {
        (
            cred.pid,
            ExeId {
                path,
                dev: meta.dev(),
                ino: meta.ino(),
            },
        )
    })
}

/// Connects to `path` without waiting: a socket whose queue is full is an
/// error (`WouldBlock`), not a wait. The connection is non-blocking.
pub fn connect_now(path: &Path) -> std::io::Result<std::os::unix::net::UnixStream> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: a plain zeroed C struct.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "socket path too long",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (d, b) in addr.sun_path.iter_mut().zip(bytes) {
        *d = *b as libc::c_char;
    }
    // SAFETY: plain socket calls on a descriptor we own; `addr` is valid.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        use std::os::fd::AsRawFd;
        let raw = fd.as_raw_fd();
        let flags = libc::fcntl(raw, libc::F_GETFD);
        if flags < 0 || libc::fcntl(raw, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fl = libc::fcntl(raw, libc::F_GETFL);
        if fl < 0 || libc::fcntl(raw, libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let r = libc::connect(
            raw,
            (&raw const addr).cast(),
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        );
        if r != 0 {
            let e = std::io::Error::last_os_error();
            // EINPROGRESS: not connected yet; treated as a full queue.
            return Err(if e.raw_os_error() == Some(libc::EINPROGRESS) {
                std::io::Error::from(std::io::ErrorKind::WouldBlock)
            } else {
                e
            });
        }
        Ok(std::os::unix::net::UnixStream::from(fd))
    }
}

/// Says each refused program at most once a minute (the shell and apps try
/// again every few seconds).
#[derive(Default)]
pub struct LogGate {
    said: Mutex<HashMap<PathBuf, std::time::Instant>>,
}

/// How often one refused program is logged.
pub const LOG_EVERY: Duration = Duration::from_secs(60);

impl LogGate {
    /// True if `key` may be said now.
    pub fn allow(&self, key: &Path, now: std::time::Instant) -> bool {
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        said.retain(|_, t| now.saturating_duration_since(*t) < LOG_EVERY);
        if said.contains_key(key) {
            return false;
        }
        if said.len() >= 64 {
            // Many programs at once: say none of the new ones.
            return false;
        }
        said.insert(key.to_path_buf(), now);
        true
    }
}

/// What a surface says it is in its Hello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceName {
    /// An app window's surface, with the app's id.
    App(String),
    /// A shell layer surface (`dock`, `menubar`, …).
    Shell(String),
}

/// The surface a peer's Hello names: exactly one `app_id=` (from an app)
/// or `shell=` (from the shell) feature, well formed. None otherwise.
pub fn hello_surface(kind: PeerKind, hello: &pb::Hello) -> Option<SurfaceName> {
    let mut named = hello.features.iter().filter_map(|f| {
        f.strip_prefix(APP_ID)
            .map(|v| (PeerKind::App, v))
            .or_else(|| f.strip_prefix(SHELL).map(|v| (PeerKind::Shell, v)))
    });
    let (said, value) = named.next()?;
    if named.next().is_some() || said != kind {
        return None;
    }
    match kind {
        PeerKind::App => valid_app_id(value).then(|| SurfaceName::App(value.to_owned())),
        PeerKind::Shell => valid_shell(value).then(|| SurfaceName::Shell(value.to_owned())),
    }
}

fn valid_app_id(s: &str) -> bool {
    (3..=255).contains(&s.len())
        && s.contains('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The shell surfaces that publish a tree: the names
/// `pikko_bridge::pap_surface_name` gives them (desktop/bridge).
pub const SHELL_SURFACES: [&str; 4] = ["dock", "menubar", "appgrid", "home"];

pub fn valid_shell(s: &str) -> bool {
    SHELL_SURFACES.contains(&s)
}

// ---- sources ----------------------------------------------------------------

/// One surface's tree from a native provider, as the helper holds it
/// (F46), from the interim socket or from a ring (Task 22). Task 16 merges
/// it into the desktop tree.
pub struct NativeSource {
    /// This source's number, new for every source the helper takes (and
    /// never reused): the desktop tree's ids and verb indices for its nodes
    /// hang off it, so an app that connects again starts afresh (Task 16).
    pub serial: u64,
    /// The peer's process; [`RING_PID`] for a ring, whose process the
    /// compositor doesn't tell.
    pub pid: i32,
    /// The app's id; empty for a shell surface. From a ring it is the app's
    /// real identity (its cgroup's), not what its window says.
    pub app_id: String,
    /// The compositor's window, from `scene_added` (stage 3); None on the
    /// interim carrier, which matches windows by pid and app id instead
    /// ([`window_sources`]).
    pub window_id: Option<u64>,
    /// What the student lets agents do with the app, from a ring's scene
    /// (`plutos_agent_v1` rights, kept up to date); None on the interim
    /// carrier.
    pub rights: Option<u32>,
    /// The shell surface's name (`dock`, …); None for an app window.
    pub shell_surface: Option<String>,
    /// Where a shell surface is on the screen, from the compositor, as of
    /// the picture the tree belongs to; None for a window (the window list
    /// has it) and on the interim carrier.
    pub place: Option<RectI>,
    pub mirror: Mirror,
    /// Where invokes for the surface go.
    pub invoke: mpsc::Sender<pb::Invoke>,
    /// Invokes sent and not yet answered, by request id.
    pub pending: HashMap<u64, oneshot::Sender<pb::InvokeResult>>,
    /// A scene whose ring isn't read: there are too many, it can't be
    /// opened, it takes too much memory, or its app is never shown. It never
    /// has a tree, but its window's identity and rights still count.
    pub unread: bool,
    /// Bytes of its ring's frames that are read and not yet applied.
    pub queued: usize,
    /// Invokes the compositor refused, until the asker takes the reason.
    refusals: HashMap<u64, Refusal>,
}

/// The pid of every source that comes from a ring (no process has it).
pub const RING_PID: i32 = 0;
/// `plutos_agent_v1` rights: the tree may be read, and the text in it.
pub const SEE: u32 = 1;
pub const SEE_TEXT: u32 = 2;
/// The longest invoke the compositor passes on.
pub const MAX_RING_INVOKE: usize = 4000;

/// Why the compositor didn't pass an invoke on (`invoke_refused`): the app
/// never saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The app may not be told to do things.
    NoAct,
    Gone,
    RateLimited,
    /// The screen is locked.
    Locked,
}

/// No place for another ring: there are too many, or too many of its app's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooMany;

/// What a frame from a source did.
#[derive(Debug)]
pub enum Taken {
    /// The mirror took it.
    Applied(Applied),
    /// The mirror is out of step (or the frame broke a limit): only a new
    /// snapshot applies now. An invoke result in it was still delivered.
    OutOfStep(MirrorError),
}

/// Why an invoke wasn't sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvokeError {
    /// That request id is waiting already (ids are never sent twice).
    Again,
    /// Too many are waiting, or the connection's queue is full.
    Busy,
    /// The connection has gone.
    Gone,
    /// It is over [`MAX_RING_INVOKE`] bytes.
    TooLong,
}

impl NativeSource {
    pub fn new(pid: i32, name: SurfaceName, invoke: mpsc::Sender<pb::Invoke>) -> NativeSource {
        let (app_id, shell_surface) = match name {
            SurfaceName::App(id) => (id, None),
            SurfaceName::Shell(s) => (String::new(), Some(s)),
        };
        NativeSource {
            serial: next_serial(),
            pid,
            app_id,
            window_id: None,
            rights: None,
            shell_surface,
            place: None,
            mirror: Mirror::new(),
            invoke,
            pending: HashMap::new(),
            unread: false,
            queued: 0,
            refusals: HashMap::new(),
        }
    }

    /// A scene's source (`scene_added`).
    pub fn from_ring(
        window_id: u64,
        app_id: String,
        rights: u32,
        invoke: mpsc::Sender<pb::Invoke>,
    ) -> NativeSource {
        NativeSource {
            window_id: Some(window_id),
            rights: Some(rights),
            ..NativeSource::new(RING_PID, SurfaceName::App(app_id), invoke)
        }
    }

    /// The source of one of the shell's surfaces (`shell_scene_added`).
    pub fn from_shell_ring(
        surface: String,
        place: RectI,
        rights: u32,
        invoke: mpsc::Sender<pb::Invoke>,
    ) -> NativeSource {
        NativeSource {
            place: Some(place),
            rights: Some(rights),
            ..NativeSource::new(RING_PID, SurfaceName::Shell(surface), invoke)
        }
    }

    /// Whether it comes from a ring.
    pub fn is_ring(&self) -> bool {
        self.pid == RING_PID
    }

    /// The name of the surface's root node, once it has a tree.
    pub fn root_name(&self) -> Option<&str> {
        self.mirror.root().map(|n| n.name.as_str())
    }

    /// One frame from the surface. An invoke result completes the pending
    /// request it names, once (an unknown or answered id is ignored); every
    /// frame then goes to the mirror, which keeps the seq chain.
    pub fn take(&mut self, f: &Frame) -> Taken {
        if let Body::InvokeResult(r) = &f.body {
            self.answered(r);
        }
        match self.mirror.apply(f) {
            Ok(a) => Taken::Applied(a),
            Err(e) => Taken::OutOfStep(e),
        }
    }

    /// Completes the pending invoke `r` names, once.
    pub fn answered(&mut self, r: &pb::InvokeResult) {
        if let Some(tx) = self.pending.remove(&r.request_id) {
            // The asker may have stopped waiting; nothing to do then.
            let _ = tx.send(r.clone());
        }
    }

    /// Whether somebody still waits for invoke `id`. One nobody waits for
    /// isn't sent any more: its asker has gone on, maybe another way.
    pub fn awaits(&self, id: u64) -> bool {
        self.pending.get(&id).is_some_and(|tx| !tx.is_closed())
    }

    /// Its ring isn't read from now on ([`Self::unread`]): the tree goes,
    /// whoever waits for an answer stops waiting, and it takes no invoke.
    pub fn stop_reading(&mut self) {
        self.unread = true;
        self.mirror = Mirror::new();
        self.queued = 0;
        self.pending.clear();
        self.invoke = mpsc::channel(1).0;
    }

    /// About how much memory it takes.
    pub fn memory(&self) -> usize {
        self.mirror.memory() + self.queued
    }

    /// The compositor didn't pass invoke `id` on: its asker hears it as
    /// refused, and the reason is there to take ([`Self::take_refusal`]).
    pub fn refuse(&mut self, id: u64, why: Refusal) {
        let Some(tx) = self.pending.remove(&id).filter(|tx| !tx.is_closed()) else {
            return;
        };
        if self.refusals.len() >= MAX_PENDING {
            // Nobody took them.
            self.refusals.clear();
        }
        self.refusals.insert(id, why);
        let _ = tx.send(pb::InvokeResult {
            request_id: id,
            status: pb::InvokeStatus::Refused as i32,
            ..Default::default()
        });
    }

    /// Why the compositor refused invoke `id`, once; None when it was the
    /// app that did.
    pub fn take_refusal(&mut self, id: u64) -> Option<Refusal> {
        self.refusals.remove(&id)
    }

    /// Sends `inv` to the surface; its result arrives on the receiver (or
    /// the receiver ends when the surface goes).
    pub fn send_invoke(
        &mut self,
        inv: pb::Invoke,
    ) -> Result<oneshot::Receiver<pb::InvokeResult>, InvokeError> {
        // Askers that stopped waiting hold no place.
        self.pending.retain(|_, tx| !tx.is_closed());
        if self.pending.contains_key(&inv.request_id) {
            return Err(InvokeError::Again);
        }
        if self.pending.len() >= MAX_PENDING {
            return Err(InvokeError::Busy);
        }
        if self.is_ring() && inv.encoded_len() > MAX_RING_INVOKE {
            return Err(InvokeError::TooLong);
        }
        let id = inv.request_id;
        match self.invoke.try_send(inv) {
            Ok(()) => {
                let (tx, rx) = oneshot::channel();
                self.pending.insert(id, tx);
                Ok(rx)
            }
            Err(mpsc::error::TrySendError::Full(_)) => Err(InvokeError::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(InvokeError::Gone),
        }
    }
}

/// A new source serial: they count up from 1 for the helper's life.
fn next_serial() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Which source something came from: its place in [`Sources`] and its
/// serial, so a source that went (and another that took its place) is
/// never mistaken for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRef {
    pub pid: i32,
    pub tag: u32,
    pub serial: u64,
}

/// Every native source, by (peer pid, surface tag).
#[derive(Default)]
pub struct Sources {
    map: BTreeMap<(i32, u32), NativeSource>,
}

pub type SharedSources = Arc<Mutex<Sources>>;

impl Sources {
    /// Adds a source; false (and nothing added) when (pid, tag) is taken
    /// or [`MAX_SOURCES`] are there (rings aside, which have their own
    /// places).
    pub fn add(&mut self, pid: i32, tag: u32, s: NativeSource) -> bool {
        let here = self.map.len() - self.rings().count();
        if here >= MAX_SOURCES || self.map.contains_key(&(pid, tag)) {
            return false;
        }
        self.map.insert((pid, tag), s);
        true
    }

    /// Adds a ring's source as (`RING_PID`, `tag`), to be read. When too
    /// many are read already, or too many of this app's, it is added unread
    /// (see [`Self::add_unread`]).
    pub fn add_ring(
        &mut self,
        tag: u32,
        s: NativeSource,
        limits: &RingLimits,
    ) -> Result<(), TooMany> {
        let read = || self.rings().filter(|r| !r.unread);
        let same_app = read().filter(|r| r.app_id == s.app_id).count();
        if read().count() >= limits.max_scenes || same_app >= limits.max_scenes_per_app {
            self.add_unread(tag, s);
            return Err(TooMany);
        }
        self.map.insert((RING_PID, tag), s);
        Ok(())
    }

    /// Adds the source of a scene whose ring isn't read. The compositor
    /// limits how many scenes there are.
    pub fn add_unread(&mut self, tag: u32, mut s: NativeSource) {
        s.stop_reading();
        self.map.insert((RING_PID, tag), s);
    }

    /// The source of ring `tag` while it is read.
    pub fn read_ring(&mut self, tag: u32) -> Option<&mut NativeSource> {
        self.get_mut(RING_PID, tag).filter(|s| !s.unread)
    }

    /// Stops reading rings until the rest are within the memory budgets:
    /// the biggest of an app that takes too much, or, when all together do,
    /// of the app that takes most. Returns their tags.
    pub fn keep_within(&mut self, limits: &RingLimits) -> Vec<u32> {
        let mut stopped = Vec::new();
        loop {
            let mut total = 0;
            let mut apps: HashMap<&str, (usize, usize, u32)> = HashMap::new();
            for (&(_, tag), s) in &self.map {
                if !s.is_ring() || s.unread {
                    continue;
                }
                let bytes = s.memory();
                total += bytes;
                let a = apps.entry(&s.app_id).or_insert((0, 0, tag));
                a.0 += bytes;
                if bytes > a.1 {
                    (a.1, a.2) = (bytes, tag);
                }
            }
            let Some(&(most, _, tag)) = apps.values().max_by_key(|a| a.0) else {
                return stopped;
            };
            if most <= limits.app_bytes && total <= limits.total_bytes {
                return stopped;
            }
            if let Some(s) = self.read_ring(tag) {
                s.stop_reading();
            }
            stopped.push(tag);
        }
    }

    /// The sources that come from rings, read or not.
    pub fn rings(&self) -> impl Iterator<Item = &NativeSource> {
        self.map.values().filter(|s| s.is_ring())
    }

    pub fn remove(&mut self, pid: i32, tag: u32) -> Option<NativeSource> {
        self.map.remove(&(pid, tag))
    }

    pub fn get(&self, pid: i32, tag: u32) -> Option<&NativeSource> {
        self.map.get(&(pid, tag))
    }

    pub fn get_mut(&mut self, pid: i32, tag: u32) -> Option<&mut NativeSource> {
        self.map.get_mut(&(pid, tag))
    }

    /// The source `r` names, if it is still the one connected there.
    pub fn by_ref_mut(&mut self, r: &SourceRef) -> Option<&mut NativeSource> {
        self.map
            .get_mut(&(r.pid, r.tag))
            .filter(|s| s.serial == r.serial)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&(i32, u32), &NativeSource)> {
        self.map.iter()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Which window each app source's tree is (F46), as window id ->
/// (pid, tag).
///
/// A ring's source with a tree is the window the compositor says it is (its
/// `window_id`), whatever the tree or the window says about itself. A window
/// with one is never an interim source's; one with two is nobody's.
///
/// An interim source with a tree matches the compositor's window with
/// its pid and app id; when that pid has several windows of the app, its
/// root's name must equal exactly one of their titles. A source that
/// matches no window, or several, is not used, and neither is a window two
/// sources match: the bridge reads those windows.
pub fn window_sources(sources: &Sources, windows: &[CompWindow]) -> HashMap<u32, (i32, u32)> {
    let mut claims: HashMap<u32, Vec<(i32, u32)>> = HashMap::new();
    let with_tree = || sources.iter().filter(|(_, s)| !s.mirror.is_empty());
    for (&key, s) in with_tree() {
        if let Some(w) = windows
            .iter()
            .find(|w| Some(u64::from(w.id)) == s.window_id)
        {
            claims.entry(w.id).or_default().push(key);
        }
    }
    let by_ring: HashSet<u32> = claims.keys().copied().collect();
    for (&key, s) in with_tree() {
        if s.shell_surface.is_some() || s.is_ring() {
            continue;
        }
        let mine: Vec<&CompWindow> = windows
            .iter()
            .filter(|w| w.pid == s.pid && w.app_id == s.app_id)
            .collect();
        let chosen = match mine.as_slice() {
            [one] => Some(*one),
            [] => None,
            several => {
                let name = s.root_name().unwrap_or("");
                let mut named = several.iter().filter(|w| w.title == name);
                match (named.next(), named.next()) {
                    (Some(w), None) => Some(*w),
                    _ => None,
                }
            }
        };
        if let Some(w) = chosen.filter(|w| !by_ring.contains(&w.id)) {
            claims.entry(w.id).or_default().push(key);
        }
    }
    claims
        .into_iter()
        .filter_map(|(w, keys)| match keys.as_slice() {
            [one] => Some((w, *one)),
            _ => None,
        })
        .collect()
}

/// The shell's surfaces with a tree, as (key `shell.<surface>`, (pid,
/// tag)). They sit under the desktop root, not in a window (F15).
pub fn shell_sources(sources: &Sources) -> Vec<(String, (i32, u32))> {
    sources
        .iter()
        .filter(|(_, s)| !s.mirror.is_empty())
        .filter_map(|(&key, s)| {
            s.shell_surface
                .as_ref()
                .map(|name| (format!("{SHELL_KEY}{name}"), key))
        })
        .collect()
}

// ---- the listener -----------------------------------------------------------

/// The listening socket and its accept loop. Dropping it stops both and
/// removes the socket file if the file there is still the one it bound (a
/// helper started after it may hold the path by then).
pub struct Listener {
    path: PathBuf,
    /// The socket file it bound; None while it waits.
    bound: Arc<Mutex<Option<Arc<Pinned>>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Listener {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether it holds the socket (false while another helper does).
    pub fn bound(&self) -> bool {
        self.bound.lock().is_ok_and(|b| b.is_some())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
        let ours = lock_any(&self.bound).take();
        if let Some(pin) = ours {
            remove_if(&self.path, &pin);
        }
    }
}

/// A file, known by its device and inode, and held (Linux: an `O_PATH`
/// descriptor) so that number can't go to another file while it is held:
/// otherwise a socket removed and bound again in a moment often gets the
/// same inode number, and "still the same file" would be wrong.
pub struct Pinned {
    dev: u64,
    ino: u64,
    _held: Option<std::fs::File>,
}

impl Pinned {
    /// The file at `path` now (a link itself, not where it points).
    pub fn of(path: &Path) -> std::io::Result<Pinned> {
        use std::os::unix::fs::MetadataExt;
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::{FromRawFd, OwnedFd};
            use std::os::unix::ffi::OsStrExt;
            let c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
            // SAFETY: a valid C string; the descriptor is ours to own.
            let fd = unsafe {
                libc::open(
                    c.as_ptr(),
                    libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: just opened, owned by nobody else.
            let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
            let m = file.metadata()?;
            Ok(Pinned {
                dev: m.dev(),
                ino: m.ino(),
                _held: Some(file),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let m = std::fs::symlink_metadata(path)?;
            Ok(Pinned {
                dev: m.dev(),
                ino: m.ino(),
                _held: None,
            })
        }
    }

    /// Whether the file at `path` is this one.
    pub fn is_at(&self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).is_ok_and(|m| m.dev() == self.dev && m.ino() == self.ino)
    }
}

/// Removes the file at `path` only if it is still `pin` (another helper may
/// have put its own socket there since). True when the path is free now:
/// removed, or there was nothing.
pub fn remove_if(path: &Path, pin: &Pinned) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) if pin.is_at(path) => match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        },
        Ok(_) => false,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// How often a helper waiting for the socket tries again, and how often a
/// helper holding it checks that the file is still its own.
pub const RETRY: Duration = Duration::from_secs(3);
/// Full-queue answers in a row after which the socket is taken anyway: a
/// helper accepts all the time, so a queue that stays full is a squatter's.
pub const FULL_TRIES: u32 = 3;

/// Starts the listener if `config.pap_interim` is on (inside a tokio
/// runtime); Ok(None), touching nothing, when it is off. Its sources go to
/// `sources`; `peers` tells who connected.
///
/// The socket file is taken unless another helper (this same program, by
/// the peer check's rule) is serving it: a stale file, or one some other
/// program serves, is removed and bound again. While another helper serves
/// it (one shutting down), this one tries again every [`RETRY`]; a socket
/// whose queue stays full for [`FULL_TRIES`] tries is taken anyway. Once
/// bound, it checks every [`RETRY`] that the file is still its own, and
/// claims the path again if not.
pub fn listen(
    config: &PikkoConfig,
    sources: SharedSources,
    peers: Arc<dyn Peers>,
) -> std::io::Result<Option<Listener>> {
    listen_with(config, sources, peers, RETRY)
}

/// [`listen`], trying again every `retry`.
pub fn listen_with(
    config: &PikkoConfig,
    sources: SharedSources,
    peers: Arc<dyn Peers>,
    retry: Duration,
) -> std::io::Result<Option<Listener>> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if !config.pap_interim {
        return Ok(None);
    }
    let Some(runtime) = &config.runtime_dir else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no XDG_RUNTIME_DIR",
        ));
    };
    let path = runtime.join(SOCKET);
    let dir = path.parent().unwrap_or(runtime);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let bound = Arc::new(Mutex::new(None));
    let first = claim(&path, &*peers, false);
    if let Ok(Claim::Bound(_, pin)) = &first {
        *lock_any(&bound) = Some(pin.clone());
    }
    let task = tokio::spawn(serve_socket(
        path.clone(),
        first,
        retry,
        bound.clone(),
        Shared {
            sources,
            peers,
            allowed: AllowedExes::from(&config.interim_exes),
            gate: Arc::new(LogGate::default()),
        },
    ));
    Ok(Some(Listener { path, bound, task }))
}

/// What a connection needs besides itself.
#[derive(Clone)]
struct Shared {
    sources: SharedSources,
    peers: Arc<dyn Peers>,
    allowed: AllowedExes,
    gate: Arc<LogGate>,
}

enum Claim {
    /// Bound, with the socket file's inode.
    Bound(tokio::net::UnixListener, Arc<Pinned>),
    /// Another helper serves it.
    Held,
    /// Its queue is full: someone serves it, or stalls it on purpose.
    Full,
    /// The file changed while it was probed (another helper's, likely).
    Moved,
}

/// Takes the socket path unless another helper serves it (`take_full`:
/// a full queue doesn't count as one).
fn claim(path: &Path, peers: &dyn Peers, take_full: bool) -> std::io::Result<Claim> {
    use std::os::unix::fs::PermissionsExt;
    // The file as it is now, held until the end, so that "still the file
    // probed" can't be fooled by a new socket given the same inode number.
    let probed = match Pinned::of(path) {
        Ok(p) => Some(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if let Some(probed) = probed {
        match peers.probe(path) {
            Ok(s) => {
                let helper = match (peers.server(s.as_fd()), peers.me()) {
                    (Some((_, theirs)), Some(me)) => theirs == me,
                    _ => false,
                };
                if helper {
                    return Ok(Claim::Held);
                }
                // Some other program: it never gets the trees.
                eprintln!("pap interim: the socket was held by another program; taken back");
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if !take_full {
                    return Ok(Claim::Full);
                }
                eprintln!("pap interim: the socket's queue stayed full; taken back");
            }
            // Nobody serves it: a stale file.
            Err(_) => {}
        }
        // Only the file probed: another helper may have just bound its own.
        if !remove_if(path, &probed) {
            return Ok(Claim::Moved);
        }
    }
    let listener = tokio::net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let pin = Pinned::of(path)?;
    Ok(Claim::Bound(listener, Arc::new(pin)))
}

/// Waits for the socket if another helper holds it, then accepts, and
/// claims it again whenever the file there stops being its own.
async fn serve_socket(
    path: PathBuf,
    first: std::io::Result<Claim>,
    retry: Duration,
    bound: Arc<Mutex<Option<Arc<Pinned>>>>,
    shared: Shared,
) {
    let mut next = Some(first);
    loop {
        let (listener, pin) = wait_for_socket(&path, &mut next, retry, &shared).await;
        *lock_any(&bound) = Some(pin.clone());
        let mut checked = tokio::time::Instant::now();
        loop {
            if let Ok(r) = tokio::time::timeout(retry, listener.accept()).await {
                match r {
                    Ok((stream, _)) => {
                        tokio::spawn(serve_peer(stream, shared.clone()));
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
            if checked.elapsed() >= retry {
                checked = tokio::time::Instant::now();
                if !pin.is_at(&path) {
                    eprintln!("pap interim: the socket file was replaced; claiming it again");
                    break;
                }
            }
        }
        *lock_any(&bound) = None;
    }
}

/// Claims the socket every `retry` until it is this helper's.
async fn wait_for_socket(
    path: &Path,
    next: &mut Option<std::io::Result<Claim>>,
    retry: Duration,
    shared: &Shared,
) -> (tokio::net::UnixListener, Arc<Pinned>) {
    let mut said = false;
    let mut fulls = 0;
    loop {
        let c = match next.take() {
            Some(c) => c,
            None => claim(path, &*shared.peers, fulls >= FULL_TRIES),
        };
        match c {
            Ok(Claim::Bound(l, pin)) => {
                if said {
                    eprintln!("pap interim: the socket is this helper's now");
                }
                return (l, pin);
            }
            Ok(Claim::Full) => fulls += 1,
            Ok(Claim::Held | Claim::Moved) => {
                fulls = 0;
                if !said {
                    eprintln!("pap interim: another helper holds the socket; waiting for it");
                    said = true;
                }
            }
            Err(e) => {
                fulls = 0;
                if !said {
                    eprintln!("pap interim: the socket didn't start: {e}; trying again");
                    said = true;
                }
            }
        }
        tokio::time::sleep(retry).await;
    }
}

fn lock_any<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Messages read from one connection.
struct Inbox {
    read: OwnedReadHalf,
    asm: Reassembler,
    ready: VecDeque<(u32, Vec<u8>)>,
    buf: Box<[u8]>,
}

impl Inbox {
    /// The next message; None when the connection ends or breaks a rule.
    async fn next(&mut self) -> Option<(u32, Vec<u8>)> {
        while self.ready.is_empty() {
            let want = self.asm.want().min(self.buf.len());
            let n = self.read.read(&mut self.buf[..want]).await.ok()?;
            if n == 0 {
                return None;
            }
            self.ready.extend(self.asm.push(&self.buf[..n]).ok()?);
        }
        self.ready.pop_front()
    }
}

/// One connection, from the peer check to its end.
async fn serve_peer(stream: UnixStream, shared: Shared) {
    let Shared {
        sources,
        peers,
        allowed,
        gate,
    } = shared;
    let who = peers.peer(stream.as_fd());
    let kind = who
        .as_ref()
        .and_then(|(pid, exe)| allowed.kind_of(exe, |p| peers.stat(p)).map(|k| (*pid, k)));
    let Some((pid, kind)) = kind else {
        let key = who.map_or_else(|| PathBuf::from("?"), |(_, e)| e.path);
        if gate.allow(&key, std::time::Instant::now()) {
            eprintln!("pap interim: turned away a program that isn't a Plutos app");
        }
        return;
    };
    let (read, mut write) = stream.into_split();
    let mut inbox = Inbox {
        read,
        asm: Reassembler::new(MAX_MESSAGE),
        ready: VecDeque::new(),
        buf: vec![0u8; 16 * 1024].into_boxed_slice(),
    };
    // The surface says who it is first.
    let first = tokio::time::timeout(HELLO_WITHIN, inbox.next()).await;
    let Ok(Some((tag, payload))) = first else {
        return;
    };
    let name = match frame_of(&payload).map(|f| f.body) {
        Some(Body::Hello(h)) => hello_surface(kind, &h),
        _ => None,
    };
    let Some(name) = name else {
        eprintln!("pap interim: a surface that didn't say what it is was dropped");
        return;
    };
    let what = match &name {
        SurfaceName::App(id) => id.clone(),
        SurfaceName::Shell(s) => format!("shell {s}"),
    };
    let (invoke_tx, invoke_rx) = mpsc::channel(INVOKE_QUEUE);
    let added = lock(&sources).add(pid, tag, NativeSource::new(pid, name, invoke_tx));
    if !added {
        eprintln!("pap interim: {what} surface {tag} was dropped: taken, or too many surfaces");
        return;
    }
    eprintln!("pap interim: {what} surface {tag} connected");
    let (resync_tx, resync_rx) = mpsc::channel::<()>(1);
    let hello = message(tag, &hello_frame());
    let writer = tokio::spawn(async move {
        if let Some(h) = hello
            && write.write_all(&h).await.is_ok()
        {
            write_out(write, tag, invoke_rx, resync_rx).await;
        }
    });
    let why = read_in(&mut inbox, &sources, pid, tag, &resync_tx).await;
    writer.abort();
    // The source and its tree go; pending invokes end unanswered.
    lock(&sources).remove(pid, tag);
    eprintln!("pap interim: {what} surface {tag} {why}");
}

/// Reads frames into the source of (pid, tag) until the connection ends;
/// says how it ended.
async fn read_in(
    inbox: &mut Inbox,
    sources: &SharedSources,
    pid: i32,
    tag: u32,
    resync: &mpsc::Sender<()>,
) -> &'static str {
    // Asked for the whole tree and not had it yet: don't ask again.
    let mut asked = false;
    while let Some((t, payload)) = inbox.next().await {
        if t != tag {
            return "was dropped: a message for another surface";
        }
        let Some(frame) = frame_of(&payload) else {
            return "was dropped: a frame it couldn't read";
        };
        if matches!(frame.body, Body::Hello(_)) {
            return "was dropped: a second hello";
        }
        let taken = match lock(sources).get_mut(pid, tag) {
            Some(s) => s.take(&frame),
            None => return "was removed",
        };
        match taken {
            Taken::Applied(a) => {
                if asked && a.complete && matches!(frame.body, Body::Snapshot(_)) {
                    asked = false;
                }
            }
            Taken::OutOfStep(_) if !asked => {
                asked = true;
                let _ = resync.try_send(());
            }
            Taken::OutOfStep(_) => {}
        }
    }
    "closed"
}

/// Writes invokes, and asks for the whole tree when told to, until the
/// source goes.
async fn write_out(
    mut write: OwnedWriteHalf,
    tag: u32,
    mut invokes: mpsc::Receiver<pb::Invoke>,
    mut resync: mpsc::Receiver<()>,
) {
    loop {
        let payload = tokio::select! {
            inv = invokes.recv() => match inv {
                Some(inv) => inv.encode_to_vec(),
                None => return,
            },
            again = resync.recv() => match again {
                Some(()) => hello_frame(),
                None => return,
            },
        };
        let Some(m) = message(tag, &payload) else {
            continue;
        };
        if write.write_all(&m).await.is_err() {
            return;
        }
    }
}

fn lock(s: &SharedSources) -> std::sync::MutexGuard<'_, Sources> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}
