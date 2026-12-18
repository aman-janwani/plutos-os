//! Linux: one connection to the trusted Wayland socket, on its own thread,
//! with a command channel. It tracks the screens (hotplug included) and runs
//! one capture at a time. The thread starts with the first screen request and
//! ends when the handle is dropped.

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use pikko_agent::computer::HelperError;
use tokio::sync::oneshot;
use wayland_client::backend::WaylandError;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::{Connection, EventQueue};
use wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use pikko_wl_protocols::plutos_agent::client::plutos_agent_capture_v1::PlutosAgentCaptureV1;

use super::capture::{COPY_FAILED, Fail, Job, UNREADABLE, start_capture};
use super::layout::{OutputInfo, RgbaFrame};
use super::outputs::OutputEntry;

/// How long one capture may take, from request to pixels.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);

pub const SCREEN_GONE: &str = "That screen isn't there any more.";
const TOO_SLOW: &str = "The screen didn't answer in time.";

/// Everything the dispatch handlers in `outputs.rs` and `capture.rs` reach.
#[derive(Default)]
pub struct State {
    pub outputs: Vec<OutputEntry>,
    pub xdg_manager: Option<ZxdgOutputManagerV1>,
    pub shm: Option<WlShm>,
    pub ext_source_manager: Option<ExtOutputImageCaptureSourceManagerV1>,
    pub ext_copy_manager: Option<ExtImageCopyCaptureManagerV1>,
    pub screencopy: Option<ZwlrScreencopyManagerV1>,
    /// The compositor's capture mask (KB #71), offered only to agentd's
    /// helper; `masked` while one is on.
    pub capture_mask: Option<PlutosAgentCaptureV1>,
    pub masked: bool,
    pub job: Option<Job>,
    pub next_job: u64,
}

impl State {
    /// An output went away: a capture of it ends in plain words.
    pub fn output_removed(&mut self, global: u32) {
        if let Some(job) = self.job.as_mut()
            && job.output_global == global
            && job.result.is_none()
        {
            job.result = Some(Err(Fail::Gone));
        }
    }

    pub fn output_exists(&self, global: u32) -> bool {
        self.outputs.iter().any(|o| o.global == global)
    }

    /// Every screen that is fully described, leftmost then topmost first.
    fn layout(&self) -> Vec<OutputInfo> {
        let mut all: Vec<OutputInfo> = self.outputs.iter().filter_map(OutputEntry::info).collect();
        all.sort_by(|a, b| (a.x, a.y, &a.name).cmp(&(b.x, b.y, &b.name)));
        all
    }
}

enum Cmd {
    Outputs(oneshot::Sender<Vec<OutputInfo>>),
    Capture {
        output: String,
        force_screencopy: bool,
        mask: Option<Vec<String>>,
        reply: oneshot::Sender<Result<RgbaFrame, HelperError>>,
    },
}

/// The caller's side of the connection thread.
pub struct WlHandle {
    tx: mpsc::Sender<Cmd>,
    wake: UnixStream,
    alive: Arc<AtomicBool>,
}

struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl WlHandle {
    /// Connects and starts the thread. Blocks for the first round trips only.
    pub fn connect(display: &Path) -> Result<Self, HelperError> {
        let (tx, rx) = mpsc::channel();
        let (wake_ours, wake_theirs) = UnixStream::pair().map_err(|_| HelperError::Unreachable)?;
        let alive = Arc::new(AtomicBool::new(true));
        let (init_tx, init_rx) = mpsc::channel();
        let display: PathBuf = display.to_path_buf();
        let guard = AliveGuard(alive.clone());
        std::thread::Builder::new()
            .name("pikko-wl".into())
            .spawn(move || {
                let _guard = guard;
                run(&display, &init_tx, &rx, wake_theirs);
            })
            .map_err(|_| HelperError::Unreachable)?;
        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx,
                wake: wake_ours,
                alive,
            }),
            _ => Err(HelperError::Unreachable),
        }
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn send(&self, cmd: Cmd) -> Result<(), HelperError> {
        self.tx.send(cmd).map_err(|_| HelperError::Unreachable)?;
        // A byte wakes the thread out of its poll. A full buffer already has one.
        let _ = (&self.wake).write(&[1]);
        Ok(())
    }

    /// The screens now, leftmost then topmost first.
    pub async fn outputs(&self) -> Result<Vec<OutputInfo>, HelperError> {
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Outputs(reply))?;
        rx.await.map_err(|_| HelperError::Unreachable)
    }

    /// One picture of the named screen. With `mask`, the compositor
    /// blacks out every surface of an app not in it (a session with decided
    /// rights, KB #71); without, the picture is as the screen shows it.
    pub async fn capture(
        &self,
        output: &str,
        force_screencopy: bool,
        mask: Option<Vec<String>>,
    ) -> Result<RgbaFrame, HelperError> {
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Capture {
            output: output.to_string(),
            force_screencopy,
            mask,
            reply,
        })?;
        rx.await.map_err(|_| HelperError::Unreachable)?
    }
}

fn failed(words: &str) -> HelperError {
    HelperError::Failed(words.to_string())
}

/// The thread's whole life.
fn run(
    display: &Path,
    init: &mpsc::Sender<Result<(), String>>,
    rx: &mpsc::Receiver<Cmd>,
    mut wake: UnixStream,
) {
    let (conn, mut queue, mut state) = match setup(display) {
        Ok(v) => {
            let _ = init.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = init.send(Err(e));
            return;
        }
    };
    let _ = wake.set_nonblocking(true);
    loop {
        loop {
            match rx.try_recv() {
                Ok(cmd) => handle(cmd, &conn, &mut queue, &mut state),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        if pump(&conn, &mut queue, &mut state, Some(wake.as_raw_fd()), -1).is_err() {
            return;
        }
        let mut buf = [0u8; 64];
        loop {
            match wake.read(&mut buf) {
                Ok(0) => return, // the handle is gone
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
}

type Wl = (Connection, EventQueue<State>, State);

fn setup(display: &Path) -> Result<Wl, String> {
    let stream = UnixStream::connect(display)
        .map_err(|e| format!("can't connect to the trusted display: {e}"))?;
    let conn = Connection::from_socket(stream).map_err(|e| format!("wayland: {e}"))?;
    let (globals, mut queue) =
        registry_queue_init::<State>(&conn).map_err(|e| format!("wayland registry: {e}"))?;
    let qh = queue.handle();
    // Optional globals: what is missing is found out when a capture needs it.
    let mut state = State {
        xdg_manager: globals.bind(&qh, 1..=3, ()).ok(),
        shm: globals.bind(&qh, 1..=1, ()).ok(),
        ext_source_manager: globals.bind(&qh, 1..=1, ()).ok(),
        ext_copy_manager: globals.bind(&qh, 1..=1, ()).ok(),
        screencopy: globals.bind(&qh, 1..=3, ()).ok(),
        capture_mask: globals.bind(&qh, 1..=1, ()).ok(),
        ..State::default()
    };
    let registry = globals.registry();
    let outputs: Vec<(u32, u32)> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == "wl_output")
            .map(|g| (g.name, g.version))
            .collect()
    });
    for (name, version) in outputs {
        super::outputs::bind_output(&mut state, registry, &qh, name, version);
    }
    // The first round trip delivers the objects' events, the second what they trigger.
    for _ in 0..2 {
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("wayland: {e}"))?;
    }
    Ok((conn, queue, state))
}

fn handle(cmd: Cmd, conn: &Connection, queue: &mut EventQueue<State>, state: &mut State) {
    // Hotplug since the last call is applied before anything is answered.
    let fresh = (0..2).all(|_| queue.roundtrip(state).is_ok());
    match cmd {
        Cmd::Outputs(reply) => {
            let _ = reply.send(if fresh { state.layout() } else { Vec::new() });
        }
        Cmd::Capture {
            output,
            force_screencopy,
            mask,
            reply,
        } => {
            let masked = mask.is_some();
            let result = if fresh {
                set_mask(state, mask.as_deref())
                    .and_then(|()| capture(&output, force_screencopy, conn, queue, state))
                    // A masked picture the compositor couldn't mask (not
                    // 32-bit 8888, such as a 10-bit screen's) failed: it
                    // can't be told what it would show.
                    .map_err(|e| match e {
                        HelperError::Failed(w)
                            if masked && (w == COPY_FAILED || w == UNREADABLE) =>
                        {
                            failed(pikko_agent::computer::session::CANT_HIDE)
                        }
                        e => e,
                    })
            } else {
                Err(HelperError::Unreachable)
            };
            let _ = reply.send(result);
        }
    }
}

/// Puts the compositor's mask on (the apps named) or off before a capture.
/// The requests go ahead of the capture's on this connection, so the
/// compositor has them first. A session with decided rights on a compositor
/// that can't mask gets no picture.
fn set_mask(state: &mut State, mask: Option<&[String]>) -> Result<(), HelperError> {
    match (mask, &state.capture_mask) {
        (Some(apps), Some(g)) => {
            for app in apps {
                g.allow(app.clone());
            }
            g.mask();
            state.masked = true;
        }
        (Some(_), None) => {
            return Err(failed(pikko_agent::computer::session::CANT_HIDE));
        }
        (None, Some(g)) if state.masked => {
            g.unmask();
            state.masked = false;
        }
        (None, _) => {}
    }
    Ok(())
}

fn capture(
    name: &str,
    force_screencopy: bool,
    conn: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
) -> Result<RgbaFrame, HelperError> {
    let Some(entry) = state
        .outputs
        .iter()
        .find(|o| o.info().is_some_and(|i| i.name == name))
    else {
        return Err(failed(SCREEN_GONE));
    };
    let (global, wl) = (entry.global, entry.wl.clone());
    let qh = queue.handle();
    if let Err(words) = start_capture(state, &qh, global, &wl, force_screencopy) {
        return Err(failed(words));
    }
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    let outcome = loop {
        if let Some(r) = state.job.as_mut().and_then(|j| j.result.take()) {
            break r;
        }
        if Instant::now() >= deadline {
            break Err(Fail::Other(TOO_SLOW.to_string()));
        }
        if pump(conn, queue, state, None, 100).is_err() {
            break Err(Fail::Other(
                "I lost the connection to the screen.".to_string(),
            ));
        }
    };
    if let Some(job) = state.job.take() {
        job.destroy();
    }
    let _ = conn.flush();
    outcome.map_err(|f| match f {
        Fail::Gone => failed(SCREEN_GONE),
        Fail::Other(w) => failed(&w),
    })
}

/// Waits up to `timeout_ms` (-1 forever) for the compositor, or for `extra`
/// to become readable, and handles every event that arrived.
fn pump(
    conn: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    extra: Option<i32>,
    timeout_ms: i32,
) -> Result<(), String> {
    queue.dispatch_pending(state).map_err(|e| e.to_string())?;
    match conn.flush() {
        Ok(()) => {}
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        Err(e) => return Err(e.to_string()),
    }
    let Some(guard) = conn.prepare_read() else {
        return Ok(()); // events are already waiting; the caller comes round again
    };
    let mut fds = vec![libc::pollfd {
        fd: guard.connection_fd().as_fd().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }];
    if let Some(fd) = extra {
        fds.push(libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
    }
    // SAFETY: `fds` is a live array of `fds.len()` pollfd structs.
    let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
    if n > 0 && fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.to_string()),
        }
    } else {
        drop(guard);
    }
    queue.dispatch_pending(state).map_err(|e| e.to_string())?;
    Ok(())
}
