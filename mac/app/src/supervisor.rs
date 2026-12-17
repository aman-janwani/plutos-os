//! The app's own agentd: started with `--with-app`, watched, started again
//! when it ends, and stopped with the app.
//!
//! Who already answers on the socket decides what happens:
//!
//! | Who answers | What the app does |
//! |---|---|
//! | Nobody | Starts its own `Contents/MacOS/agentd --with-app` |
//! | A program in a Homebrew folder (`/Cellar/pikko/`) | `Trouble::Homebrew`; starts nothing until it is gone. "Stop it" runs `brew services stop pikko` |
//! | Its own agentd, left over | Ends that process, waits for it, starts a new one |
//! | Anything else | `Trouble::AnotherCopy` |
//!
//! It never removes a socket file it thinks is stale: agentd's own start
//! does that, and only when nobody answers there.
//!
//! agentd keeps its own log (`--log`), to 1 MB, so the log is looked after
//! even while the app isn't there.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use pikko_ipc::{Request, Response};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, watch};

use crate::client::exchange;
use crate::paths::Paths;
use crate::peer::{peer_pid, peer_program, program_of};

/// The waits before starting again after the first, second and third failed
/// start. A fourth failure is `Trouble::WontStart`.
pub const RETRY_WAITS: [Duration; 3] = [
    Duration::from_millis(200),
    Duration::from_secs(1),
    Duration::from_secs(3),
];

/// How long agentd gets to end after its stdin closes (or after it is asked
/// to end) before it is made to. agentd itself gives requests up to 10 s,
/// then blocking calls 2 s more.
pub const STOP_WAIT: Duration = Duration::from_secs(15);

/// agentd's exit code when it ends to start its new version.
pub const RESTART_EXIT_CODE: i32 = 75;

/// Restarts allowed within [`RESTART_WINDOW`]; each one more counts as a
/// failed start, so an agentd that always asks to restart ends in `WontStart`.
pub const RESTARTS_PER_MINUTE: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(60);

/// Only an agentd that was Ready this long before it ended starts again
/// with a clean count; one that ends sooner (on the app's first request,
/// say) counts as a failed start.
pub const READY_LONG_ENOUGH: Duration = Duration::from_secs(60);

/// The only Homebrews "Stop it" runs, and only when there.
pub const HOMEBREW_BREWS: [&str; 2] = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"];

/// A start that hasn't answered a request by then has failed.
const READY_WITHIN: Duration = Duration::from_secs(20);

/// How long one readiness question may take.
const ASK_WITHIN: Duration = Duration::from_secs(2);

/// How often the socket is looked at again while someone else has it.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// How long `brew services stop` may take.
const BREW_WITHIN: Duration = Duration::from_secs(60);

/// The log is kept to this size (agentd does it, `--log`; the app only
/// before it starts one and when it adds a line of its own)...
pub const LOG_LIMIT: u64 = 1024 * 1024;
/// ...by keeping the newest this many bytes when it grows past it.
const LOG_KEEP: u64 = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// Homebrew's agentd has the socket. `brew` is the Homebrew that runs it.
    Homebrew { brew: PathBuf },
    /// "Stop it" didn't work: `brew` isn't in a usual place, couldn't be
    /// run, failed or took too long. Homebrew's agentd still has the socket.
    HomebrewWontStop { brew: PathBuf },
    /// Some other program has the socket.
    AnotherCopy,
    /// agentd failed to start, and was tried again 3 times.
    WontStart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentHealth {
    Starting,
    /// agentd answered a request.
    Ready,
    Trouble(Trouble),
}

/// Who answers on the socket, when something does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    Homebrew {
        brew: PathBuf,
    },
    /// The app's own agentd, from an earlier run.
    OwnLeftover,
    Another,
}

/// Decides who answers, from the program at the other end (`None`: it
/// can't be told) and the app's own agentd. A program in Homebrew's Cellar is
/// Homebrew's whatever else is true, so it is never ended as the app's own.
pub fn who_answers(peer: Option<&Path>, own: &Path) -> Who {
    let Some(peer) = peer else {
        return Who::Another;
    };
    let text = peer.to_string_lossy();
    if let Some(at) = text.find("/Cellar/pikko/") {
        let prefix = match &text[..at] {
            "" => "/",
            p => p,
        };
        return Who::Homebrew {
            brew: Path::new(prefix).join("bin/brew"),
        };
    }
    if same_file(peer, own) {
        return Who::OwnLeftover;
    }
    Who::Another
}

/// Whether `program` is the file `own` (device and inode), links not
/// followed: an `own` that is a link to another program is not that program.
/// When `own` isn't there to look at, the paths are compared.
fn same_file(program: &Path, own: &Path) -> bool {
    let id = |p: &Path| {
        std::fs::symlink_metadata(p)
            .ok()
            .map(|m| (m.dev(), m.ino()))
    };
    match (id(program), id(own)) {
        (Some(a), Some(b)) => a == b,
        (_, None) => program == own,
        (None, Some(_)) => false,
    }
}

/// How a wait for a process ended.
#[derive(Debug, PartialEq, Eq)]
enum Waited {
    Gone,
    StillThere,
    /// The app is quitting.
    Quit,
}

fn gone(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process is there.
    let r = unsafe { libc::kill(pid, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

async fn wait_gone(
    pid: i32,
    within: Duration,
    commands: &mut mpsc::UnboundedReceiver<Order>,
) -> Waited {
    let end = tokio::time::Instant::now() + within;
    loop {
        if gone(pid) {
            return Waited::Gone;
        }
        if tokio::time::Instant::now() >= end {
            return Waited::StillThere;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            c = commands.recv() => if c.is_none() { return Waited::Quit },
        }
    }
}

/// Ends process `pid` if it runs `own`, and waits until it is gone. One that
/// is `finishing` (it no longer answers: its app went and it finishes what
/// was under way) first gets [`STOP_WAIT`] to end by itself. Then it is
/// asked, and made to [`STOP_WAIT`] later. `StillThere` when it isn't `own`
/// (it is left alone) or couldn't be ended. Every wait ends when the app quits.
async fn end_own(
    pid: i32,
    own: &Path,
    finishing: bool,
    commands: &mut mpsc::UnboundedReceiver<Order>,
) -> Waited {
    let is_own = |pid| program_of(pid).is_some_and(|p| same_file(&p, own));
    if !is_own(pid) {
        return Waited::StillThere;
    }
    if finishing {
        match wait_gone(pid, STOP_WAIT, commands).await {
            Waited::StillThere => {}
            done => return done,
        }
        if !is_own(pid) {
            return Waited::StillThere;
        }
    }
    // SAFETY: kill only sends a signal.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    match wait_gone(pid, STOP_WAIT, commands).await {
        Waited::StillThere => {}
        done => return done,
    }
    if is_own(pid) {
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    wait_gone(pid, Duration::from_secs(2), commands).await
}

/// Ends process `pid` if it runs `own` (see `end_own`): asked first, made to
/// after [`STOP_WAIT`]. False when it isn't `own` (it is left alone) or
/// couldn't be ended. Blocks.
pub fn end_leftover(pid: i32, own: &Path) -> bool {
    let (_keep, mut never) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("the runtime starts");
    runtime.block_on(end_own(pid, own, false, &mut never)) == Waited::Gone
}

/// Keeps agentd's log to [`LOG_LIMIT`]: when it is larger, only the newest
/// lines (about half of it) stay. agentd appends to it meanwhile; a line it
/// writes while this runs may be lost, never written over.
pub fn trim_log(path: &Path) -> std::io::Result<()> {
    let mut file = OpenOptions::new().read(true).append(true).open(path)?;
    let len = file.metadata()?.len();
    if len <= LOG_LIMIT {
        return Ok(());
    }
    file.seek(SeekFrom::Start(len - LOG_KEEP))?;
    let mut tail = Vec::with_capacity(LOG_KEEP as usize);
    (&mut file).take(LOG_KEEP).read_to_end(&mut tail)?;
    // From the first whole line.
    let start = tail.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
    file.set_len(0)?;
    file.write_all(&tail[start..])
}

fn open_log(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// A line of the app's own in agentd's log.
fn note(log: &Path, words: &str) {
    let _ = trim_log(log);
    if let Ok(mut f) = open_log(log) {
        let _ = writeln!(f, "Plutos: {words}");
    }
}

enum Order {
    TryAgain,
    StopHomebrew,
}

type See = Box<dyn Fn(&StdUnixStream) -> Option<PathBuf> + Send>;

/// What the supervisor takes from the system, which tests replace.
#[doc(hidden)]
pub struct Hooks {
    /// Which program answers on a connection.
    pub see: See,
    /// The Homebrews "Stop it" may run.
    pub brews: Vec<PathBuf>,
}

impl Default for Hooks {
    fn default() -> Hooks {
        Hooks {
            see: Box::new(peer_program::<StdUnixStream>),
            brews: HOMEBREW_BREWS.iter().map(PathBuf::from).collect(),
        }
    }
}

/// Runs the app's agentd on a thread of its own, with its own tokio runtime;
/// the main thread stays free for macOS. Dropping it is [`Supervisor::shutdown`].
pub struct Supervisor {
    commands: Option<mpsc::UnboundedSender<Order>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Supervisor {
    pub fn start(paths: Paths) -> (Supervisor, watch::Receiver<AgentHealth>) {
        Self::start_with(paths, Hooks::default())
    }

    /// `start`, with what it takes from the system replaced (tests use it to
    /// play other programs).
    #[doc(hidden)]
    pub fn start_with(paths: Paths, hooks: Hooks) -> (Supervisor, watch::Receiver<AgentHealth>) {
        let (health, rx) = watch::channel(AgentHealth::Starting);
        let (commands, received) = mpsc::unbounded_channel();
        let thread = std::thread::Builder::new()
            .name("agentd".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("the runtime starts");
                runtime.block_on(supervise(paths, hooks, received, health));
            })
            .expect("the thread starts");
        (
            Supervisor {
                commands: Some(commands),
                thread: Some(thread),
            },
            rx,
        )
    }

    /// After `WontStart` (or any trouble): look and start all over.
    pub fn try_again(&self) {
        self.send(Order::TryAgain);
    }

    /// The person pressed "Stop it": `brew services stop pikko`, then start
    /// ours once Homebrew's is gone. Only while `Trouble::Homebrew` (or
    /// `HomebrewWontStop`, to try again), and only with a brew in
    /// [`HOMEBREW_BREWS`].
    pub fn stop_homebrew(&self) {
        self.send(Order::StopHomebrew);
    }

    /// Closes agentd's stdin and waits until it has ended: it finishes what
    /// is under way (the current file) first, and is made to end only after
    /// [`STOP_WAIT`]. Blocks.
    pub fn shutdown(self) {}

    fn send(&self, c: Order) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(c);
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        // The closed channel is what tells the thread to stop.
        self.commands.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn set(health: &watch::Sender<AgentHealth>, now: AgentHealth) {
    health.send_if_modified(|h| {
        if *h == now {
            return false;
        }
        *h = now;
        true
    });
}

enum Found {
    Nobody,
    Someone { who: Who, pid: Option<i32> },
}

/// Who is on the socket now. Connecting isn't asking: a process may accept
/// and never answer (an agentd finishing up does), and that still counts.
fn look(socket: &Path, own: &Path, see: &See) -> Found {
    let Ok(stream) = StdUnixStream::connect(socket) else {
        return Found::Nobody;
    };
    let who = who_answers(see(&stream).as_deref(), own);
    Found::Someone {
        who,
        pid: peer_pid(&stream),
    }
}

/// What a wait for the person ended with.
enum Woken {
    Shutdown,
    TryAgain,
    StopHomebrew,
    Timeout,
}

async fn wait_for_person(
    commands: &mut mpsc::UnboundedReceiver<Order>,
    within: Option<Duration>,
) -> Woken {
    let next = async {
        match commands.recv().await {
            None => Woken::Shutdown,
            Some(Order::TryAgain) => Woken::TryAgain,
            Some(Order::StopHomebrew) => Woken::StopHomebrew,
        }
    };
    match within {
        Some(d) => tokio::time::timeout(d, next)
            .await
            .unwrap_or(Woken::Timeout),
        None => next.await,
    }
}

/// Waits `d`; false when the app is shutting down meanwhile.
async fn pause(d: Duration, commands: &mut mpsc::UnboundedReceiver<Order>) -> bool {
    let end = tokio::time::Instant::now() + d;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(end) => return true,
            c = commands.recv() => if c.is_none() { return false },
        }
    }
}

async fn supervise(
    paths: Paths,
    hooks: Hooks,
    mut commands: mpsc::UnboundedReceiver<Order>,
    health: watch::Sender<AgentHealth>,
) {
    let own = paths.agentd();
    let mut failures = 0usize;
    let mut restarts: VecDeque<tokio::time::Instant> = VecDeque::new();
    // Set when "Stop it" didn't work, until Homebrew's agentd is gone or the
    // person tries again.
    let mut brew_failed = false;
    loop {
        let found = look(&paths.socket, &own, &hooks.see);
        if !matches!(
            found,
            Found::Someone {
                who: Who::Homebrew { .. },
                ..
            }
        ) {
            brew_failed = false;
        }
        match found {
            Found::Nobody => {}
            Found::Someone {
                who: Who::OwnLeftover,
                pid: Some(pid),
            } => {
                note(
                    &paths.log,
                    "an agentd of this app was left running; ending it",
                );
                // One that no longer answers is finishing its last work after
                // its app went (`--with-app`): it gets the time it takes, and
                // is asked to end only after that. One that still answers is
                // asked at once.
                let finishing = !answers(&paths.socket, Some(pid)).await;
                match end_own(pid, &own, finishing, &mut commands).await {
                    Waited::Quit => return,
                    Waited::Gone => {}
                    Waited::StillThere => {
                        set(&health, AgentHealth::Trouble(Trouble::AnotherCopy));
                        if let Woken::Shutdown =
                            wait_for_person(&mut commands, Some(LOOK_AGAIN)).await
                        {
                            return;
                        }
                    }
                }
                continue;
            }
            Found::Someone {
                who: Who::Homebrew { brew },
                ..
            } => {
                let trouble = if brew_failed {
                    Trouble::HomebrewWontStop { brew: brew.clone() }
                } else {
                    Trouble::Homebrew { brew: brew.clone() }
                };
                set(&health, AgentHealth::Trouble(trouble));
                match wait_for_person(&mut commands, Some(LOOK_AGAIN)).await {
                    Woken::Shutdown => return,
                    Woken::StopHomebrew => {
                        match stop_homebrew(&brew, &hooks.brews, &paths.log, &mut commands).await {
                            Brew::Quit => return,
                            Brew::Stopped => brew_failed = false,
                            Brew::Failed => brew_failed = true,
                        }
                    }
                    Woken::TryAgain => brew_failed = false,
                    Woken::Timeout => {}
                }
                continue;
            }
            Found::Someone { .. } => {
                set(&health, AgentHealth::Trouble(Trouble::AnotherCopy));
                if let Woken::Shutdown = wait_for_person(&mut commands, Some(LOOK_AGAIN)).await {
                    return;
                }
                continue;
            }
        }

        set(&health, AgentHealth::Starting);
        let ready_for = match run_child(&paths, &mut commands, &health).await {
            Ended::Shutdown => return,
            Ended::Restart => {
                let now = tokio::time::Instant::now();
                while restarts.front().is_some_and(|t| now - *t > RESTART_WINDOW) {
                    restarts.pop_front();
                }
                restarts.push_back(now);
                if restarts.len() <= RESTARTS_PER_MINUTE {
                    // Not a failure; the short wait only keeps one that
                    // asks for this at once from starting in a tight loop.
                    if !pause(RETRY_WAITS[0], &mut commands).await {
                        return;
                    }
                    continue;
                }
                note(
                    &paths.log,
                    "agentd restarted too often; counting it as a failure",
                );
                None
            }
            Ended::Failed { ready_for } => ready_for,
        };
        if ready_for.is_some_and(|d| d >= READY_LONG_ENOUGH) {
            failures = 0;
        }
        failures += 1;
        if failures > RETRY_WAITS.len() {
            set(&health, AgentHealth::Trouble(Trouble::WontStart));
            loop {
                match wait_for_person(&mut commands, None).await {
                    Woken::Shutdown => return,
                    Woken::TryAgain => break,
                    _ => {}
                }
            }
            failures = 0;
            restarts.clear();
            continue;
        }
        if !pause(RETRY_WAITS[failures - 1], &mut commands).await {
            return;
        }
    }
}

/// How "Stop it" went.
enum Brew {
    Stopped,
    Failed,
    Quit,
}

/// Runs `brew services stop pikko` and waits for it, at most
/// [`BREW_WITHIN`]. Only a brew in `allowed` that is there is run. `Quit`
/// when the app quits meanwhile; brew is then left to finish on its own.
async fn stop_homebrew(
    brew: &Path,
    allowed: &[PathBuf],
    log: &Path,
    commands: &mut mpsc::UnboundedReceiver<Order>,
) -> Brew {
    if !allowed.iter().any(|a| a == brew) || !brew.is_file() {
        note(
            log,
            "Homebrew's agentd isn't run by a Homebrew in a usual place, so I didn't stop it",
        );
        return Brew::Failed;
    }
    note(log, "stopping Homebrew's agentd: brew services stop pikko");
    let mut command = Command::new(brew);
    command
        .args(["services", "stop", "pikko"])
        .stdin(Stdio::null())
        .kill_on_drop(false);
    match open_log(log).and_then(|f| Ok((f.try_clone()?, f))) {
        Ok((o, e)) => command.stdout(o).stderr(e),
        Err(_) => command.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            note(log, &format!("I couldn't run brew: {e}"));
            return Brew::Failed;
        }
    };
    let end = tokio::time::Instant::now() + BREW_WITHIN;
    loop {
        tokio::select! {
            status = child.wait() => {
                return match status {
                    Ok(s) if s.success() => Brew::Stopped,
                    Ok(s) => {
                        note(log, &format!("brew couldn't stop it ({s})"));
                        Brew::Failed
                    }
                    Err(e) => {
                        note(log, &format!("I lost track of brew: {e}"));
                        Brew::Failed
                    }
                };
            }
            _ = tokio::time::sleep_until(end) => {
                note(log, "brew took too long");
                return Brew::Failed;
            }
            c = commands.recv() => if c.is_none() { return Brew::Quit },
        }
    }
}

enum Ended {
    /// The app is quitting, and agentd has ended.
    Shutdown,
    /// agentd ended to start its new version.
    Restart,
    Failed {
        /// How long it had been Ready, if it was.
        ready_for: Option<Duration>,
    },
}

fn ended(status: std::io::Result<ExitStatus>, ready_for: Option<Duration>, log: &Path) -> Ended {
    match status {
        Ok(s) if s.code() == Some(RESTART_EXIT_CODE) => Ended::Restart,
        Ok(s) => {
            note(log, &format!("agentd ended ({s})"));
            Ended::Failed { ready_for }
        }
        Err(e) => {
            note(log, &format!("I lost track of agentd: {e}"));
            Ended::Failed { ready_for }
        }
    }
}

/// Starts agentd and watches it until it ends or the app quits.
async fn run_child(
    paths: &Paths,
    commands: &mut mpsc::UnboundedReceiver<Order>,
    health: &watch::Sender<AgentHealth>,
) -> Ended {
    let _ = trim_log(&paths.log);
    let mut command = Command::new(paths.agentd());
    command
        .arg("--with-app")
        .arg("--socket")
        .arg(&paths.socket)
        .arg("--log")
        .arg(&paths.log)
        .stdin(Stdio::piped())
        .kill_on_drop(false);
    let (set_env, clear_env) = paths.agentd_env();
    command.envs(set_env);
    for name in clear_env {
        command.env_remove(name);
    }
    // agentd keeps the log itself (`--log`), so its output never depends on
    // the app being there to pass it on (it goes on for a while after the
    // app). What comes before it has opened it goes to the same file.
    match open_log(&paths.log).and_then(|f| Ok((f.try_clone()?, f))) {
        Ok((o, e)) => command.stdout(o).stderr(e),
        Err(_) => command.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            note(&paths.log, &format!("I couldn't start agentd: {e}"));
            return Ended::Failed { ready_for: None };
        }
    };
    let pid = child.id().map(|p| p as i32);
    // Held until the app quits: closing it is how agentd is told to end.
    let stdin = child.stdin.take();

    let deadline = tokio::time::Instant::now() + READY_WITHIN;
    loop {
        tokio::select! {
            status = child.wait() => return ended(status, None, &paths.log),
            c = commands.recv() => {
                if c.is_none() {
                    stop(child, stdin, &paths.log).await;
                    return Ended::Shutdown;
                }
                continue;
            }
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
        if answers(&paths.socket, pid).await {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            note(&paths.log, "agentd didn't answer in time");
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Ended::Failed { ready_for: None };
        }
    }
    set(health, AgentHealth::Ready);
    let ready_at = tokio::time::Instant::now();
    loop {
        tokio::select! {
            status = child.wait() => return ended(status, Some(ready_at.elapsed()), &paths.log),
            c = commands.recv() => {
                if c.is_none() {
                    stop(child, stdin, &paths.log).await;
                    return Ended::Shutdown;
                }
            }
        }
    }
}

/// Ready means it answered a real request, and that it was our agentd that
/// did: connecting alone proves nothing.
async fn answers(socket: &Path, pid: Option<i32>) -> bool {
    let Ok(stream) = tokio::net::UnixStream::connect(socket).await else {
        return false;
    };
    if pid.is_none() || peer_pid(&stream) != pid {
        return false;
    }
    matches!(
        tokio::time::timeout(ASK_WITHIN, exchange(stream, &Request::Status)).await,
        Ok(Ok(Response::Status(_)))
    )
}

/// Closes agentd's stdin and waits for it to end: [`STOP_WAIT`], then it is
/// made to.
async fn stop(mut child: Child, stdin: Option<ChildStdin>, log: &Path) {
    drop(stdin);
    if tokio::time::timeout(STOP_WAIT, child.wait()).await.is_err() {
        note(log, "agentd didn't end in time; making it");
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_log_keeps_its_newest_whole_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("agentd.log");
        let mut text = String::new();
        let mut n = 0;
        while text.len() < 3 * 1024 * 1024 {
            text.push_str(&format!("line {n}\n"));
            n += 1;
        }
        std::fs::write(&log, &text).unwrap();
        trim_log(&log).unwrap();
        let kept = std::fs::read_to_string(&log).unwrap();
        assert!(kept.len() as u64 <= LOG_LIMIT);
        assert!(kept.len() as u64 > LOG_KEEP - 100);
        assert!(kept.starts_with("line "), "{:?}", &kept[..20]);
        assert!(kept.ends_with(&format!("line {}\n", n - 1)));
        assert!(text.ends_with(&kept));
    }

    #[test]
    fn a_small_log_is_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("agentd.log");
        std::fs::write(&log, "one\ntwo\n").unwrap();
        trim_log(&log).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "one\ntwo\n");
    }
}
