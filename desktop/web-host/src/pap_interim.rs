//! The stage 2 interim carrier on GTK's main loop (Task 12). The carrier
//! itself (`pap::interim`) is plain std; this watches its connection,
//! flushes it when it takes more, and connects when the helper's socket
//! appears. The helper and its socket come and go with agentd's sessions,
//! and exist only while `[pap] interim` is on (off by default), so most of
//! the time there is no socket: then nothing here wakes on a timer. A
//! `gio::FileMonitor` watches the socket's folder (or, while that doesn't
//! exist yet, its nearest folder that does) and the carriers connect when
//! the socket appears. A connection that ends waits the same way; only
//! while the socket is there but won't take a connection (a full queue, or
//! a helper that just dropped us) is it asked again after [`RETRY`].
//! Task 22 deletes this with the carrier.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;

use crate::pap::InterimCarrier;

/// How soon a carrier asks again while the socket is there but didn't take
/// its connection.
pub const RETRY: Duration = Duration::from_secs(2);

/// What waits for one socket while a carrier of it isn't connected.
struct Watch {
    socket: PathBuf,
    /// The folder watched: the socket's, or its nearest that exists.
    dir: PathBuf,
    monitor: gio::FileMonitor,
    /// The one-shot retry, while the socket is there but refused us.
    retry: Option<glib::SourceId>,
}

thread_local! {
    static CARRIERS: RefCell<Vec<Weak<InterimCarrier>>> = const { RefCell::new(Vec::new()) };
    static NEXT_TAG: Cell<u32> = const { Cell::new(1) };
    static WATCHES: RefCell<Vec<Watch>> = const { RefCell::new(Vec::new()) };
    /// Timeout sources armed and not yet run (tests read it).
    static TIMERS: Cell<usize> = const { Cell::new(0) };
    /// How many times `wake` ran (tests read it).
    static WAKES: Cell<usize> = const { Cell::new(0) };
}

/// The carrier of one app window's surface (`app_id` as the compositor
/// knows the window). Dropping the last `Rc` closes its connection.
pub fn app_carrier(app_id: &str) -> Rc<InterimCarrier> {
    start(InterimCarrier::app(app_id, next_tag()))
}

/// The carrier of one shell surface (`dock`, `menubar`, …).
pub fn shell_carrier(surface: &str) -> Rc<InterimCarrier> {
    start(InterimCarrier::shell(surface, next_tag()))
}

/// Tags are unique in this process.
fn next_tag() -> u32 {
    NEXT_TAG.with(|t| {
        let tag = t.get();
        t.set(tag.wrapping_add(1).max(1));
        tag
    })
}

fn start(carrier: InterimCarrier) -> Rc<InterimCarrier> {
    let c = Rc::new(carrier);
    let weak = Rc::downgrade(&c);
    c.set_blocked(move || {
        if let Some(c) = weak.upgrade() {
            watch_writes(&c);
        }
    });
    CARRIERS.with(|l| l.borrow_mut().push(Rc::downgrade(&c)));
    if let Some(socket) = c.path().map(Path::to_path_buf) {
        wake(&socket, Why::Start);
    }
    c
}

/// Why a socket's carriers are looked at again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// A carrier started.
    Start,
    /// The watched folder changed (the socket may have appeared).
    Folder,
    /// A connection ended.
    Dropped,
    /// A retry came due.
    Retry,
}

/// The live carriers of `socket` with no connection.
fn waiting(socket: &Path) -> Vec<Rc<InterimCarrier>> {
    CARRIERS.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|w| w.strong_count() > 0);
        l.iter()
            .filter_map(Weak::upgrade)
            .filter(|c| c.path() == Some(socket) && !c.is_connected())
            .collect()
    })
}

/// Something about `socket` may have changed: connects the carriers
/// waiting for it if the socket is there, and keeps a watch while any still
/// waits. No timer runs while the socket is absent. While it is there but
/// a connection failed, it is asked again once after [`RETRY`]: a full
/// queue each time; a socket that just appeared once more (it may be bound
/// but not yet listening); after a connection ended, never at once (a
/// helper that keeps dropping us is never asked in a tight loop). A stale
/// socket that refuses then waits for its folder to change.
fn wake(socket: &Path, why: Why) {
    WAKES.with(|w| w.set(w.get() + 1));
    if waiting(socket).is_empty() {
        unwatch(socket);
        return;
    }
    // The watch first, so nothing that happens from here on is missed.
    watch_folder(socket);
    if !socket.exists() {
        return;
    }
    let mut dropped = why == Why::Dropped;
    if !dropped {
        for c in waiting(socket) {
            dropped |= try_connect(&c);
        }
    }
    let left = waiting(socket);
    if left.is_empty() {
        unwatch(socket);
    } else if dropped || why == Why::Folder || left.iter().any(|c| c.busy()) {
        arm_retry(socket);
    }
}

/// The folder `socket` would be in if it existed: its own, or the nearest
/// one above it that exists.
fn nearest_folder(socket: &Path) -> Option<PathBuf> {
    socket
        .ancestors()
        .skip(1)
        .find(|d| d.is_dir())
        .map(Path::to_path_buf)
}

/// Watches the nearest folder of `socket` that exists, moving the watch
/// down (or up) when that changes.
fn watch_folder(socket: &Path) {
    // A folder made between finding it and watching its parent is found
    // by looking again once the watch is up.
    for _ in 0..socket.components().count() {
        let Some(dir) = nearest_folder(socket) else {
            return;
        };
        let current = WATCHES.with(|w| {
            w.borrow()
                .iter()
                .find(|w| w.socket == socket)
                .map(|w| w.dir.clone())
        });
        if current.as_deref() == Some(dir.as_path()) {
            return;
        }
        let monitor = match gio::File::for_path(&dir)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("pap: can't watch for the helper's socket: {e}");
                return;
            }
        };
        let s = socket.to_path_buf();
        monitor.connect_changed(move |_, _, _, _| wake(&s, Why::Folder));
        let old = WATCHES.with(|w| {
            let mut w = w.borrow_mut();
            match w.iter_mut().find(|w| w.socket == socket) {
                Some(w) => {
                    w.dir = dir.clone();
                    Some(std::mem::replace(&mut w.monitor, monitor))
                }
                None => {
                    w.push(Watch {
                        socket: socket.to_path_buf(),
                        dir: dir.clone(),
                        monitor,
                        retry: None,
                    });
                    None
                }
            }
        });
        if let Some(old) = old {
            old.cancel();
        }
        if nearest_folder(socket).as_deref() == Some(dir.as_path()) {
            return;
        }
    }
}

/// Nothing waits for `socket` any more: its watch and retry go.
fn unwatch(socket: &Path) {
    let gone = WATCHES.with(|w| {
        let mut w = w.borrow_mut();
        let at = w.iter().position(|w| w.socket == socket)?;
        Some(w.remove(at))
    });
    if let Some(mut w) = gone {
        w.monitor.cancel();
        if let Some(id) = w.retry.take() {
            id.remove();
            TIMERS.with(|t| t.set(t.get() - 1));
        }
    }
}

/// Asks the carriers of `socket` again after [`RETRY`], once.
fn arm_retry(socket: &Path) {
    let armed = WATCHES.with(|w| {
        w.borrow()
            .iter()
            .find(|w| w.socket == socket)
            .is_none_or(|w| w.retry.is_some())
    });
    if armed {
        return;
    }
    let s = socket.to_path_buf();
    let id = glib::timeout_add_local_once(RETRY, move || {
        TIMERS.with(|t| t.set(t.get() - 1));
        WATCHES.with(|w| {
            if let Some(w) = w.borrow_mut().iter_mut().find(|w| w.socket == s) {
                w.retry = None;
            }
        });
        wake(&s, Why::Retry);
    });
    TIMERS.with(|t| t.set(t.get() + 1));
    WATCHES.with(|w| {
        if let Some(w) = w.borrow_mut().iter_mut().find(|w| w.socket == socket) {
            w.retry = Some(id);
        }
    });
}

/// Connects if it can, and watches the new connection for the helper's
/// messages. When it ends, the carrier waits for the socket again. True
/// when a connection was made and had to be dropped at once.
fn try_connect(c: &Rc<InterimCarrier>) -> bool {
    if c.is_connected() || !c.connect() {
        return false;
    }
    let Some(socket) = gio_socket(c) else {
        c.disconnect();
        return true;
    };
    let generation = c.generation();
    let weak = Rc::downgrade(c);
    let source = gio::prelude::SocketExtManual::create_source(
        &socket,
        glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR,
        None::<&gio::Cancellable>,
        None,
        glib::Priority::DEFAULT,
        move |_, _| {
            let Some(c) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if c.generation() != generation {
                // A newer connection has its own watch.
                return glib::ControlFlow::Break;
            }
            if c.readable() {
                return glib::ControlFlow::Continue;
            }
            if let Some(path) = c.path().map(Path::to_path_buf) {
                drop(c);
                wake(&path, Why::Dropped);
            }
            glib::ControlFlow::Break
        },
    );
    source.attach(None);
    false
}

/// Flushes the connection whenever it takes more, until nothing waits.
fn watch_writes(c: &Rc<InterimCarrier>) {
    if !c.begin_write_watch() {
        return;
    }
    let Some(socket) = gio_socket(c) else {
        c.disconnect();
        return;
    };
    let generation = c.generation();
    let weak = Rc::downgrade(c);
    let source = gio::prelude::SocketExtManual::create_source(
        &socket,
        glib::IOCondition::OUT | glib::IOCondition::HUP | glib::IOCondition::ERR,
        None::<&gio::Cancellable>,
        None,
        glib::Priority::DEFAULT,
        move |_, _| match weak.upgrade() {
            Some(c) if c.generation() == generation && c.writable() => glib::ControlFlow::Continue,
            _ => glib::ControlFlow::Break,
        },
    );
    source.attach(None);
}

/// A GLib socket on a copy of the connection's descriptor (the watch owns
/// the copy; the carrier shuts the connection itself down when it ends).
fn gio_socket(c: &InterimCarrier) -> Option<gio::Socket> {
    let stream = c.stream_clone()?;
    gio::Socket::from_fd(stream.into()).ok()
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::time::Instant;

    use super::*;
    use crate::pap::interim::InterimSurface;

    /// Runs the default main context until `done` holds (at most 5 s).
    fn pump(what: &str, done: impl Fn() -> bool) {
        let ctx = glib::MainContext::default();
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            if !ctx.iteration(false) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// Runs the default main context for `d`; how many times the carriers
    /// were woken meanwhile (by a timer or the folder watch).
    fn idle_for(d: Duration) -> usize {
        let ctx = glib::MainContext::default();
        let before = WAKES.with(Cell::get);
        let end = Instant::now() + d;
        while Instant::now() < end {
            if !ctx.iteration(false) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        WAKES.with(Cell::get) - before
    }

    fn watched(socket: &Path) -> Option<PathBuf> {
        WATCHES.with(|w| {
            w.borrow()
                .iter()
                .find(|w| w.socket == socket)
                .map(|w| w.dir.clone())
        })
    }

    fn timers() -> usize {
        TIMERS.with(Cell::get)
    }

    /// Accepts the carrier's connection and reads its Hello.
    fn accept_hello(l: &UnixListener) -> UnixStream {
        l.set_nonblocking(true).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let (mut s, _) = loop {
            match l.accept() {
                Ok(a) => break a,
                Err(_) if Instant::now() < end => {
                    glib::MainContext::default().iteration(false);
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("no connection: {e}"),
            }
        };
        s.set_nonblocking(false).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut prefix = [0u8; 8];
        s.read_exact(&mut prefix).unwrap();
        s
    }

    /// No socket, no timer: the carrier waits on a folder watch, and wakes
    /// for nothing until the socket appears; it connects then, and when the
    /// helper goes it waits on the watch again.
    #[test]
    fn no_timers_while_the_socket_is_absent() {
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("the default main context");
        let base = std::env::temp_dir().join(format!("papw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let socket = base.join("pikko/pap/interim.sock");
        let c = start(
            InterimCarrier::at(
                Some(socket.clone()),
                InterimSurface::App("org.pikkoos.Notes".into()),
                3,
            )
            .with_server_check(|_| true),
        );
        assert!(!c.is_connected());
        assert_eq!(timers(), 0, "no timeout source while the socket is absent");
        assert_eq!(watched(&socket).as_deref(), Some(base.as_path()));
        assert_eq!(idle_for(Duration::from_millis(500)), 0, "nothing wakes");

        // The folders appear: the watch moves down to the socket's own.
        let dir = socket.parent().unwrap();
        std::fs::create_dir_all(dir).unwrap();
        pump("the watch to move", || {
            watched(&socket).as_deref() == Some(dir)
        });
        assert!(!c.is_connected());
        assert_eq!(timers(), 0);

        // The socket appears: it connects, and nothing waits any more.
        let l = UnixListener::bind(&socket).unwrap();
        pump("the carrier to connect", || c.is_connected());
        let conn = accept_hello(&l);
        assert_eq!(watched(&socket), None, "no watch while connected");
        assert_eq!(timers(), 0);

        // The helper goes (its socket with it): back to the watch, no timer.
        std::fs::remove_file(&socket).unwrap();
        drop(l);
        drop(conn);
        pump("the carrier to notice", || !c.is_connected());
        pump("the watch again", || {
            watched(&socket).as_deref() == Some(dir)
        });
        assert_eq!(timers(), 0, "no timeout source while the socket is absent");
        assert_eq!(idle_for(Duration::from_millis(300)), 0, "nothing wakes");

        // It comes back: connected again.
        let l = UnixListener::bind(&socket).unwrap();
        pump("the carrier to connect again", || c.is_connected());
        let conn = accept_hello(&l);
        assert_eq!(watched(&socket), None);

        // A carrier dropped while waiting leaves no watch behind.
        drop(conn);
        drop(l);
        std::fs::remove_file(&socket).unwrap();
        pump("the carrier to notice", || !c.is_connected());
        drop(c);
        std::fs::write(base.join("pikko/pap/other"), b"").unwrap();
        pump("the watch to go", || watched(&socket).is_none());
        assert_eq!(timers(), 0);
        let _ = std::fs::remove_dir_all(&base);
    }
}
