//! The compositor's window list over the trusted socket
//! (`pikko_toplevel_info_v1`): a one-shot `snapshot` (`--selftest` uses it)
//! and `start_toplevels`, a subscribed list a thread keeps current from the
//! compositor's events.

use std::collections::HashMap;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use pikko_agent::computer::Rect;
use pikko_wl_protocols::toplevel_info::client::pikko_toplevel_info_manager_v1::{
    self, PikkoToplevelInfoManagerV1,
};
use pikko_wl_protocols::toplevel_info::client::pikko_toplevel_info_v1::{
    self, PikkoToplevelInfoV1,
};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

use pikko_agent::computer::HelperError;

use super::atspi::NodeRef;
use super::capture::WindowSource;
use super::windows::CompWindow;

#[derive(Default)]
struct Pending {
    /// The window as the events so far describe it (maybe mid-batch).
    win: Option<CompWindow>,
    /// The window as of the last `done`: a whole batch, never a half one.
    published: Option<CompWindow>,
    /// Its accessibility object, as its app told the compositor (version
    /// 2), mid-batch and as of the last `done`.
    a11y: Option<NodeRef>,
    a11y_published: Option<NodeRef>,
}

#[derive(Default)]
struct State {
    wins: HashMap<u32, Pending>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<PikkoToplevelInfoManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &PikkoToplevelInfoManagerV1,
        _: pikko_toplevel_info_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, PikkoToplevelInfoManagerV1, [
        pikko_toplevel_info_manager_v1::EVT_TOPLEVEL_OPCODE => (PikkoToplevelInfoV1, ()),
    ]);
}

impl Dispatch<PikkoToplevelInfoV1, ()> for State {
    fn event(
        state: &mut Self,
        obj: &PikkoToplevelInfoV1,
        event: pikko_toplevel_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use pikko_toplevel_info_v1::Event as E;
        let key = obj.id().protocol_id();
        let p = state.wins.entry(key).or_default();
        let w = p.win.get_or_insert_with(|| CompWindow {
            id: 0,
            pid: 0,
            app_id: String::new(),
            title: String::new(),
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            output: String::new(),
            stacking: 0,
            state: 0,
        });
        match event {
            E::Id { id } => w.id = id,
            E::AppId { app_id } => w.app_id = app_id,
            E::Title { title } => w.title = title,
            E::Geometry {
                output,
                x,
                y,
                width,
                height,
            } => {
                w.output = output;
                w.rect = Rect {
                    x: f64::from(x),
                    y: f64::from(y),
                    width: f64::from(width),
                    height: f64::from(height),
                };
            }
            E::Pid { pid } => w.pid = i32::try_from(pid).unwrap_or(0),
            E::Stacking { stacking } => w.stacking = stacking,
            E::State { state: s } => w.state = s,
            E::A11y {
                bus_name,
                object_path,
            } => {
                p.a11y = Some(NodeRef {
                    bus: bus_name,
                    path: object_path,
                });
            }
            E::Done => {
                p.published = p.win.clone();
                p.a11y_published = p.a11y.clone();
            }
            E::Closed => {
                state.wins.remove(&key);
                obj.destroy();
            }
            _ => {}
        }
    }
}

/// The windows of every batch the compositor has finished, topmost first.
fn published(state: &State) -> Vec<CompWindow> {
    let mut out: Vec<CompWindow> = state
        .wins
        .values()
        .filter_map(|p| p.published.clone())
        .collect();
    out.sort_by_key(|w| w.stacking);
    out
}

/// Each published window's accessibility object, where known.
fn published_refs(state: &State) -> HashMap<u32, NodeRef> {
    state
        .wins
        .values()
        .filter_map(|p| Some((p.published.as_ref()?.id, p.a11y_published.clone()?)))
        .collect()
}

/// A subscribed connection with the first list read.
struct Link {
    /// A second handle on the socket, to close it from outside.
    keep: UnixStream,
    conn: Connection,
    queue: wayland_client::EventQueue<State>,
    manager: PikkoToplevelInfoManagerV1,
    state: State,
}

fn connect(display: &Path) -> Result<Link, String> {
    let stream = UnixStream::connect(display)
        .map_err(|e| format!("can't connect to the trusted display: {e}"))?;
    let keep = stream
        .try_clone()
        .map_err(|e| format!("can't connect to the trusted display: {e}"))?;
    let conn = Connection::from_socket(stream).map_err(|e| format!("wayland: {e}"))?;
    let (globals, mut queue) =
        registry_queue_init::<State>(&conn).map_err(|e| format!("wayland registry: {e}"))?;
    let qh = queue.handle();
    let manager: PikkoToplevelInfoManagerV1 = globals.bind(&qh, 1..=2, ()).map_err(|_| {
        "the compositor doesn't offer pikko_toplevel_info_v1 on this socket".to_string()
    })?;
    manager.subscribe();
    let mut state = State::default();
    // The first round trip delivers the toplevels, the next ones their fields.
    for _ in 0..3 {
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("wayland: {e}"))?;
    }
    Ok(Link {
        keep,
        conn,
        queue,
        manager,
        state,
    })
}

/// Every mapped window now, topmost first, or why the list couldn't be read.
pub fn snapshot(display: &Path) -> Result<Vec<CompWindow>, String> {
    let link = connect(display)?;
    let out = published(&link.state);
    link.manager.destroy();
    let _ = link.conn.flush();
    Ok(out)
}

/// The window list, kept current by a thread that reads the compositor's
/// events. Dropping it closes the connection and ends the thread.
pub struct ToplevelFeed {
    shared: Arc<Mutex<Vec<CompWindow>>>,
    refs: Arc<Mutex<HashMap<u32, NodeRef>>>,
    alive: Arc<AtomicBool>,
    stream: UnixStream,
}

impl ToplevelFeed {
    /// Every mapped window as of the compositor's last finished batch,
    /// topmost first.
    pub fn windows(&self) -> Result<Vec<CompWindow>, String> {
        if !self.alive() {
            return Err("the window list connection ended".into());
        }
        Ok(self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }

    /// Each window's accessibility object, where its app said.
    pub fn a11y_refs(&self) -> HashMap<u32, NodeRef> {
        self.refs.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// False once the connection to the compositor has ended.
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

impl Drop for ToplevelFeed {
    fn drop(&mut self) {
        // Wakes the thread out of its read; it sees the end and stops.
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// Subscribes to the compositor's window list and keeps a `Vec<CompWindow>`
/// current from the events (a move, a new title, a close all arrive as a
/// fresh batch). The first list is complete when this returns.
pub fn start_toplevels(display: &Path) -> Result<ToplevelFeed, HelperError> {
    let Link {
        keep: stream,
        conn,
        mut queue,
        manager,
        mut state,
    } = connect(display).map_err(HelperError::Failed)?;
    let shared = Arc::new(Mutex::new(published(&state)));
    let refs = Arc::new(Mutex::new(published_refs(&state)));
    let alive = Arc::new(AtomicBool::new(true));
    let (thread_shared, thread_refs, thread_alive) = (shared.clone(), refs.clone(), alive.clone());
    std::thread::Builder::new()
        .name("pikko-toplevels".into())
        .spawn(move || {
            let _hold = (conn, manager);
            while queue.blocking_dispatch(&mut state).is_ok() {
                *thread_shared.lock().unwrap_or_else(|e| e.into_inner()) = published(&state);
                // Teaching marks follow their windows (PAP Task 32).
                crate::pap::teach::moved();
                *thread_refs.lock().unwrap_or_else(|e| e.into_inner()) = published_refs(&state);
            }
            thread_alive.store(false, Ordering::SeqCst);
        })
        .map_err(|e| HelperError::Failed(format!("I couldn't start the window list: {e}")))?;
    Ok(ToplevelFeed {
        shared,
        refs,
        alive,
        stream,
    })
}

/// The live window list, started on first use and again if it ended.
pub struct LiveSource {
    display: PathBuf,
    feed: Mutex<Option<ToplevelFeed>>,
}

impl LiveSource {
    pub fn new(display: PathBuf) -> Self {
        Self {
            display,
            feed: Mutex::new(None),
        }
    }
}

impl WindowSource for LiveSource {
    fn windows(&self) -> Result<Vec<CompWindow>, String> {
        let mut slot = self.feed.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_none_or(|f| !f.alive()) {
            *slot = Some(start_toplevels(&self.display).map_err(|e| e.to_string())?);
        }
        slot.as_ref()
            .map_or_else(|| Err("no window list".into()), ToplevelFeed::windows)
    }

    fn a11y_refs(&self) -> HashMap<u32, NodeRef> {
        let slot = self.feed.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref()
            .filter(|f| f.alive())
            .map(ToplevelFeed::a11y_refs)
            .unwrap_or_default()
    }
}
