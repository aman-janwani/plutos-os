//! The stage 2 interim carrier, host side (Task 12): one surface's PAP
//! frames go to the input helper on `$XDG_RUNTIME_DIR/pikko/pap/interim.sock`
//! until the compositor carries them (stage 3; Task 22 deletes this file).
//! It lives here so both the app host and the shell use it (F14).
//!
//! - One [`InterimCarrier`] per surface, one connection each. Every message
//!   is `[u32 surface_tag][u32 len][payload]` (little endian, `len` at most
//!   [`MAX_MESSAGE`]); the tag is the carrier's own, the same on every
//!   message.
//! - The carrier speaks first: a `Hello` frame (the only place Hello frames
//!   are used, F48) whose features name the surface, `app_id=<id>` or
//!   `shell=<surface>`. The helper checks who connected (the installed
//!   `pikko-app` or `pikko-shell` only) and answers with its own Hello.
//!   The carrier checks first too: before it sends anything, the program
//!   serving the socket must be the installed `pikko-input-helper` of the
//!   same user ([`installed_helper`]); anything else is hung up on and
//!   asked again later, so a program squatting on the path gets no tree.
//! - Until that answer nothing is sent and the surface is not observed; with
//!   it the surface is observed (its pages snapshot their trees). A later
//!   Hello from the helper asks for everything again (observed goes off and
//!   on, so each page sends a fresh snapshot). Anything else from the
//!   helper is one `pb::Invoke` (it never starts with the frame magic).
//! - When the connection ends (the helper went, or broke a rule) the
//!   surface is no longer observed; the host tries again when the socket
//!   appears again, or shortly while it is still there
//!   ([`connect`](InterimCarrier::connect)). Dropping the carrier closes
//!   the connection, and the helper drops the surface's tree.
//! - Nothing blocks: connecting never waits (a helper with a full queue is
//!   asked again later), the socket is non-blocking; bytes the helper hasn't
//!   taken yet wait, up to [`MAX_QUEUED`], and past that the connection is
//!   dropped (the helper is stuck) and made again later, with the whole
//!   tree.
//!
//! The GLib side (watching the socket and its folder) is `crate::pap_interim`;
//! this file is plain std so it is tested without GTK.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pap_schema::{Body, HEADER_LEN, MAGIC, MAX_PART_BYTES, decode_frame, encode_frame, pb};
use prost::Message;

use super::Carrier;

/// The socket, under `$XDG_RUNTIME_DIR`.
pub const SOCKET: &str = "pikko/pap/interim.sock";
/// The tag and length before each message.
pub const PREFIX_LEN: usize = 8;
/// The longest message: one frame of the largest part.
pub const MAX_MESSAGE: usize = HEADER_LEN + MAX_PART_BYTES;
/// Bytes that may wait for the helper before the connection is dropped.
pub const MAX_QUEUED: usize = 16 * 1024 * 1024;
/// Where the helper is installed.
pub const HELPER_EXE: &str = "/usr/bin/pikko-input-helper";
/// What a surface's provider sends (its Hello).
pub const FEATURES: &[&str] = &["snapshot_parts", "text_delta"];

/// What a surface is, as its Hello says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterimSurface {
    /// An app window, with the app's id (`org.pikkoos.Notes`).
    App(String),
    /// A shell layer surface (`dock`, `menubar`, …).
    Shell(String),
}

/// `[tag][len][payload]`; None for a payload over [`MAX_MESSAGE`].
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

/// A message's length is over the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooBig;

/// Puts the helper's messages back together from reads of any size. It
/// holds at most one unfinished message (a length over the limit is an
/// error as soon as its prefix is in), so with reads of at most
/// [`want`](Self::want) bytes it never holds more than `PREFIX_LEN + max`.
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
        (PREFIX_LEN + prefix_len(&self.buf))
            .saturating_sub(self.buf.len())
            .max(1)
    }

    /// Bytes held for an unfinished message.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Takes `bytes`; returns the messages they finish, as (tag, payload),
    /// or Err when a length is over the limit.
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
                return Err(TooBig);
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

/// The connection and what waits on it.
struct Link {
    stream: Option<UnixStream>,
    /// Bytes not yet taken by the helper.
    out: VecDeque<u8>,
    inbox: Reassembler,
    /// The helper answered our Hello.
    ready: bool,
}

impl Default for Link {
    fn default() -> Link {
        Link {
            stream: None,
            out: VecDeque::new(),
            inbox: Reassembler::new(MAX_MESSAGE),
            ready: false,
        }
    }
}

/// What reached the surface, handed on once nothing is borrowed (a
/// callback may send frames straight back).
enum Event {
    Observed(bool),
    Invoke(pb::Invoke),
}

type Hook<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

/// One surface's link to the helper (see the module docs).
pub struct InterimCarrier {
    tag: u32,
    surface: InterimSurface,
    path: Option<PathBuf>,
    link: RefCell<Link>,
    /// Bumped on every connection made, so watches of an old one stop.
    generation: Cell<u64>,
    /// The last connect found the helper's queue full (it is there, and
    /// asked again shortly).
    busy: Cell<bool>,
    /// A watch for "the socket takes more" is set up.
    write_watch: Cell<bool>,
    on_invoke: Hook<pb::Invoke>,
    on_observed: Hook<bool>,
    /// Called when bytes wait for the socket (the host then calls
    /// [`writable`](InterimCarrier::writable) once it takes more).
    on_blocked: RefCell<Option<Rc<dyn Fn()>>>,
    /// Whether the program serving a new connection is the helper.
    server_ok: Box<dyn Fn(BorrowedFd<'_>) -> bool>,
}

impl InterimCarrier {
    /// The carrier of an app window's surface, at the session's socket.
    pub fn app(app_id: &str, tag: u32) -> InterimCarrier {
        InterimCarrier::at(socket_path(), InterimSurface::App(app_id.to_owned()), tag)
    }

    /// The carrier of a shell surface, at the session's socket.
    pub fn shell(surface: &str, tag: u32) -> InterimCarrier {
        InterimCarrier::at(
            socket_path(),
            InterimSurface::Shell(surface.to_owned()),
            tag,
        )
    }

    /// A carrier for the socket at `path` (None: there is none).
    pub fn at(path: Option<PathBuf>, surface: InterimSurface, tag: u32) -> InterimCarrier {
        InterimCarrier {
            tag,
            surface,
            path,
            link: RefCell::new(Link::default()),
            generation: Cell::new(0),
            busy: Cell::new(false),
            write_watch: Cell::new(false),
            on_invoke: RefCell::new(None),
            on_observed: RefCell::new(None),
            on_blocked: RefCell::new(None),
            server_ok: Box::new(installed_helper),
        }
    }

    /// The same carrier, taking a connection only when `ok` says its
    /// server is the helper (tests; the default is [`installed_helper`]).
    pub fn with_server_check(
        mut self,
        ok: impl Fn(BorrowedFd<'_>) -> bool + 'static,
    ) -> InterimCarrier {
        self.server_ok = Box::new(ok);
        self
    }

    pub fn tag(&self) -> u32 {
        self.tag
    }

    /// The socket it connects to (None: there is none).
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The last [`connect`](Self::connect) failed only because the
    /// helper's queue was full: the helper is there, so it is worth asking
    /// again soon (anything else waits for the socket to change).
    pub fn busy(&self) -> bool {
        self.busy.get()
    }

    /// Calls `f` when bytes wait for the socket to take more.
    pub fn set_blocked(&self, f: impl Fn() + 'static) {
        *self.on_blocked.borrow_mut() = Some(Rc::new(f));
    }

    /// Connects (if not connected) and says Hello. True when connected.
    pub fn connect(&self) -> bool {
        if self.is_connected() {
            return true;
        }
        let Some(path) = &self.path else {
            return false;
        };
        // Never waits: a helper with a full queue is asked again later.
        let stream = match connect_now(path) {
            Ok(s) => s,
            Err(e) => {
                self.busy.set(e.kind() == ErrorKind::WouldBlock);
                return false;
            }
        };
        self.busy.set(false);
        if !(self.server_ok)(stream.as_fd()) {
            // Not the helper: it gets nothing, not even the Hello.
            let _ = stream.shutdown(Shutdown::Both);
            return false;
        }
        let Some(hello) = message(self.tag, &self.hello()) else {
            return false;
        };
        {
            let mut l = self.link.borrow_mut();
            *l = Link {
                stream: Some(stream),
                ..Link::default()
            };
            l.out.extend(hello);
        }
        self.generation.set(self.generation.get() + 1);
        self.write_watch.set(false);
        self.flush_or_block();
        self.is_connected()
    }

    pub fn is_connected(&self) -> bool {
        self.link.borrow().stream.is_some()
    }

    /// Which connection this is (bumped on every one made).
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// A second handle on the connection's socket, for watching it.
    pub fn stream_clone(&self) -> Option<UnixStream> {
        self.link.borrow().stream.as_ref()?.try_clone().ok()
    }

    /// Starts a watch for "the socket takes more"; false if one runs.
    pub fn begin_write_watch(&self) -> bool {
        !self.write_watch.replace(true)
    }

    /// Reads what the helper sent and hands it on. False once the
    /// connection has ended.
    pub fn readable(&self) -> bool {
        let mut events = Vec::new();
        let alive = self.read_in(&mut events);
        if !alive {
            self.close(&mut events);
        }
        self.dispatch(events);
        alive
    }

    /// Writes what waits. True while bytes still wait (keep watching).
    pub fn writable(&self) -> bool {
        let mut events = Vec::new();
        let more = match self.flush() {
            Ok(more) => more,
            Err(()) => {
                self.close(&mut events);
                false
            }
        };
        if !more {
            self.write_watch.set(false);
        }
        self.dispatch(events);
        more
    }

    /// Ends the connection (the surface is then not observed).
    pub fn disconnect(&self) {
        let mut events = Vec::new();
        self.close(&mut events);
        self.dispatch(events);
    }

    fn hello(&self) -> Vec<u8> {
        let name = match &self.surface {
            InterimSurface::App(id) => format!("app_id={id}"),
            InterimSurface::Shell(s) => format!("shell={s}"),
        };
        let features = FEATURES
            .iter()
            .map(|f| (*f).to_owned())
            .chain([name])
            .collect();
        encode_frame(1, 0, &Body::Hello(pb::Hello { features }))
    }

    /// Reads until the socket has nothing more; false when it ended or the
    /// helper broke a rule.
    fn read_in(&self, events: &mut Vec<Event>) -> bool {
        let mut l = self.link.borrow_mut();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let want = l.inbox.want().min(buf.len());
            let Some(stream) = l.stream.as_mut() else {
                return false;
            };
            let n = match stream.read(&mut buf[..want]) {
                Ok(0) => return false,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return true,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            };
            let Ok(messages) = l.inbox.push(&buf[..n]) else {
                return false;
            };
            for (tag, payload) in messages {
                if tag != self.tag || !take(&mut l, &payload, events) {
                    return false;
                }
            }
        }
    }

    /// Writes what it can. Ok(true) while bytes still wait.
    fn flush(&self) -> Result<bool, ()> {
        let mut l = self.link.borrow_mut();
        let Link { stream, out, .. } = &mut *l;
        let Some(stream) = stream.as_mut() else {
            return Ok(false);
        };
        while !out.is_empty() {
            let (head, _) = out.as_slices();
            match stream.write(head) {
                Ok(0) => return Err(()),
                Ok(n) => {
                    out.drain(..n);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(true),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Err(()),
            }
        }
        Ok(false)
    }

    /// Flushes; if bytes still wait, asks the host to watch the socket.
    fn flush_or_block(&self) {
        match self.flush() {
            Ok(true) => {
                let f = self.on_blocked.borrow().clone();
                if let Some(f) = f {
                    f();
                }
            }
            Ok(false) => {}
            Err(()) => self.disconnect(),
        }
    }

    fn close(&self, events: &mut Vec<Event>) {
        let mut l = self.link.borrow_mut();
        if let Some(s) = l.stream.take() {
            // The helper sees the end even while a watch holds a copy.
            let _ = s.shutdown(Shutdown::Both);
        }
        if std::mem::take(&mut l.ready) {
            events.push(Event::Observed(false));
        }
        *l = Link::default();
        self.write_watch.set(false);
    }

    fn dispatch(&self, events: Vec<Event>) {
        for e in events {
            match e {
                Event::Observed(on) => {
                    let f = self.on_observed.borrow().clone();
                    if let Some(f) = f {
                        f(on);
                    }
                }
                Event::Invoke(inv) => {
                    let f = self.on_invoke.borrow().clone();
                    if let Some(f) = f {
                        f(inv);
                    }
                }
            }
        }
    }
}

/// One message from the helper: its Hello (observed; again: send
/// everything again), or an invoke once it has said hello. False for
/// anything else: the connection is dropped.
fn take(l: &mut Link, payload: &[u8], events: &mut Vec<Event>) -> bool {
    if payload.starts_with(&MAGIC) {
        let hello = decode_frame(payload, MAX_PART_BYTES).ok().filter(|f| {
            payload.len() == HEADER_LEN + f.header.body_len as usize
                && matches!(f.body, Body::Hello(_))
        });
        if hello.is_none() {
            return false;
        }
        if l.ready {
            events.push(Event::Observed(false));
        }
        l.ready = true;
        events.push(Event::Observed(true));
        return true;
    }
    if !l.ready {
        return false;
    }
    match pb::Invoke::decode(payload) {
        Ok(inv) => {
            events.push(Event::Invoke(inv));
            true
        }
        Err(_) => false,
    }
}

/// Whether the program serving the connection `fd` is the installed helper
/// of this user (Linux; elsewhere nothing is).
pub fn installed_helper(fd: BorrowedFd<'_>) -> bool {
    let want = helper_exe();
    is_helper(server_of(fd).as_ref(), &want, stat(&want))
}

/// The helper's path: [`HELPER_EXE`]; test builds may name another with
/// `PIKKO_PAP_HELPER_EXE` (absolute).
fn helper_exe() -> PathBuf {
    #[cfg(feature = "test-hooks")]
    if let Some(p) = std::env::var_os("PIKKO_PAP_HELPER_EXE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return p;
    }
    PathBuf::from(HELPER_EXE)
}

/// A program, as the kernel showed it: its path, device and inode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exe {
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
}

/// The server is the helper: the program it runs is at `want` and is the
/// file there now (`stat`: its device and inode), not one replaced since.
pub fn is_helper(server: Option<&Exe>, want: &Path, stat: Option<(u64, u64)>) -> bool {
    match (server, stat) {
        (Some(e), Some((dev, ino))) => e.path == want && e.dev == dev && e.ino == ino,
        _ => false,
    }
}

fn stat(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

/// The program serving the socket that `fd` reached, of this user, pinned
/// with a pidfd while its `/proc` entries are read.
///
/// `SO_PEERPIDFD` needs Linux 6.5; Plutos targets Ubuntu 26.04, whose kernel
/// has it, so without it no server is the helper (fail closed).
#[cfg(target_os = "linux")]
fn server_of(fd: BorrowedFd<'_>) -> Option<Exe> {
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
    // Still the same process: the pid wasn't reused while /proc was read.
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
    alive.then(|| Exe {
        path,
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

#[cfg(not(target_os = "linux"))]
fn server_of(_fd: BorrowedFd<'_>) -> Option<Exe> {
    None
}

/// Connects to `path` without waiting: a socket whose queue is full is an
/// error, not a wait. The connection is non-blocking.
pub fn connect_now(path: &Path) -> std::io::Result<UnixStream> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: a plain C struct, all zeroes is valid.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "socket path too long",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (d, b) in addr.sun_path.iter_mut().zip(bytes) {
        *d = *b as libc::c_char;
    }
    // SAFETY: socket calls on a descriptor we own; `addr` is valid.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let raw = fd.as_raw_fd();
        if libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fl = libc::fcntl(raw, libc::F_GETFL);
        if fl < 0 || libc::fcntl(raw, libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
        if libc::connect(raw, (&raw const addr).cast(), len) != 0 {
            let e = std::io::Error::last_os_error();
            // EINPROGRESS: not connected yet; as good as a full queue.
            return Err(if e.raw_os_error() == Some(libc::EINPROGRESS) {
                ErrorKind::WouldBlock.into()
            } else {
                e
            });
        }
        Ok(UnixStream::from(fd))
    }
}

/// `$XDG_RUNTIME_DIR/pikko/pap/interim.sock`, when the folder is an
/// absolute path.
pub fn socket_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(SOCKET))
}

impl Carrier for InterimCarrier {
    /// Sends one frame once the helper has said hello; before that it is
    /// dropped (the pages snapshot when they become observed).
    fn send(&self, frame: Vec<u8>) {
        let too_much = {
            let mut l = self.link.borrow_mut();
            if !l.ready {
                return;
            }
            let Some(m) = message(self.tag, &frame) else {
                // No surface frame is this big (the surface checks).
                return;
            };
            l.out.extend(m);
            l.out.len() > MAX_QUEUED
        };
        if too_much {
            eprintln!("pap: the helper isn't taking this surface's frames; reconnecting later");
            self.disconnect();
            return;
        }
        self.flush_or_block();
    }

    fn on_invoke(&self, f: Box<dyn Fn(pb::Invoke)>) {
        *self.on_invoke.borrow_mut() = Some(Rc::from(f));
    }

    fn on_observed(&self, f: Box<dyn Fn(bool)>) {
        *self.on_observed.borrow_mut() = Some(Rc::from(f));
    }
}

impl Drop for InterimCarrier {
    fn drop(&mut self) {
        if let Some(s) = self.link.get_mut().stream.take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    use pap_schema::{FrameKind, decode_frame};

    use super::*;

    /// A carrier that takes any server as the helper.
    fn trusted(path: Option<PathBuf>, surface: InterimSurface, tag: u32) -> InterimCarrier {
        InterimCarrier::at(path, surface, tag).with_server_check(|_| true)
    }

    fn listener(name: &str) -> (PathBuf, UnixListener) {
        let dir = std::env::temp_dir().join(format!("papc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("i.sock");
        let l = UnixListener::bind(&path).unwrap();
        (path, l)
    }

    /// Reads one message (blocking, with a timeout).
    fn read_message(s: &mut UnixStream) -> Option<(u32, Vec<u8>)> {
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut prefix = [0u8; PREFIX_LEN];
        s.read_exact(&mut prefix).ok()?;
        let tag = u32::from_le_bytes(prefix[..4].try_into().unwrap());
        let len = u32::from_le_bytes(prefix[4..].try_into().unwrap()) as usize;
        let mut body = vec![0; len];
        s.read_exact(&mut body).ok()?;
        Some((tag, body))
    }

    fn helper_hello() -> Vec<u8> {
        encode_frame(
            1,
            0,
            &Body::Hello(pb::Hello {
                features: vec!["snapshot_parts".into()],
            }),
        )
    }

    /// Calls `readable` until `done` holds (the socket is non-blocking).
    fn pump(c: &InterimCarrier, done: impl Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if !c.readable() {
                return done();
            }
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        done()
    }

    struct Seen {
        observed: Rc<RefCell<Vec<bool>>>,
        invokes: Rc<RefCell<Vec<u64>>>,
    }

    fn watch(c: &InterimCarrier) -> Seen {
        let observed: Rc<RefCell<Vec<bool>>> = Rc::default();
        let invokes: Rc<RefCell<Vec<u64>>> = Rc::default();
        let o = observed.clone();
        c.on_observed(Box::new(move |b| o.borrow_mut().push(b)));
        let i = invokes.clone();
        c.on_invoke(Box::new(move |inv| i.borrow_mut().push(inv.request_id)));
        Seen { observed, invokes }
    }

    #[test]
    fn hello_first_then_frames_tagged_and_invokes_back() {
        let (path, l) = listener("flow");
        let c = trusted(
            Some(path),
            InterimSurface::App("org.pikkoos.Notes".into()),
            9,
        );
        let seen = watch(&c);
        // Before the helper's hello nothing goes out.
        c.send(encode_frame(5, 4, &Body::Settle(pb::Settle { busy: true })));
        assert!(c.connect());
        let (mut h, _) = l.accept().unwrap();
        let (tag, first) = read_message(&mut h).unwrap();
        assert_eq!(tag, 9);
        let f = decode_frame(&first, MAX_PART_BYTES).unwrap();
        assert_eq!(f.header.kind, FrameKind::Hello as u16);
        let Body::Hello(hello) = f.body else { panic!() };
        assert!(
            hello
                .features
                .contains(&"app_id=org.pikkoos.Notes".to_string())
        );
        assert!(hello.features.contains(&"text_delta".to_string()));
        assert!(
            seen.observed.borrow().is_empty(),
            "not observed before the helper answers"
        );
        c.send(encode_frame(
            6,
            5,
            &Body::Settle(pb::Settle { busy: false }),
        ));

        // The helper's hello: observed; then frames go, tagged.
        h.write_all(&message(9, &helper_hello()).unwrap()).unwrap();
        assert!(pump(&c, || *seen.observed.borrow() == vec![true]));
        let frame = encode_frame(7, 0, &Body::Settle(pb::Settle { busy: true }));
        c.send(frame.clone());
        let (tag, got) = read_message(&mut h).unwrap();
        assert_eq!(
            (tag, got),
            (9, frame),
            "only frames after the hello, the earlier ones dropped"
        );

        // Invokes come back, split across reads.
        let inv = |id| {
            message(
                9,
                &pb::Invoke {
                    request_id: id,
                    action: 1,
                    ..Default::default()
                }
                .encode_to_vec(),
            )
            .unwrap()
        };
        let mut both = inv(7);
        both.extend(inv(8));
        for chunk in both.chunks(3) {
            h.write_all(chunk).unwrap();
            h.flush().unwrap();
            std::thread::sleep(Duration::from_millis(1));
            c.readable();
        }
        assert!(pump(&c, || *seen.invokes.borrow() == vec![7, 8]));

        // A second hello asks for everything again: observed off and on.
        h.write_all(&message(9, &helper_hello()).unwrap()).unwrap();
        assert!(pump(&c, || *seen.observed.borrow() == vec![true, false, true]));

        // The helper goes: not observed, and not connected.
        drop(h);
        assert!(pump(&c, || !c.is_connected()));
        assert_eq!(*seen.observed.borrow(), vec![true, false, true, false]);
    }

    #[test]
    fn a_rule_broken_by_the_helper_ends_the_connection() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("another tag", message(3, &helper_hello()).unwrap()),
            (
                "an invoke before hello",
                message(9, &pb::Invoke::default().encode_to_vec()).unwrap(),
            ),
            ("a length over the limit", {
                let mut m = 9u32.to_le_bytes().to_vec();
                m.extend((MAX_MESSAGE as u32 + 1).to_le_bytes());
                m
            }),
            (
                "a frame that isn't hello",
                message(
                    9,
                    &encode_frame(1, 0, &Body::Settle(pb::Settle { busy: true })),
                )
                .unwrap(),
            ),
        ];
        for (why, bytes) in cases {
            let (path, l) = listener("rule");
            let c = trusted(Some(path), InterimSurface::Shell("dock".into()), 9);
            let seen = watch(&c);
            assert!(c.connect());
            let (mut h, _) = l.accept().unwrap();
            let (_, hello) = read_message(&mut h).unwrap();
            let Body::Hello(hello) = decode_frame(&hello, MAX_PART_BYTES).unwrap().body else {
                panic!()
            };
            assert!(hello.features.contains(&"shell=dock".to_string()));
            h.write_all(&bytes).unwrap();
            assert!(pump(&c, || !c.is_connected()), "{why}");
            assert!(seen.invokes.borrow().is_empty(), "{why}");
            // The helper sees the end.
            let mut b = [0u8; 1];
            assert_eq!(h.read(&mut b).unwrap(), 0, "{why}");
        }
    }

    #[test]
    fn a_server_that_isnt_the_helper_gets_nothing() {
        let (path, l) = listener("squat");
        let helper = Rc::new(Cell::new(false));
        let asked = Rc::new(Cell::new(0));
        let (h2, a2) = (helper.clone(), asked.clone());
        let c = InterimCarrier::at(
            Some(path),
            InterimSurface::App("org.pikkoos.Notes".into()),
            4,
        )
        .with_server_check(move |_| {
            a2.set(a2.get() + 1);
            h2.get()
        });
        let seen = watch(&c);
        // A squatter: hung up on before a byte is sent, not even the Hello.
        assert!(!c.connect());
        assert_eq!(asked.get(), 1);
        assert!(!c.is_connected());
        let (mut squatter, _) = l.accept().unwrap();
        // (Some kernels refuse a timeout on a socket already hung up on.)
        let _ = squatter.set_read_timeout(Some(Duration::from_secs(2)));
        let mut got = Vec::new();
        squatter.read_to_end(&mut got).unwrap();
        assert!(got.is_empty(), "the squatter got {} bytes", got.len());
        c.send(encode_frame(1, 0, &Body::Settle(pb::Settle { busy: true })));
        assert!(seen.observed.borrow().is_empty());
        // Asked again later, once the helper serves it.
        helper.set(true);
        assert!(c.connect());
        let (mut h, _) = l.accept().unwrap();
        let (tag, first) = read_message(&mut h).unwrap();
        assert_eq!(tag, 4);
        assert_eq!(
            decode_frame(&first, MAX_PART_BYTES).unwrap().header.kind,
            FrameKind::Hello as u16
        );
    }

    #[test]
    fn the_helper_is_the_installed_file_itself() {
        let want = Path::new(HELPER_EXE);
        let exe = |path: &str, ino| Exe {
            path: path.into(),
            dev: 8,
            ino,
        };
        assert!(is_helper(Some(&exe(HELPER_EXE, 5)), want, Some((8, 5))));
        // Another program, or one squatting under another name.
        assert!(!is_helper(
            Some(&exe("/usr/bin/python3", 5)),
            want,
            Some((8, 5))
        ));
        assert!(!is_helper(
            Some(&exe("/tmp/pikko-input-helper", 5)),
            want,
            Some((8, 5))
        ));
        // The file was replaced since (an update, or a swap): not it.
        assert!(!is_helper(Some(&exe(HELPER_EXE, 5)), want, Some((8, 6))));
        assert!(!is_helper(Some(&exe(HELPER_EXE, 5)), want, Some((9, 5))));
        // Unknown server (another user, an old kernel), or no file.
        assert!(!is_helper(None, want, Some((8, 5))));
        assert!(!is_helper(Some(&exe(HELPER_EXE, 5)), want, None));
        // Off Linux, and for this test process, nothing is the helper.
        let (path, l) = listener("real");
        let s = connect_now(&path).unwrap();
        assert!(!installed_helper(s.as_fd()));
        drop(l);
    }

    /// Linux only: other kernels queue Unix connections without this limit.
    #[cfg(target_os = "linux")]
    #[test]
    fn connecting_never_waits_for_a_full_queue() {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;
        // A listener with the shortest queue, never accepting.
        let dir = std::env::temp_dir().join(format!("papc-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("i.sock");
        // SAFETY: plain socket calls on a descriptor we own.
        let _listener = unsafe {
            let fd = OwnedFd::from_raw_fd(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0));
            let mut addr: libc::sockaddr_un = std::mem::zeroed();
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
            for (d, b) in addr.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
                *d = *b as libc::c_char;
            }
            let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
            assert_eq!(libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), len), 0);
            assert_eq!(libc::listen(fd.as_raw_fd(), 0), 0);
            fd
        };
        let mut queued = Vec::new();
        while let Ok(s) = connect_now(&path) {
            queued.push(s);
            assert!(queued.len() < 64, "the queue never filled");
        }
        let c = trusted(Some(path), InterimSurface::Shell("dock".into()), 1);
        let start = Instant::now();
        assert!(!c.connect());
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn no_socket_means_no_connection_and_dropping_closes() {
        let c = trusted(None, InterimSurface::App("org.pikkoos.Notes".into()), 1);
        assert!(!c.connect());
        let (path, l) = listener("drop");
        let missing = path.with_file_name("none.sock");
        let c = trusted(
            Some(missing),
            InterimSurface::App("org.pikkoos.Notes".into()),
            1,
        );
        assert!(!c.connect());

        let c = trusted(
            Some(path),
            InterimSurface::App("org.pikkoos.Notes".into()),
            1,
        );
        assert!(c.connect());
        let generation = c.generation();
        let (mut h, _) = l.accept().unwrap();
        read_message(&mut h).unwrap();
        // A watch holding a copy of the socket doesn't keep it open.
        let copy = c.stream_clone().unwrap();
        drop(c);
        let mut b = [0u8; 1];
        h.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert_eq!(h.read(&mut b).unwrap(), 0, "the helper sees the end");
        drop(copy);
        assert!(generation >= 1);
    }

    #[test]
    fn a_helper_that_stops_reading_is_dropped_not_waited_for() {
        let (path, l) = listener("stuck");
        let c = trusted(
            Some(path),
            InterimSurface::App("org.pikkoos.Notes".into()),
            2,
        );
        let seen = watch(&c);
        let blocked = Rc::new(Cell::new(0));
        let b = blocked.clone();
        c.set_blocked(move || b.set(b.get() + 1));
        assert!(c.connect());
        let (mut h, _) = l.accept().unwrap();
        read_message(&mut h).unwrap();
        h.write_all(&message(2, &helper_hello()).unwrap()).unwrap();
        assert!(pump(&c, || *seen.observed.borrow() == vec![true]));
        // The helper never reads again: sends never block, and past the cap
        // the connection goes.
        let big = encode_frame(
            1,
            0,
            &Body::Hello(pb::Hello {
                features: vec!["x".repeat(60_000)],
            }),
        );
        let start = Instant::now();
        for _ in 0..(MAX_QUEUED / big.len() + 8) {
            c.send(big.clone());
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(blocked.get() > 0, "the host was asked to watch for room");
        assert!(!c.is_connected());
        assert_eq!(*seen.observed.borrow(), vec![true, false]);
    }

    #[test]
    fn reassembler_takes_any_split_and_caps_the_length() {
        let a = message(4, b"one").unwrap();
        let b = message(4, &[7u8; 300]).unwrap();
        let both: Vec<u8> = a.iter().chain(b.iter()).copied().collect();
        for chunk in [1, 2, 9, both.len()] {
            let mut r = Reassembler::new(MAX_MESSAGE);
            let mut got = Vec::new();
            for p in both.chunks(chunk) {
                got.extend(r.push(p).unwrap());
            }
            assert_eq!(got, vec![(4, b"one".to_vec()), (4, vec![7u8; 300])]);
        }
        let mut r = Reassembler::new(10);
        let mut big = 1u32.to_le_bytes().to_vec();
        big.extend(11u32.to_le_bytes());
        assert!(r.push(&big).is_err());
        assert_eq!(r.buffered(), 0);
    }
}
