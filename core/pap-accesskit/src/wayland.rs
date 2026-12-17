//! An AccessKit app's tree on its Wayland window, for Plutos's reader
//! (`plutos_agent_v1`).
//!
//! [`PapAdapter`] is what an AccessKit platform adapter is elsewhere: the app
//! makes one per window and gives it every [`TreeUpdate`]. It makes the
//! window's scene and ring on the app's own Wayland connection, and hears
//! whether someone reads, and invokes, on a queue of its own, from a thread
//! of its own (`pap-accesskit`). The app's handlers are called from that
//! thread, as AccessKit's adapters do on other platforms, so they must not
//! wait for the app's own thread: they hand the request over and return.
//!
//! That thread never reads the socket: the app's own loop does, and what it
//! reads for the adapter's queue wakes the thread. (A second reader would
//! take replies the app waits for, such as a roundtrip's, and leave the app
//! asleep on a socket with nothing more to read.)
//!
//! # Which picture a tree belongs to
//!
//! `plutos_agent_scene_v1.commit(seq)` says "the frames up to seq are what
//! the surface's next commit shows". The adapter sends it as soon as frames
//! are written, and an app updates its tree before it draws what changed,
//! so the app's own next surface commit carries it, with the picture that
//! goes with it. An app that draws nothing (an action that changed what
//! nobody sees, or the whole tree sent again to a new reader) would leave the
//! reader waiting, so [`COMMIT_AFTER`] after frames were written the adapter
//! commits the surface itself, with nothing of its own on it. That commit
//! assumes what toolkits do: they set a frame's buffer, damage and the rest
//! and commit it at once, so nothing the app set is pending between its
//! commits. A tree may then be ahead of its picture when the app takes
//! longer than [`COMMIT_AFTER`] to draw.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use pap_schema::ring::{MAX_RING_BYTES, MIN_RING_BYTES};
use pap_schema::{DEFAULT_RING_BYTES, pb};
use pikko_wl_protocols::plutos_agent::client::plutos_agent_provider_v1::PlutosAgentProviderV1;
use pikko_wl_protocols::plutos_agent::client::plutos_agent_scene_v1::{self, PlutosAgentSceneV1};
use prost::Message;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};

use crate::ring::RingTransport;
use crate::{NoVerbs, Provider, VerbHandler};

/// The environment variable with the ring's size in bytes: a power of two
/// from 128 KiB to 4 MiB. Anything else is ignored, and it is
/// `pap_schema::DEFAULT_RING_BYTES`.
pub const RING_BYTES_VAR: &str = "PLUTOS_PAP_RING_BYTES";
/// What this provider sends (the scene's `hello`).
const FEATURES: &str = "text_delta,snapshot_parts";
/// How soon frames that found no room are tried again: about a frame.
const RETRY: Duration = Duration::from_millis(16);
/// How long after frames were written the adapter commits the surface
/// itself (see the module docs).
pub const COMMIT_AFTER: Duration = Duration::from_millis(100);

/// The size of the ring, given what [`RING_BYTES_VAR`] holds.
fn ring_bytes(var: Option<&str>) -> usize {
    var.and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| n.is_power_of_two() && (MIN_RING_BYTES..=MAX_RING_BYTES).contains(n))
        .unwrap_or(DEFAULT_RING_BYTES)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// One window's tree, from an AccessKit app to Plutos's reader. See the
/// module docs.
pub struct PapAdapter {
    live: Option<Live>,
}

impl PapAdapter {
    /// The adapter of the window whose `wl_surface` is `surface`, on the
    /// app's connection `conn`. The surface must have its `xdg_toplevel`
    /// role already. The app is asked for its whole tree at once
    /// (`activation`); `actions` runs what a reader asks.
    ///
    /// Where the compositor has no `plutos_agent_provider_v1` (not Plutos),
    /// or the ring can't be made, the adapter does nothing, and never asks
    /// the app for an update.
    pub fn new(
        surface: WlSurface,
        conn: &Connection,
        activation: impl ActivationHandler + Send + 'static,
        actions: impl ActionHandler + Send + 'static,
    ) -> PapAdapter {
        PapAdapter {
            live: Live::start(surface, conn, Box::new(activation), Box::new(actions)).ok(),
        }
    }

    /// Whether the adapter publishes the tree (see [`new`](Self::new)).
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// Asks `f` for an update and sends what it changes to the reader, if
    /// there is one. `f` is asked whether or not someone reads (the crate
    /// docs say why). A broken update takes the reader's tree away until a
    /// whole one comes, as [`Provider`] says.
    pub fn update_if_active(&mut self, f: impl FnOnce() -> TreeUpdate) {
        let Some(live) = &self.live else {
            return;
        };
        let mut s = live.lock();
        let _ = s.provider.update_if_active(f);
        s.settle(Instant::now());
        let busy = s.commit_at.is_some() || s.provider.transport().waiting();
        drop(s);
        let _ = live.conn.flush();
        if busy {
            live.wake.ring();
        }
    }

    /// The app's own verbs, and what runs them: see
    /// [`Provider::set_verbs`]. The handler is called from the adapter's
    /// thread.
    pub fn set_verbs(
        &mut self,
        verbs: Vec<pap_tree::Action>,
        handler: impl VerbHandler + Send + 'static,
    ) {
        let Some(live) = &self.live else {
            return;
        };
        let mut s = live.lock();
        s.verbs = Some(Box::new(handler));
        let _ = s.provider.set_verbs(verbs);
        s.settle(Instant::now());
        drop(s);
        let _ = live.conn.flush();
        live.wake.ring();
    }

    /// How many of AccessKit's pixels one surface point has: see
    /// [`Provider::set_scale`].
    pub fn set_scale(&mut self, scale: f64) {
        let Some(live) = &self.live else {
            return;
        };
        let mut s = live.lock();
        let _ = s.provider.set_scale(scale);
        s.settle(Instant::now());
        drop(s);
        let _ = live.conn.flush();
        live.wake.ring();
    }
}

impl Drop for PapAdapter {
    fn drop(&mut self) {
        let Some(mut live) = self.live.take() else {
            return;
        };
        live.stop.store(true, Ordering::Release);
        live.wake.ring();
        if let Some(t) = live.thread.take() {
            let _ = t.join();
        }
        live.lock().scene.destroy();
        live.agent.destroy();
        let _ = live.conn.flush();
    }
}

/// An adapter that publishes.
struct Live {
    shared: Arc<Mutex<Shared>>,
    conn: Connection,
    agent: PlutosAgentProviderV1,
    wake: Arc<Wake>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// The ring's fds, as sent: kept open for the adapter's life.
    _fds: (OwnedFd, OwnedFd),
}

impl Live {
    fn start(
        surface: WlSurface,
        conn: &Connection,
        mut activation: Box<dyn ActivationHandler + Send>,
        actions: Box<dyn ActionHandler + Send>,
    ) -> Result<Live, String> {
        let (globals, queue) = registry_queue_init::<Heard>(conn).map_err(|e| e.to_string())?;
        let qh: QueueHandle<Heard> = queue.handle();
        let agent: PlutosAgentProviderV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| "no plutos_agent_provider_v1".to_string())?;
        let size = ring_bytes(std::env::var(RING_BYTES_VAR).ok().as_deref());
        let (transport, memfd, wake_fd) =
            RingTransport::create(size).map_err(|e| format!("ring: {e}"))?;
        let wake = Arc::new(Wake::new().map_err(|e| format!("eventfd: {e}"))?);
        let scene = agent.get_scene(&surface, &qh, ());
        scene.hello(FEATURES.to_string());
        scene.set_ring(memfd.as_fd(), wake_fd.as_fd(), size as u32);
        let _ = conn.flush();

        let mut provider = Provider::new(transport);
        // Nobody reads yet: this only keeps the tree.
        let _ = provider.start(&mut *activation);
        let shared = Arc::new(Mutex::new(Shared {
            provider,
            activation,
            actions,
            verbs: None,
            scene,
            surface,
            committed: 0,
            commit_at: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("pap-accesskit".into())
            .spawn({
                let (conn, shared, wake, stop) =
                    (conn.clone(), shared.clone(), wake.clone(), stop.clone());
                move || serve(queue, &conn, &shared, wake, &stop)
            })
            .map_err(|e| format!("thread: {e}"))?;
        Ok(Live {
            shared,
            conn: conn.clone(),
            agent,
            wake,
            stop,
            thread: Some(thread),
            _fds: (memfd, wake_fd),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // A handler that panicked leaves the provider as it was.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the app's thread and the adapter's share.
struct Shared {
    provider: Provider<RingTransport>,
    activation: Box<dyn ActivationHandler + Send>,
    actions: Box<dyn ActionHandler + Send>,
    verbs: Option<Box<dyn VerbHandler + Send>>,
    scene: PlutosAgentSceneV1,
    surface: WlSurface,
    /// The last seq given to `scene.commit`.
    committed: u64,
    /// When the adapter commits the surface itself, if it is to.
    commit_at: Option<Instant>,
}

impl Shared {
    /// Acts on what the compositor said. Returns how long the adapter's
    /// thread may wait before it has to look again.
    fn heard(&mut self, heard: &mut Heard) -> Option<Duration> {
        let now = unix_ms();
        for on in heard.observed.drain(..) {
            match (on, self.provider.is_active()) {
                (true, false) => {
                    self.provider.transport_mut().clear();
                    let _ = self.provider.activate(&mut *self.activation);
                }
                (false, true) => {
                    self.provider.deactivate();
                    self.provider.transport_mut().clear();
                }
                // The readers' features changed; none of them is the
                // provider's business.
                _ => {}
            }
        }
        for payload in heard.invokes.drain(..) {
            let Ok(inv) = pb::Invoke::decode(payload.as_slice()) else {
                continue;
            };
            match &mut self.verbs {
                Some(v) => self
                    .provider
                    .invoke_with(&inv, now, &mut *self.actions, &mut **v),
                None => self
                    .provider
                    .invoke_with(&inv, now, &mut *self.actions, &mut NoVerbs),
            }
        }
        let answer_due = self.provider.poll(unix_ms());
        self.provider.transport_mut().flush();
        let at = Instant::now();
        self.settle(at);

        let mut next: Option<Duration> = None;
        let mut sooner = |d: Duration| next = Some(next.map_or(d, |n| n.min(d)));
        if let Some(due) = answer_due {
            sooner(Duration::from_millis(due.saturating_sub(unix_ms())));
        }
        if self.provider.transport().waiting() {
            sooner(RETRY);
        }
        if let Some(c) = self.commit_at {
            sooner(c.saturating_duration_since(at));
        }
        next
    }

    /// After frames went to the ring: what it lost goes again, and what it
    /// wrote is committed.
    fn settle(&mut self, now: Instant) {
        // A whole tree waits for room rather than be lost, so one round
        // does it; more is only a guard.
        for _ in 0..4 {
            if !self.provider.transport_mut().take_lost() {
                break;
            }
            let answers = self.provider.transport_mut().take_lost_answers();
            let _ = self.provider.resync();
            for a in answers {
                self.provider.resend_answer(a);
            }
        }
        let written = self.provider.transport().written();
        if written > self.committed {
            self.committed = written;
            self.scene.commit((written >> 32) as u32, written as u32);
            self.commit_at.get_or_insert(now + COMMIT_AFTER);
        }
        if self.commit_at.is_some_and(|at| at <= now) {
            self.commit_at = None;
            self.surface.commit();
        }
    }
}

/// The adapter's thread: waits for the compositor, the app or a timer, and
/// acts, until the adapter goes or the connection does.
fn serve(
    mut queue: EventQueue<Heard>,
    conn: &Connection,
    shared: &Mutex<Shared>,
    wake: Arc<Wake>,
    stop: &AtomicBool,
) {
    let mut heard = Heard::default();
    let mut timeout = None;
    let waker = Waker::from(wake.clone());
    while !stop.load(Ordering::Acquire) {
        if !wait(&mut queue, &mut heard, &waker, &wake, timeout) {
            return;
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        timeout = lock(shared).heard(&mut heard);
        let _ = conn.flush();
    }
}

/// Waits for events on the adapter's queue (which the app's loop reads), a
/// wake, or `timeout`. False when the connection is gone.
fn wait(
    queue: &mut EventQueue<Heard>,
    heard: &mut Heard,
    waker: &Waker,
    wake: &Wake,
    timeout: Option<Duration>,
) -> bool {
    if !dispatch(queue, heard, waker) {
        return false;
    }
    if !heard.is_empty() {
        return true;
    }
    let mut fds = [libc::pollfd {
        fd: wake.0.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }];
    let ms = timeout.map_or(-1, |d| {
        libc::c_int::try_from(d.as_millis()).unwrap_or(libc::c_int::MAX)
    });
    // SAFETY: one valid pollfd, for at most `ms` ms.
    if unsafe { libc::poll(fds.as_mut_ptr(), 1, ms) } > 0 {
        wake.take();
    }
    dispatch(queue, heard, waker)
}

/// Handles what is on the adapter's queue, and has `waker` woken when more
/// comes. False when the connection is gone.
fn dispatch(queue: &mut EventQueue<Heard>, heard: &mut Heard, waker: &Waker) -> bool {
    let mut cx = Context::from_waker(waker);
    match queue.poll_dispatch_pending(&mut cx, heard) {
        Poll::Pending => true,
        Poll::Ready(Err(_)) => false,
        Poll::Ready(Ok(never)) => match never {},
    }
}

/// What the compositor said, not yet acted on.
#[derive(Default)]
struct Heard {
    observed: Vec<bool>,
    invokes: Vec<Vec<u8>>,
}

impl Heard {
    fn is_empty(&self) -> bool {
        self.observed.is_empty() && self.invokes.is_empty()
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Heard {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Heard: ignore PlutosAgentProviderV1);

impl Dispatch<PlutosAgentSceneV1, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &PlutosAgentSceneV1,
        event: plutos_agent_scene_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            plutos_agent_scene_v1::Event::Observed { on, .. } => heard.observed.push(on != 0),
            plutos_agent_scene_v1::Event::Invoke { payload } => heard.invokes.push(payload),
            // Teaching is not AccessKit's.
            _ => {}
        }
    }
}

/// An eventfd that wakes the adapter's thread.
struct Wake(File);

impl std::task::Wake for Wake {
    fn wake(self: Arc<Self>) {
        self.ring();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.ring();
    }
}

impl Wake {
    fn new() -> std::io::Result<Wake> {
        // SAFETY: no pointers; the result is checked before it is owned.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a fresh descriptor nothing else owns.
        Ok(Wake(File::from(unsafe { OwnedFd::from_raw_fd(fd) })))
    }

    fn ring(&self) {
        // A full counter is already a wake.
        let _ = (&self.0).write(&1u64.to_ne_bytes());
    }

    fn take(&self) {
        let mut b = [0u8; 8];
        let _ = (&self.0).read(&mut b);
    }
}
