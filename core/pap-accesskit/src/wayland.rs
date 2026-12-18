//! An AccessKit app's tree on its Wayland window, for Plutos's reader
//! (`plutos_agent_v1`).
//!
//! [`PapAdapter`] is what an AccessKit platform adapter is elsewhere: the app
//! makes one per window and gives it every [`TreeUpdate`]. It makes the
//! window's scene and ring on the app's own Wayland connection, and hears
//! whether someone reads, and invokes, on a queue of its own, from a thread
//! of its own (`pap-accesskit`).
//!
//! # The app's part
//!
//! The adapter never touches the app's surface and never calls the app's
//! action handlers from its own thread. When it needs the app, it calls the
//! callback given to [`PapAdapter::set_needs_app`] (from its thread), and the
//! app answers on its own thread with its next turn:
//! [`update_if_active`](PapAdapter::update_if_active), then its normal
//! surface commit. It needs the app when a reader's request waits (it is
//! handed to the app's handlers inside `update_if_active`, before the app's
//! update is asked for, so the update shows what the request did and the
//! answer names it), and when frames wait for a surface commit to carry
//! them (`plutos_agent_scene_v1.commit(seq)` takes effect on the surface's
//! next commit). An app that doesn't answer leaves its requests to be
//! refused `late` at their deadline, and its last frames uncommitted: the
//! reader then takes the window as quiet.
//!
//! # Reading the socket
//!
//! The adapter's thread never reads the socket: the app's own loop does, and
//! what it reads for the adapter's queue wakes the thread. (A second reader
//! would take replies the app waits for, such as a roundtrip's, and leave
//! the app asleep on a socket with nothing more to read.) That waking is
//! wayland-client's Rust backend's. With libwayland's (wayland-client's
//! `system` feature, which winit's `wayland-dlopen` and toolkits that hand
//! EGL a `wl_display` use), events reach the adapter's queue only when it
//! dispatches it: such an app calls [`PapAdapter::after_read`] after each
//! read of its socket.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
/// How soon frames that found no room are tried again, unless set: about a
/// frame.
pub const RETRY: Duration = Duration::from_millis(16);
/// The least [`PapAdapter::set_retry`] takes.
pub const MIN_RETRY: Duration = Duration::from_millis(4);
/// The most [`PapAdapter::set_retry`] takes.
pub const MAX_RETRY: Duration = Duration::from_secs(1);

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

/// The app's answer to "the adapter needs you" (see the module docs).
type NeedsApp = Arc<dyn Fn() + Send + Sync>;

/// One window's tree, from an AccessKit app to Plutos's reader. See the
/// module docs.
pub struct PapAdapter {
    live: Option<Live>,
}

impl PapAdapter {
    /// The adapter of the window whose `wl_surface` is `surface`, on the
    /// app's connection `conn`. The surface must have its `xdg_toplevel`
    /// role already. The app is asked for its whole tree at once
    /// (`activation`, here and, from the adapter's thread, when a reader
    /// comes); `actions` runs what a reader asks, on the app's thread inside
    /// [`update_if_active`](Self::update_if_active).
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

    /// What the adapter calls, from its own thread, when it needs the app's
    /// next turn: [`update_if_active`](Self::update_if_active) and then the
    /// app's normal surface commit. It should only ask for that turn (wake
    /// the app's loop, ask for a redraw) and return; it must not call into
    /// the adapter.
    pub fn set_needs_app(&mut self, f: impl Fn() + Send + Sync + 'static) {
        let Some(live) = &self.live else {
            return;
        };
        live.lock().needs_app = Some(Arc::new(f));
        live.wake.ring();
    }

    /// Hands the app the requests that wait for it (to `actions` and the
    /// verbs' handler, on this thread), then asks `f` for an update and
    /// sends what it changes to the reader, if there is one, with the
    /// answers to those requests. `f` is asked whether or not someone reads
    /// (the crate docs say why). The app's next surface commit carries what
    /// this sends.
    ///
    /// Each answer names the frame that shows what its request did, so two
    /// rules hold: a handler finishes what it is asked before it returns,
    /// and the app builds its tree inside `f`, not before the call. An app
    /// that can't keep them (its handlers queue the request for a later
    /// frame) calls [`set_answers_name_frames(false)`](Self::set_answers_name_frames).
    pub fn update_if_active(&mut self, f: impl FnOnce() -> TreeUpdate) {
        let Some(live) = &self.live else {
            return;
        };
        let mut guard = live.lock();
        let s = &mut *guard;
        match &mut s.verbs {
            Some(v) => s.provider.deliver(unix_ms(), &mut *s.actions, &mut **v),
            None => s.provider.deliver(unix_ms(), &mut *s.actions, &mut NoVerbs),
        }
        let _ = s.provider.update_if_active(f);
        s.settle();
        let busy = s.lost || s.provider.transport().waiting();
        drop(guard);
        let _ = live.conn.flush();
        if busy {
            live.wake.ring();
        }
    }

    /// The app's own verbs, and what runs them: see
    /// [`Provider::set_verbs`]. The handler is called on the app's thread,
    /// inside [`update_if_active`](Self::update_if_active).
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
        s.settle();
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
        s.settle();
        drop(s);
        let _ = live.conn.flush();
        live.wake.ring();
    }

    /// See [`Provider::set_answers_name_frames`]: off for an app whose
    /// handlers only queue a request for a later frame.
    pub fn set_answers_name_frames(&mut self, on: bool) {
        if let Some(live) = &self.live {
            live.lock().provider.set_answers_name_frames(on);
        }
    }

    /// How soon frames that found no room in the ring are tried again
    /// ([`RETRY`] unless set, from [`MIN_RETRY`] to [`MAX_RETRY`]).
    pub fn set_retry(&mut self, every: Duration) {
        let Some(live) = &self.live else {
            return;
        };
        live.lock().retry = every.clamp(MIN_RETRY, MAX_RETRY);
        live.wake.ring();
    }

    /// For an app on libwayland's backend (see the module docs): call it
    /// after each read of the app's socket, so that the adapter's thread
    /// dispatches its queue.
    pub fn after_read(&self) {
        if let Some(live) = &self.live {
            live.wake.ring();
        }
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
        // Requests wait for the app's own thread.
        provider.set_deferred(true);
        // Nobody reads yet: this only keeps the tree.
        let _ = provider.start(&mut *activation);
        let shared = Arc::new(Mutex::new(Shared {
            provider,
            activation,
            actions,
            verbs: None,
            scene,
            committed: 0,
            lost: false,
            lost_answers: Vec::new(),
            needs_app: None,
            retry: RETRY,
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
    /// The last seq given to `scene.commit`.
    committed: u64,
    /// The ring lost a frame: the adapter's thread sends the whole tree and
    /// these answers again, on its next turn.
    lost: bool,
    lost_answers: Vec<pb::InvokeResult>,
    needs_app: Option<NeedsApp>,
    retry: Duration,
}

/// What the adapter's thread does after a turn.
struct Next {
    /// How long it may wait before it looks again.
    wait: Option<Duration>,
    /// The app's next turn is needed, and this asks for it.
    ask: Option<NeedsApp>,
}

impl Shared {
    /// Acts on what the compositor said, and on what waits.
    fn heard(&mut self, heard: &mut Heard) -> Next {
        let now = unix_ms();
        for on in heard.observed.drain(..) {
            match (on, self.provider.is_active()) {
                (true, false) => {
                    self.provider.transport_mut().clear();
                    self.lost = false;
                    self.lost_answers.clear();
                    let _ = self.provider.activate(&mut *self.activation);
                }
                (false, true) => {
                    self.provider.deactivate();
                    self.provider.transport_mut().clear();
                    self.lost = false;
                    self.lost_answers.clear();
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
            // Deferred: no handler is called here.
            self.provider
                .invoke_with(&inv, now, &mut *self.actions, &mut NoVerbs);
        }
        let answer_due = self.provider.poll(unix_ms());
        self.provider.transport_mut().flush();
        let _ = self.provider.catch_up();
        // A lost frame is answered with the whole tree, once a turn: its
        // parts wait for room, so it isn't lost again.
        let mut wrote = self.settle();
        if std::mem::take(&mut self.lost) {
            if self.provider.is_active() && self.provider.needs_whole() {
                let _ = self.provider.resync();
            }
            for a in std::mem::take(&mut self.lost_answers) {
                self.provider.resend_answer(a);
            }
        }
        wrote |= self.settle();

        let mut wait: Option<Duration> = None;
        let mut sooner = |d: Duration| wait = Some(wait.map_or(d, |w| w.min(d)));
        if let Some(due) = answer_due {
            sooner(Duration::from_millis(due.saturating_sub(unix_ms())));
        }
        if self.lost || self.provider.transport().waiting() {
            sooner(self.retry);
        }
        let wanted = wrote || self.provider.has_requests();
        Next {
            wait,
            ask: self.needs_app.clone().filter(|_| wanted),
        }
    }

    /// After frames went to the ring: what it lost is noted for the
    /// adapter's thread, and what it wrote goes to the surface's next
    /// commit. True when there is something new for that commit.
    fn settle(&mut self) -> bool {
        let t = self.provider.transport_mut();
        if t.take_lost() {
            self.lost = true;
            let answers = t.take_lost_answers();
            self.lost_answers.extend(answers);
        }
        let written = self.provider.transport().written();
        if written <= self.committed {
            return false;
        }
        self.committed = written;
        self.scene.commit((written >> 32) as u32, written as u32);
        true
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
        let next = lock(shared).heard(&mut heard);
        let _ = conn.flush();
        timeout = next.wait;
        // Outside the lock: the app answers in its own turn.
        if let Some(ask) = next.ask {
            ask();
        }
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
