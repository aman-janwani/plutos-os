//! The helper as the consumer of `plutos_agent_v1` (Task 22, Linux): the
//! compositor hands it the ring of every window whose app the student lets
//! agents see, and each ring fills a [`NativeSource`] the desktop tree is
//! made of.
//!
//! - It is connected only while somebody needs the trees: the first read of
//!   a session or a dump starts it ([`Consumer::start`]) and the end of it
//!   drops it. Then every subscription ends with the connection, the apps
//!   hear `observed` off and stop writing, and nothing of theirs is kept.
//! - One task holds the Wayland connection; every ring has a task of its
//!   own, which waits on the ring's eventfd (edge-triggered: the app can
//!   keep the counter up, see `pap_schema::ring`), drains it once, at most
//!   every `drain_gap`, and lets the others run after every `turn_bytes`.
//!   What the frames mean is [`SceneStream`]'s.
//! - Whose window a ring is (`window_id`), which app's (`app_id`, its
//!   cgroup's) and what it allows (`rights`) is the compositor's word.
//! - A fresh snapshot is asked for by unsubscribing and subscribing again:
//!   the app is told `observed` off and on.
//! - Each invoke is sent once, followed by a `wl_display.sync`
//!   ([`Unanswered`] says whose a refusal is).

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use pap_schema::pb;
use pap_schema::ring::RingConsumer;
use pikko_wl_protocols::plutos_agent::client::plutos_agent_consumer_v1::{
    self, InvokeRefusal, PlutosAgentConsumerV1,
};
use pikko_wl_protocols::plutos_agent::client::plutos_agent_scene_handle_v1::PlutosAgentSceneHandleV1;
use prost::Message;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::{mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};
use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
};

use super::interim::{INVOKE_QUEUE, NativeSource, RING_PID, Refusal, SEE, SharedSources, Sources};
use super::scene::{SceneStream, Unanswered};
use crate::pikko::config::RingLimits;

/// What the helper reads, told to the apps with `observed`.
pub const FEATURES: &str = "text_delta,wait_for,teach,canvas,snapshot_parts";

/// What the compositor said, in order, until the task acts on it.
enum Event {
    Added {
        handle: PlutosAgentSceneHandleV1,
        window_id: u64,
        app_id: String,
        rights: u32,
        ring: OwnedFd,
        wake: OwnedFd,
        size: u32,
    },
    Committed(ObjectId, u64),
    Removed(PlutosAgentSceneHandleV1),
    Rights(ObjectId, u32),
    Refused(ObjectId, Refusal),
    /// The sync after this scene's invoke was answered.
    Synced(u32, u64),
}

#[derive(Default)]
struct State {
    events: Vec<Event>,
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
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

delegate_noop!(State: ignore PlutosAgentSceneHandleV1);

impl Dispatch<WlCallback, (u32, u64)> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        (tag, request_id): &(u32, u64),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.events.push(Event::Synced(*tag, *request_id));
    }
}

impl Dispatch<PlutosAgentConsumerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &PlutosAgentConsumerV1,
        event: plutos_agent_consumer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use plutos_agent_consumer_v1::Event as E;
        state.events.push(match event {
            E::SceneAdded {
                scene_handle,
                window_id,
                app_id,
                rights,
                ring,
                wake,
                size,
            } => Event::Added {
                handle: scene_handle,
                window_id: u64::from(window_id),
                app_id,
                rights,
                ring,
                wake,
                size,
            },
            E::SceneCommitted {
                scene_handle,
                seq_hi,
                seq_lo,
            } => Event::Committed(
                scene_handle.id(),
                (u64::from(seq_hi) << 32) | u64::from(seq_lo),
            ),
            E::SceneRemoved { scene_handle } => Event::Removed(scene_handle),
            E::SceneRights {
                scene_handle,
                rights,
            } => Event::Rights(scene_handle.id(), rights),
            E::InvokeRefused {
                scene_handle,
                reason,
            } => Event::Refused(
                scene_handle.id(),
                match reason.into_result() {
                    Ok(InvokeRefusal::Gone) => Refusal::Gone,
                    Ok(InvokeRefusal::RateLimited) => Refusal::RateLimited,
                    Ok(InvokeRefusal::Locked) => Refusal::Locked,
                    // Or one this helper doesn't know: not done, anyway.
                    _ => Refusal::NoAct,
                },
            ),
            _ => return,
        });
    }

    event_created_child!(State, PlutosAgentConsumerV1, [
        plutos_agent_consumer_v1::EVT_SCENE_ADDED_OPCODE => (PlutosAgentSceneHandleV1, ()),
    ]);
}

/// What a ring's task asks of the connection's.
enum Ask {
    Invoke(u32, pb::Invoke),
    Snapshot(u32),
}

/// A scene the helper follows, as the connection's task holds it.
struct Scene {
    handle: PlutosAgentSceneHandleV1,
    committed: watch::Sender<u64>,
    unanswered: Unanswered,
}

/// The live connection. [`Consumer::stop`] ends it; dropping it does too, but
/// doesn't wait until it has.
pub struct Consumer {
    task: JoinHandle<()>,
    sources: SharedSources,
    limits: RingLimits,
}

impl Drop for Consumer {
    fn drop(&mut self) {
        // The task's `Link` goes with it, and takes the sources along.
        self.task.abort();
    }
}

struct Connected {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    consumer: PlutosAgentConsumerV1,
}

/// Connects to the trusted display and asks for the consumer. The scenes
/// there are now are in `state` when it returns.
fn connect(stream: UnixStream) -> Result<Connected, String> {
    let conn = Connection::from_socket(stream).map_err(|e| format!("no connection: {e}"))?;
    let (globals, mut queue) =
        registry_queue_init::<State>(&conn).map_err(|e| format!("no registry: {e}"))?;
    let qh = queue.handle();
    let consumer: PlutosAgentConsumerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "this compositor has no plutos_agent_consumer_v1 for me".to_string())?;
    consumer.set_features(FEATURES.into());
    let mut state = State::default();
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("no answer: {e}"))?;
    Ok(Connected {
        conn,
        queue,
        state,
        consumer,
    })
}

impl Consumer {
    /// Connects and subscribes to every scene, inside a tokio runtime. Their
    /// trees go to `sources`. An error is for the log.
    pub async fn start(
        display: PathBuf,
        limits: RingLimits,
        sources: SharedSources,
    ) -> Result<Consumer, String> {
        let stream = UnixStream::connect(display).map_err(|e| format!("no connection: {e}"))?;
        let line = stream.try_clone();
        let connecting = tokio::task::spawn_blocking(move || connect(stream));
        let c = tokio::time::timeout(limits.connect_within, connecting)
            .await
            .map_err(|_| {
                // Ends the thread that waits for the answer.
                if let Ok(line) = line {
                    let _ = line.shutdown(std::net::Shutdown::Both);
                }
                "the compositor took too long to answer".to_string()
            })?
            .map_err(|_| "the connection couldn't be made".to_string())??;
        let socket = c
            .conn
            .as_fd()
            .try_clone_to_owned()
            .and_then(|fd| watched(fd, Interest::READABLE | Interest::WRITABLE))
            .map_err(|e| format!("can't wait for the compositor: {e}"))?;
        let (asks, asked) = mpsc::unbounded_channel();
        let mut link = Link {
            conn: c.conn,
            qh: c.queue.handle(),
            consumer: c.consumer,
            scenes: HashMap::new(),
            tags: HashMap::new(),
            rings: JoinSet::new(),
            asks,
            sources: sources.clone(),
            limits: limits.clone(),
        };
        let (queue, mut state) = (c.queue, c.state);
        // The scenes there are: their sources exist when this returns, so
        // `ready` knows whom to wait for.
        for e in state.events.drain(..) {
            link.on(e);
        }
        let task = tokio::spawn(async move {
            let why = run(&mut link, queue, state, socket, asked).await;
            eprintln!("pap rings: the compositor's connection ended: {why}");
        });
        Ok(Consumer {
            task,
            sources,
            limits,
        })
    }

    /// Whether it still runs (it ends when the compositor goes).
    pub fn alive(&self) -> bool {
        !self.task.is_finished()
    }

    /// Ends every subscription (the connection closes) and removes the
    /// rings' sources: nothing runs and nothing is kept after this.
    pub async fn stop(mut self) {
        self.task.abort();
        // Ended for certain: its sources are gone when this returns.
        let _ = (&mut self.task).await;
    }

    /// Waits until every scene has its first tree, at most
    /// `first_trees_within`: an app that is slow is read without its own
    /// tree for now.
    pub async fn ready(&self) {
        let until = tokio::time::Instant::now() + self.limits.first_trees_within;
        while lock(&self.sources)
            .rings()
            .any(|s| !s.unread && s.mirror.is_empty())
            && tokio::time::Instant::now() < until
        {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }
}

fn lock(s: &SharedSources) -> std::sync::MutexGuard<'_, Sources> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// `fd`, for the runtime to wait on (edge-triggered).
fn watched(fd: OwnedFd, interest: Interest) -> std::io::Result<AsyncFd<OwnedFd>> {
    // SAFETY: an `OwnedFd` always gives the same open descriptor, and only
    // closes it when dropped, after the `AsyncFd` has let go of it.
    unsafe { AsyncFd::register_with_interest(fd, interest) }.map_err(Into::into)
}

/// A new tag for a ring's source, never used before: what is left of an
/// earlier connection can't reach a later one's source.
fn next_tag() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The connection's task: what the compositor says, and what the rings'
/// tasks ask. Returns why it ended.
async fn run(
    link: &mut Link,
    mut queue: EventQueue<State>,
    mut state: State,
    socket: AsyncFd<OwnedFd>,
    mut asked: mpsc::UnboundedReceiver<Ask>,
) -> String {
    loop {
        if let Err(e) = queue.dispatch_pending(&mut state) {
            return e.to_string();
        }
        for e in state.events.drain(..) {
            link.on(e);
        }
        let unsent = match link.conn.flush() {
            Ok(()) => false,
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => true,
            Err(e) => return e.to_string(),
        };
        tokio::select! {
            ready = socket.readable() => {
                let Ok(mut ready) = ready else {
                    return "can't wait for it".into();
                };
                // None: events are queued already, to dispatch first.
                let Some(guard) = queue.prepare_read() else { continue };
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        ready.clear_ready();
                    }
                    Err(e) => return e.to_string(),
                }
            }
            ready = socket.writable(), if unsent => {
                let Ok(mut ready) = ready else {
                    return "can't wait for it".into();
                };
                // Written again at the top; if that still can't, wait for
                // the next time it can.
                ready.clear_ready();
            }
            Some(ask) = asked.recv() => link.ask(ask),
            // Ended rings: their tasks have nothing to say.
            Some(_) = link.rings.join_next() => {}
        }
    }
}

struct Link {
    conn: Connection,
    qh: QueueHandle<State>,
    consumer: PlutosAgentConsumerV1,
    scenes: HashMap<u32, Scene>,
    tags: HashMap<ObjectId, u32>,
    rings: JoinSet<()>,
    asks: mpsc::UnboundedSender<Ask>,
    sources: SharedSources,
    limits: RingLimits,
}

impl Drop for Link {
    /// Nobody needs the trees now, or the compositor went: its own sources
    /// go, never a later connection's.
    fn drop(&mut self) {
        let mut sources = lock(&self.sources);
        for tag in self.scenes.keys() {
            sources.remove(RING_PID, *tag);
        }
    }
}

impl Link {
    fn on(&mut self, e: Event) {
        match e {
            Event::Added {
                handle,
                window_id,
                app_id,
                rights,
                ring,
                wake,
                size,
            } => {
                let opened = RingConsumer::open_sized(ring, wake, size as usize)
                    .map_err(|e| e.to_string())
                    .and_then(|r| {
                        let wake = r.wake_fd().try_clone_to_owned();
                        wake.and_then(|fd| watched(fd, Interest::READABLE))
                            .map(|w| (r, w))
                            .map_err(|e| e.to_string())
                    });
                self.added(handle, window_id, app_id, rights, opened);
            }
            Event::Committed(id, seq) => {
                if let Some(s) = self.scene(&id) {
                    s.committed.send_replace(seq);
                }
            }
            Event::Removed(handle) => {
                if let Some(tag) = self.tags.remove(&handle.id()) {
                    // Its ring's task sees its channel close and ends.
                    self.scenes.remove(&tag);
                    lock(&self.sources).remove(RING_PID, tag);
                }
                handle.destroy();
            }
            Event::Rights(id, rights) => {
                let Some(&tag) = self.tags.get(&id) else {
                    return;
                };
                let mut sources = lock(&self.sources);
                if let Some(s) = sources.get_mut(RING_PID, tag) {
                    s.rights = Some(rights);
                    if rights & SEE == 0 {
                        // The compositor takes the scene back too; what was
                        // read isn't used a moment longer.
                        s.mirror = pap_tree::Mirror::new();
                    }
                }
            }
            Event::Refused(id, why) => {
                let Some(&tag) = self.tags.get(&id) else {
                    return;
                };
                let request = self
                    .scenes
                    .get_mut(&tag)
                    .and_then(|s| s.unanswered.refused());
                if let Some(request) = request
                    && let Some(s) = lock(&self.sources).get_mut(RING_PID, tag)
                {
                    s.refuse(request, why);
                }
            }
            Event::Synced(tag, request) => {
                if let Some(s) = self.scenes.get_mut(&tag) {
                    s.unanswered.passed(request);
                }
            }
        }
    }

    fn scene(&mut self, id: &ObjectId) -> Option<&mut Scene> {
        self.scenes.get_mut(self.tags.get(id)?)
    }

    fn added(
        &mut self,
        handle: PlutosAgentSceneHandleV1,
        window_id: u64,
        app_id: String,
        rights: u32,
        opened: Result<(RingConsumer, AsyncFd<OwnedFd>), String>,
    ) {
        let tag = next_tag();
        let (tx, invokes) = mpsc::channel(INVOKE_QUEUE);
        let source = NativeSource::from_ring(window_id, app_id.clone(), rights, tx);
        let (committed, commits) = watch::channel(0);
        self.tags.insert(handle.id(), tag);
        self.scenes.insert(
            tag,
            Scene {
                handle,
                committed,
                unanswered: Unanswered::default(),
            },
        );
        // Not read, it isn't subscribed to; its window's identity and
        // rights are kept all the same.
        let mut sources = lock(&self.sources);
        let (ring, wake) = match opened {
            Ok(r) => {
                if sources.add_ring(tag, source, &self.limits).is_err() {
                    eprintln!("pap rings: too many windows; one of {app_id}'s isn't read");
                    return;
                }
                r
            }
            Err(e) => {
                sources.add_unread(tag, source);
                eprintln!("pap rings: {app_id}'s ring isn't read: {e}");
                return;
            }
        };
        drop(sources);
        self.consumer.subscribe(&self.scenes[&tag].handle);
        self.rings.spawn(
            Ring {
                tag,
                ring,
                wake,
                commits,
                invokes,
                asks: self.asks.clone(),
                sources: self.sources.clone(),
                limits: self.limits.clone(),
            }
            .follow(),
        );
    }

    fn ask(&mut self, ask: Ask) {
        match ask {
            Ask::Snapshot(tag) => {
                if let Some(s) = self.scenes.get(&tag) {
                    self.consumer.unsubscribe(&s.handle);
                    self.consumer.subscribe(&s.handle);
                }
            }
            Ask::Invoke(tag, inv) => {
                // A scene that went: its source has too, and with it the
                // asker's wait.
                if let Some(s) = self.scenes.get_mut(&tag) {
                    self.consumer.invoke(&s.handle, inv.encode_to_vec());
                    self.conn.display().sync(&self.qh, (tag, inv.request_id));
                    s.unanswered.sent(inv.request_id);
                }
            }
        }
    }
}

/// One ring's task.
struct Ring {
    tag: u32,
    ring: RingConsumer,
    wake: AsyncFd<OwnedFd>,
    commits: watch::Receiver<u64>,
    invokes: mpsc::Receiver<pb::Invoke>,
    asks: mpsc::UnboundedSender<Ask>,
    sources: SharedSources,
    limits: RingLimits,
}

impl Ring {
    /// Runs `f` on the source; None when it has gone.
    fn with<T>(&self, f: impl FnOnce(&mut NativeSource) -> T) -> Option<T> {
        lock(&self.sources).get_mut(RING_PID, self.tag).map(f)
    }

    /// Follows the ring until the scene goes.
    async fn follow(mut self) {
        let mut stream = SceneStream::new(self.limits.clone(), Instant::now());
        // Opening the ring may have taken a wake: drained once unasked.
        let mut due = true;
        let mut next_drain = tokio::time::Instant::now();
        loop {
            if due && tokio::time::Instant::now() >= next_drain {
                due = false;
                if self.drain(&mut stream).await.is_none() {
                    return;
                }
                next_drain = tokio::time::Instant::now() + self.limits.drain_gap;
            }
            let now = Instant::now();
            if self.with(|s| stream.tick(s, now)).is_none() {
                return;
            }
            if stream.ask(now) && self.asks.send(Ask::Snapshot(self.tag)).is_err() {
                return;
            }
            let at = stream.wake_at(now).map(tokio::time::Instant::from_std);
            tokio::select! {
                woken = self.wake.readable(), if !due => {
                    let Ok(mut woken) = woken else { return };
                    // Before the drain: a write after it wakes again.
                    woken.clear_ready();
                    due = true;
                }
                () = tokio::time::sleep_until(next_drain), if due => {}
                commit = self.commits.changed() => {
                    if commit.is_err() {
                        return;
                    }
                    let seq = *self.commits.borrow_and_update();
                    if self.with(|s| stream.committed(s, seq, Instant::now())).is_none() {
                        return;
                    }
                }
                inv = self.invokes.recv() => {
                    let Some(inv) = inv else { return };
                    if self.asks.send(Ask::Invoke(self.tag, inv)).is_err() {
                        return;
                    }
                }
                () = async { tokio::time::sleep_until(at.unwrap_or(next_drain)).await },
                    if at.is_some() => {}
            }
        }
    }

    /// One drain: at most what the ring holds. None when the source has
    /// gone.
    async fn drain(&mut self, stream: &mut SceneStream) -> Option<()> {
        let frames = self.ring.read();
        let now = Instant::now();
        if self.ring.take_resync() {
            stream.resync(now);
        }
        let mut turn = 0;
        for f in frames {
            turn += f.len();
            self.with(|s| stream.frame(s, f, now))?;
            if turn >= self.limits.turn_bytes {
                turn = 0;
                tokio::task::yield_now().await;
            }
        }
        Some(())
    }
}
