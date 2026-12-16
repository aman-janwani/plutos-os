//! agentd's side of the helper: it starts `pikko-input-helper` as its own
//! child and talks to it over a socket pair the child gets as fd 3.
//!
//! The helper is never reached through a file on disk, so no other process
//! can use the screen and input permissions it holds. Because agentd starts
//! it without disclaiming responsibility, macOS checks those permissions
//! against agentd: a process that starts the helper itself gets none of them.

use std::os::unix::net::UnixStream as StdStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use super::action::{ComputerAction, Element, Point, Rect};
use super::helper::{BarState, Capture, HelperError, HelperEvent, InputHelper, Permission};
use super::helper_protocol::{
    BAD_REQUEST, Envelope, GARBLED, MAX_RESPONSE_BYTES, Request, Response,
};
use super::pap::{
    CANT_INVOKE, CANT_NAME_FILES, CANT_READ_TREES, INVOKE_ANSWER_WITHIN, PapConfig, PapFiles,
    PapFilesQuery, PapInvoke, PapInvokeOutcome, PapRead, PapSettings, PapUpdate,
};

const SLOW: &str = "The screen helper took too long to answer.";

/// Held while a helper's socket pair is made and its process spawned.
static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Starts a helper and hands back this side of its socket pair, plus the
/// child process if there is one (so it can be stopped).
pub trait Launch: Send + Sync {
    fn launch(&self) -> std::io::Result<(StdStream, Option<Child>)>;
}

/// Starts a real program with the far end of a fresh socket pair as fd 3.
#[derive(Debug, Clone)]
pub struct ChildLauncher {
    program: PathBuf,
    args: Vec<String>,
    env: Vec<(String, String)>,
    remove_env: Vec<String>,
}

impl ChildLauncher {
    /// `program --fd 3`.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: vec!["--fd".into(), "3".into()],
            env: Vec::new(),
            remove_env: Vec::new(),
        }
    }

    /// `pikko-input-helper` in the same folder as the running program (agentd).
    pub fn beside_this_program() -> std::io::Result<Self> {
        let me = std::env::current_exe()?;
        let dir = me
            .parent()
            .ok_or_else(|| std::io::Error::other("no folder for this program"))?;
        Ok(Self::new(dir.join("pikko-input-helper")))
    }

    pub fn with_args<I, S>(self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            args: args.into_iter().map(Into::into).collect(),
            ..self
        }
    }

    /// Sets `vars` on the child only (this program's own environment is not
    /// touched) and removes the names in `remove` from the child's.
    pub fn with_env(self, vars: Vec<(String, String)>, remove: Vec<String>) -> Self {
        Self {
            env: vars,
            remove_env: remove,
            ..self
        }
    }

    /// Sets what `[pap]` asks of the helper's environment: with `interim`
    /// on, `PIKKO_PAP_INTERIM=1` (the stage 2 PAP socket); off, the variable
    /// is removed, whatever this program's own environment says.
    pub fn with_pap(mut self, pap: &PapSettings) -> Self {
        const INTERIM: &str = "PIKKO_PAP_INTERIM";
        self.env.retain(|(k, _)| k != INTERIM);
        self.remove_env.retain(|k| k != INTERIM);
        if pap.interim {
            self.env.push((INTERIM.into(), "1".into()));
        } else {
            self.remove_env.push(INTERIM.into());
        }
        self
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }
}

impl Launch for ChildLauncher {
    fn launch(&self) -> std::io::Result<(StdStream, Option<Child>)> {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;

        // macOS has no atomic close-on-exec for socket pairs: std makes the
        // pair, then marks both ends close-on-exec in a second step. Another
        // thread spawning a child in between could leak an end into it. This
        // lock covers pair-making and spawning for every helper launch, so
        // two launches never race; other spawns in the process don't take it
        // (documented limit).
        let _one_launch_at_a_time = SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (ours, theirs) = StdStream::pair()?;
        let fd = theirs.as_raw_fd();
        let mut cmd = std::process::Command::new(&self.program);
        cmd.args(&self.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null());
        for name in &self.remove_env {
            cmd.env_remove(name);
        }
        for (name, value) in &self.env {
            cmd.env(name, value);
        }
        // SAFETY: the closure runs in the child between fork and exec and only
        // calls dup2 and fcntl, which are async-signal-safe. It puts the
        // child's end at fd 3 without close-on-exec, so the program keeps it.
        unsafe {
            cmd.pre_exec(move || {
                let ok = if fd == 3 {
                    libc::fcntl(3, libc::F_SETFD, 0) != -1
                } else {
                    libc::dup2(fd, 3) != -1
                };
                if ok {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        let child = cmd.spawn()?;
        // Only the child holds the far end now, so its exit is seen as a hang-up.
        drop(theirs);
        Ok((ours, Some(child)))
    }
}

/// Where the desktop writes the display only the helper may use (R8).
const TRUSTED_ENV: &str = "pikko/trusted.env";

/// The trusted display named in `<runtime_dir>/pikko/trusted.env`. The file is
/// read each time a helper starts, never cached.
fn trusted_display(runtime_dir: &Path) -> std::io::Result<String> {
    let text = std::fs::read_to_string(runtime_dir.join(TRUSTED_ENV))?;
    let value = text
        .lines()
        .find_map(|l| l.strip_prefix("WAYLAND_DISPLAY="))
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "no WAYLAND_DISPLAY in trusted.env",
            )
        })?;
    Ok(value.to_string())
}

/// `base` with the trusted display from the file as its `WAYLAND_DISPLAY`, for
/// the child only. Nothing else is removed or added.
pub fn trusted_launcher(base: ChildLauncher, runtime_dir: &Path) -> std::io::Result<ChildLauncher> {
    let display = trusted_display(runtime_dir)?;
    let mut launcher = base;
    launcher.env.retain(|(k, _)| k != "WAYLAND_DISPLAY");
    launcher.env.push(("WAYLAND_DISPLAY".into(), display));
    Ok(launcher)
}

/// The helper next to agentd, given the trusted display (R8).
pub fn helper_launcher(runtime_dir: &Path) -> std::io::Result<ChildLauncher> {
    trusted_launcher(ChildLauncher::beside_this_program()?, runtime_dir)
}

struct Conn {
    reader: BufReader<tokio::io::Take<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
    child: Option<Child>,
}

impl Conn {
    fn start(launcher: &dyn Launch) -> Result<Self, HelperError> {
        let (stream, child) = launcher.launch().map_err(|_| HelperError::Unreachable)?;
        let mut conn = Self::over(stream).map_err(|_| HelperError::Unreachable);
        if let Ok(c) = &mut conn {
            c.child = child;
        } else if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
        conn
    }

    fn over(stream: StdStream) -> std::io::Result<Self> {
        stream.set_nonblocking(true)?;
        let (read, writer) = tokio::net::UnixStream::from_std(stream)?.into_split();
        Ok(Self {
            reader: BufReader::new(read.take(MAX_RESPONSE_BYTES)),
            writer,
            child: None,
        })
    }

    /// One request, one answer line carrying the same number. Any failure
    /// here means the pair can't be trusted for the next request.
    async fn exchange(&mut self, id: u64, req: &Request) -> Result<Response, HelperError> {
        let mut line = serde_json::to_vec(&Envelope { id, body: req }).map_err(|_| unexpected())?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .await
            .map_err(|_| HelperError::Unreachable)?;
        self.reader.get_mut().set_limit(MAX_RESPONSE_BYTES);
        let mut answer = Vec::new();
        let n = self
            .reader
            .read_until(b'\n', &mut answer)
            .await
            .map_err(|_| HelperError::Unreachable)?;
        if n == 0 {
            // Hung up without answering: it stopped or crashed.
            return Err(HelperError::Unreachable);
        }
        if !answer.ends_with(b"\n") {
            return Err(unexpected());
        }
        let answer: Envelope<Response> =
            serde_json::from_slice(&answer).map_err(|_| unexpected())?;
        if answer.id != id {
            return Err(unexpected());
        }
        Ok(answer.body)
    }
}

impl Conn {
    /// Hangs up and gives the helper [`STOP_GRACE`] to end by itself (it
    /// cleans up on the hang-up: its PAP socket file, for one), then kills
    /// it. Never blocks: the hang-up is now, the wait is on a thread of its
    /// own. Only when the helper is let go of; a helper that failed a call
    /// is killed at once (dropped).
    fn stop(mut self) {
        use std::os::fd::AsRawFd;
        let Some(mut child) = self.child.take() else {
            return;
        };
        let fd = AsRef::<tokio::net::UnixStream>::as_ref(&self.writer).as_raw_fd();
        // SAFETY: shutdown of a socket this connection owns and still holds.
        unsafe { libc::shutdown(fd, libc::SHUT_RDWR) };
        // The helper has its end-of-file already: if this thread can't run
        // (or this process exits first), it still ends by itself.
        let _ = std::thread::Builder::new()
            .name("helper-stop".into())
            .spawn(move || {
                let deadline = Instant::now() + STOP_GRACE;
                while Instant::now() < deadline {
                    match child.try_wait() {
                        Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                        // Ended (or can't be waited for): nothing to kill.
                        _ => return,
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            });
    }
}

/// How long a helper let go of has to end by itself before it is killed.
pub const STOP_GRACE: Duration = Duration::from_millis(500);

impl Drop for Conn {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for RemoteHelper {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.get_mut().take() {
            conn.stop();
        }
    }
}

/// Talks to one helper child at a time, one request at a time.
///
/// The helper is started on first use. If it stops answering in time, hangs
/// up, or answers nonsense, it is killed, the call fails, and the next call
/// starts a fresh one; nothing is retried by itself, so an action is never
/// sent twice. If it can't be started, calls are `Unreachable`. Letting go
/// of it hangs up and gives the helper [`STOP_GRACE`] to end by itself
/// (removing its PAP socket file) before it is killed.
pub struct RemoteHelper {
    launcher: Box<dyn Launch>,
    timeout: Duration,
    conn: tokio::sync::Mutex<Option<Conn>>,
    next_id: std::sync::atomic::AtomicU64,
}

impl RemoteHelper {
    /// The default wait for one answer.
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

    pub fn new(launcher: Box<dyn Launch>) -> Self {
        Self {
            launcher,
            timeout: Self::DEFAULT_TIMEOUT,
            conn: tokio::sync::Mutex::new(None),
            next_id: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sends `req` and keeps the answer `pick` accepts.
    ///
    /// The connection is taken out of its slot for the exchange and put back
    /// only after a complete answer with this request's number and the right
    /// kind (an error answer counts). If the caller stops waiting part way,
    /// the connection is dropped with the call, which kills the helper, so a
    /// late answer can never reach the next call. Any other failure (silent,
    /// gone, garbled, wrong number or kind) also kills it, and the next call
    /// starts a fresh one.
    async fn ask<T>(
        &self,
        req: &Request,
        pick: impl FnOnce(Response) -> Option<T>,
    ) -> Result<T, HelperError> {
        self.ask_within(req, self.timeout, pick).await
    }

    /// As `ask`, waiting at most `timeout`.
    async fn ask_within<T>(
        &self,
        req: &Request,
        timeout: Duration,
        pick: impl FnOnce(Response) -> Option<T>,
    ) -> Result<T, HelperError> {
        let mut slot = self.conn.lock().await;
        let mut conn = match slot.take() {
            Some(c) => c,
            None => Conn::start(&*self.launcher)?,
        };
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let answer = tokio::time::timeout(timeout, conn.exchange(id, req))
            .await
            .unwrap_or_else(|_| Err(HelperError::Failed(SLOW.into())))?;
        match answer {
            Response::Error(e) => {
                *slot = Some(conn);
                Err(e)
            }
            other => match pick(other) {
                Some(v) => {
                    *slot = Some(conn);
                    Ok(v)
                }
                None => Err(unexpected()),
            },
        }
    }
}

fn unexpected() -> HelperError {
    HelperError::Failed(GARBLED.into())
}

#[async_trait]
impl InputHelper for RemoteHelper {
    async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
        self.ask(&Request::Screens, |r| match r {
            Response::Screens(s) => Some(s),
            _ => None,
        })
        .await
    }
    async fn capture(&self, window: Option<&str>) -> Result<Capture, HelperError> {
        let req = Request::Capture {
            window: window.map(str::to_string),
        };
        self.ask(&req, |r| match r {
            Response::Capture(c) => Some(c.into_capture()),
            _ => None,
        })
        .await
    }
    async fn elements(&self) -> Result<Vec<Element>, HelperError> {
        self.ask(&Request::Elements, |r| match r {
            Response::Elements(e) => Some(e),
            _ => None,
        })
        .await
    }
    async fn element_at(&self, p: Point) -> Result<Option<Element>, HelperError> {
        self.ask(&Request::ElementAt { at: p }, |r| match r {
            Response::Element(e) => Some(e),
            _ => None,
        })
        .await
    }
    async fn focused(&self) -> Result<Option<Element>, HelperError> {
        self.ask(&Request::Focused, |r| match r {
            Response::Element(e) => Some(e),
            _ => None,
        })
        .await
    }
    async fn perform(&self, a: &ComputerAction) -> Result<(), HelperError> {
        self.perform_seen(a, None).await
    }
    async fn perform_seen(
        &self,
        a: &ComputerAction,
        pap_seq: Option<u64>,
    ) -> Result<(), HelperError> {
        let req = Request::Perform {
            action: a.clone(),
            pap_seq,
        };
        self.ask(&req, done).await
    }
    async fn user_active_since(&self, t: Instant) -> Result<bool, HelperError> {
        let window_ms = u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.ask(&Request::UserActiveSince { window_ms }, |r| match r {
            Response::Active(a) => Some(a),
            _ => None,
        })
        .await
    }
    async fn bar(&self, state: BarState) -> Result<(), HelperError> {
        self.ask(&Request::Bar { state }, done).await
    }
    async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
        self.ask(&Request::Events, |r| match r {
            Response::Events(e) => Some(e),
            _ => None,
        })
        .await
    }
    async fn open_settings(&self, which: Permission) -> Result<(), HelperError> {
        self.ask(&Request::OpenSettings { which }, done).await
    }
    async fn allow_shared(&self, allow: bool) -> Result<(), HelperError> {
        self.ask(&Request::AllowShared { allow }, done).await
    }
    async fn shared(&self) -> Result<bool, HelperError> {
        self.ask(&Request::Shared, |r| match r {
            Response::Shared(s) => Some(s),
            _ => None,
        })
        .await
    }
    async fn pap_read(&self, req: PapRead) -> Result<PapUpdate, HelperError> {
        let req = Request::PapRead {
            since: req.since,
            scope: req.scope,
            shape: req.shape,
            keep: req.keep,
        };
        // Frames that aren't base64 are a garbled answer: the helper is replaced.
        old_helper(
            self.ask(&req, |r| match r {
                Response::PapFrames { frames } => PapUpdate::from_base64(&frames),
                _ => None,
            })
            .await,
        )
    }
    async fn pap_config(&self, config: PapConfig) -> Result<(), HelperError> {
        old_helper(self.ask(&Request::PapConfig { config }, done).await)
    }
    async fn pap_invoke(&self, invoke: PapInvoke) -> Result<PapInvokeOutcome, HelperError> {
        // The helper may wait for the app and then press: it starts no
        // input past INVOKE_INPUT_BY, well inside this wait.
        let within = self.timeout.max(INVOKE_ANSWER_WITHIN);
        let r = self
            .ask_within(&Request::PapInvoke { invoke }, within, |r| match r {
                Response::PapInvoked(o) => Some(o),
                _ => None,
            })
            .await;
        // A helper from before named actions can't do them.
        match r {
            Err(HelperError::Failed(w)) if w == BAD_REQUEST => {
                Err(HelperError::Failed(CANT_INVOKE.into()))
            }
            other => other,
        }
    }
    async fn pap_files(&self, query: PapFilesQuery) -> Result<PapFiles, HelperError> {
        self.files(query).await
    }
}

impl RemoteHelper {
    /// `pap_files` (Task 17a): a helper from before it can't name files.
    async fn files(&self, query: PapFilesQuery) -> Result<PapFiles, HelperError> {
        let r = self
            .ask(&Request::PapFiles { query }, |r| match r {
                Response::PapFiles(f) => Some(f),
                _ => None,
            })
            .await;
        match r {
            Err(HelperError::Failed(w)) if w == BAD_REQUEST => {
                Err(HelperError::Failed(CANT_NAME_FILES.into()))
            }
            other => other,
        }
    }
}

/// A helper from before PAP doesn't know the PAP requests: it answers them
/// with its "didn't understand" error, which here says what it means.
fn old_helper<T>(r: Result<T, HelperError>) -> Result<T, HelperError> {
    match r {
        Err(HelperError::Failed(w)) if w == BAD_REQUEST => {
            Err(HelperError::Failed(CANT_READ_TREES.into()))
        }
        other => other,
    }
}

fn done(r: Response) -> Option<()> {
    matches!(r, Response::Done).then_some(())
}
