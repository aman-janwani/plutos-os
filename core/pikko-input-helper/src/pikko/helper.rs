use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use pap_schema::StringTable;
use pikko_agent::computer::pap::{
    MAX_INVOKE_TIMEOUT_MS, Mark, PapConfig, PapFiles, PapFilesQuery, PapInvoke, PapInvokeOutcome,
    PapRead, PapScope, PapUpdate, marks_problem,
};
use pikko_agent::computer::{
    BarState, Capture, ComputerAction, Element, HelperError, HelperEvent, InputHelper, Point, Rect,
};

use super::a11y_switch::{A11ySwitch, ZbusA11yStatus};
use super::activity::{Activity, PauseLatch};
use super::atspi::{AtspiRead, AtspiTree, NodeRef, ZbusAtspi};
use super::breakflag::BreakFlag;
use super::capture::WindowSource;
use super::config::PikkoConfig;
use super::elements::{self, NoShellGuard, Seen, ShellGuard};
use super::input::{Pad, WlInput};
use super::keymap::{CANT_TYPE, TypeStep, key_plan, shortcut_plan, type_plan};
use super::layout::{OutputInfo, RgbaFrame};
use super::perform::{self, Act};
use super::toplevels::LiveSource;
use super::windows::{CompWindow, proc_scope_app_id};
use super::wl::WlHandle;
use super::xkb::XkbLookup;
use crate::pap::bridge_act::{self, BridgeBus, BridgeJob, BridgeRate, BusDone, Gate};
use crate::pap::browser::{BrowserDoor, HOST_EXE, Owners, PeerRules, socket_in};
use crate::pap::consumer::Consumer;
use crate::pap::desktop::{Desktop, SourceRef, View};
use crate::pap::ink::{Ink, Shot};
use crate::pap::invoke::{self, InvokeEnv, RequestIds};
use crate::pap::serve::{serve, serve_into};
use crate::pap::sources::{self, SharedSources};
use crate::pap::teach::{Drawn, Pinned, Scene, marks_json, resolve};
use zeroize::Zeroize;

/// Says how many windows and shell surfaces have their app's own tree
/// (counts only); `Desktop::build` reads those from it (Task 16). Only
/// when the counts change, so a session's reads don't fill the journal.
fn log_native(native: &SharedSources, view: &View) {
    static LAST: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);
    let counts = {
        let all = native.lock().unwrap_or_else(|e| e.into_inner());
        (
            sources::window_sources(&all, view.windows).len(),
            sources::shell_sources(&all).len(),
        )
    };
    if let Some((windows, shell)) = native_line_due(&LAST, counts) {
        eprintln!(
            "pap read: {windows} window(s) and {shell} shell surface(s) have their app's own tree"
        );
    }
}

/// `now` when it differs from the counts last logged (none at first: the
/// first nonzero counts are logged), recording it.
fn native_line_due(
    last: &std::sync::Mutex<Option<(usize, usize)>>,
    now: (usize, usize),
) -> Option<(usize, usize)> {
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    let was = last.unwrap_or((0, 0));
    *last = Some(now);
    (was != now).then_some(now)
}

/// The virtual devices and the layout they type with, made on first use.
struct Input {
    pad: Pad<WlInput>,
    lookup: XkbLookup,
}

/// See `PikkoHelper::rings`.
#[derive(Default)]
struct Rings {
    live: Option<Consumer>,
    /// When connecting last failed. Reads go on without rings.
    failed: Option<Instant>,
}

pub struct PikkoHelper {
    pub(super) config: PikkoConfig,
    /// Tripped by the pause latch (Task 22): a running `Type` or drag stops.
    break_flag: BreakFlag,
    input: Arc<std::sync::Mutex<Option<Input>>>,
    /// The shell's guard (R5): the D-Bus client in a real run (`with_guard`),
    /// and when none was given every read is refused; `--fake-guard` stands
    /// one in.
    pub(super) guard: Arc<dyn ShellGuard>,
    /// Set for one `--even-while-sharing` session: `guard` then leaves a
    /// shared screen out of its answer.
    allow_shared: Arc<std::sync::atomic::AtomicBool>,
    /// What a real key or the mouse does while a session is on (R6).
    latch: Arc<PauseLatch>,
    /// The hardware-input watcher, started on first use.
    activity: std::sync::Mutex<Option<Activity>>,
    /// The AT-SPI reader, connected on first use.
    atspi: Arc<std::sync::Mutex<Option<AtspiTree<ZbusAtspi>>>>,
    /// A text-loop session reads (from `pap_config` to `pap_end`): the
    /// AT-SPI reader listens to the apps' events meanwhile, and only then.
    listening: Arc<std::sync::atomic::AtomicBool>,
    /// The PAP desktop tree's ids and the trees sent lately (Task 4).
    pub(super) desktop: Arc<std::sync::Mutex<Desktop>>,
    /// agentd's `[pap]` values, from its last `PapConfig`.
    // Kept now, read from Task 29 (the settle stage) and Task 35 (canvases).
    pub(super) pap_config: std::sync::Mutex<PapConfig>,
    /// Each canvas node's pictures (Task 35), until the rights change or
    /// the session ends.
    pub(super) canvases: tokio::sync::Mutex<crate::pap::canvas::Canvases>,
    /// The apps' rights the text-loop session decided (Task 24), until
    /// `pap_end`; None: today's loop, input goes by the other rules only.
    pub(super) pap_rights: Arc<std::sync::Mutex<Option<invoke::Decided>>>,
    /// The sites' rights the text-loop session decided (Task 44a), until
    /// `pap_end`: a browser's page is read only with its site's `see`, and
    /// used only with its `act`.
    pub(super) pap_sites: Arc<std::sync::Mutex<Option<invoke::Decided>>>,
    /// Teaching marks pinned to nodes (PAP Task 32), the task that follows
    /// them while there are any, and the lock that sends one push at a time.
    teach: Arc<std::sync::Mutex<Pinned>>,
    teach_task: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    teach_one: Arc<tokio::sync::Mutex<()>>,
    /// The shell's Stop, Pause and Resume a wait heard (Task 28), until
    /// `events` gives them to agentd.
    held_events: std::sync::Mutex<Vec<HelperEvent>>,
    /// Invoke request ids (Task 17): each sent once, never again.
    request_ids: RequestIds,
    /// Trees from the apps themselves, from their rings (`rings`).
    native: SharedSources,
    /// The connection that brings apps' rings, only while somebody reads
    /// trees.
    rings: tokio::sync::Mutex<Rings>,
    /// The browser add-on's way in (Task 44c): its socket, only while a
    /// session that decided sites reads.
    browser_door: tokio::sync::Mutex<Option<BrowserDoor>>,
    /// The sites the add-on may read: those the session gave `see`.
    browser_sites: tokio::sync::watch::Sender<Vec<String>>,
    /// The browser's way in couldn't be opened, and that was said once.
    browser_said: std::sync::atomic::AtomicBool,
    /// Wait between choosing the output and requesting the copy.
    #[cfg(feature = "test-hooks")]
    pub(super) delay_before_copy: Option<std::time::Duration>,
    /// In a session with decided rights: wait between the copy and the
    /// second read of the window list.
    #[cfg(feature = "test-hooks")]
    pub(super) delay_after_copy: Option<std::time::Duration>,
    /// With `PIKKO_HELPER_TEST_INVOKE_IN_NEXT_WAIT_MS` (test builds): the
    /// named action asked last, held to run that long into the next wait.
    /// One helper answers one request at a time, so this is the only way a
    /// rig test can have the agent press something during a wait.
    #[cfg(feature = "test-hooks")]
    held_invoke: std::sync::Mutex<Option<(PapInvoke, std::time::Duration)>>,
    /// How many held actions ran (test builds).
    #[cfg(feature = "test-hooks")]
    held_runs: std::sync::atomic::AtomicUsize,
    /// The connection thread to the trusted display, started on first use.
    pub(super) wl: tokio::sync::Mutex<Option<Arc<WlHandle>>>,
    /// The latest screen picture, in memory only and overwritten by the next.
    #[allow(dead_code)] // read by the look pipeline (Tasks 20 and 23)
    pub(super) latest: tokio::sync::Mutex<Option<RgbaFrame>>,
    /// The live window list `capture` and `elements` follow.
    pub(super) windows: Arc<dyn WindowSource>,
    /// The apps' accessibility actions in the last second (Task 41).
    bridge_rate: BridgeRate,
    /// The accessibility switch while PAP reads and actions come (R16, Task
    /// 41): see [`Linger`].
    linger: Arc<std::sync::Mutex<Option<Linger>>>,
    /// The task that lets the switch go once nothing has read for
    /// [`A11Y_IDLE`] is running.
    releaser: std::sync::atomic::AtomicBool,
}

/// How long the accessibility switch stays on after the last PAP read or
/// accessibility action: a few seconds, longer than a read may take
/// (`read_plan::READ_TIME`).
const A11Y_IDLE: std::time::Duration = std::time::Duration::from_secs(8);

/// The accessibility switch, turned on by a PAP read or an accessibility
/// action (R16) and put back once none has come for [`A11Y_IDLE`]: so
/// reads close together keep what their apps' events didn't name, and if
/// agentd stops asking (it ended, or died) everything is let go within
/// seconds. After letting go the next read reads everything again.
struct Linger {
    status: ZbusA11yStatus,
    /// It was off: put it back off at the end.
    restore: bool,
    last: Instant,
}

/// Turns the switch on for a read or an action (blocking), or notes that it
/// is still in use. True when it wasn't on for us just before: the apps that
/// need it said nothing meanwhile, so the next read walks afresh.
fn a11y_touch(slot: &std::sync::Mutex<Option<Linger>>) -> bool {
    use super::a11y_switch::A11yStatus;
    let mut held = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = held.as_mut() {
        l.last = Instant::now();
        return false;
    }
    let Ok(status) = ZbusA11yStatus::connect() else {
        return true;
    };
    let restore = !status.get().unwrap_or(false) && status.set(true);
    *held = Some(Linger {
        status,
        restore,
        last: Instant::now(),
    });
    true
}

/// Lets the switch go (blocking) when it has been idle for [`A11Y_IDLE`],
/// or now with `force`. The next read reads in full, since apps may say
/// nothing of what changed while the switch is off. The switch
/// goes off while the slot is still held, so a read that starts meanwhile
/// finds it off and turns it on again itself. With no switch held at all
/// (the status couldn't be reached), nothing kept may be trusted either.
fn a11y_release(
    slot: &std::sync::Mutex<Option<Linger>>,
    atspi: &std::sync::Mutex<Option<AtspiTree<ZbusAtspi>>>,
    force: bool,
) {
    use super::a11y_switch::A11yStatus;
    let stop = {
        let mut held = slot.lock().unwrap_or_else(|e| e.into_inner());
        let idle = held
            .as_ref()
            .map(|l| force || l.last.elapsed() >= A11Y_IDLE);
        match idle {
            None => true,
            Some(false) => false,
            Some(true) => {
                // Off while the slot is still held.
                if let Some(l) = held.take()
                    && l.restore
                {
                    l.status.set(false);
                }
                true
            }
        }
    };
    if !stop {
        return;
    }
    // Not while a read holds the tree: it touched the switch, and stops
    // nothing of its own.
    let Ok(mut tree) = atspi.try_lock() else {
        return;
    };
    if let Some(t) = tree.as_mut()
        && (force || slot.lock().unwrap_or_else(|e| e.into_inner()).is_none())
    {
        t.note_gap();
    }
}

use pikko_agent::computer::pap::wire::LESSON_REFUSES;

impl PikkoHelper {
    /// Every canvas's kept picture goes, and the canvas copies' session
    /// closes (Task 35): the rights changed, or the session ended.
    async fn end_canvases(&self) {
        self.canvases.lock().await.clear();
        if let Some(wl) = self.wl.lock().await.as_ref() {
            wl.canvas_end();
        }
    }
}

impl PikkoHelper {
    /// A named action (Task 17), done now.
    async fn invoke_now(&self, inv: PapInvoke) -> Result<PapInvokeOutcome, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        // The shell is asked first (R5): a locked or shared screen is refused,
        // and while a system prompt is open nothing is done.
        let state = elements::check(&*self.guard).await?;
        if state.system_prompt {
            return Ok(PapInvokeOutcome::HandOver(SYSTEM_PROMPT_OPEN.into()));
        }
        let mut inv = inv;
        // agentd bounds it too; the helper's own bounds stand whoever asks.
        inv.timeout_ms = inv.timeout_ms.clamp(100, MAX_INVOKE_TIMEOUT_MS);
        invoke::invoke(
            &self.desktop,
            &self.native,
            &self.request_ids,
            &LiveEnv(self),
            inv,
        )
        .await
    }

    /// A wait for a condition (Task 28), begun now.
    async fn wait_now(
        &self,
        cond: &str,
        timeout: std::time::Duration,
    ) -> Result<pap_tree::WaitOutcome, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        // A locked or shared screen is refused, as for any read, and while
        // a system prompt is open nothing is read.
        let state = elements::check(&*self.guard).await?;
        if state.system_prompt {
            return Err(HelperError::Failed(SYSTEM_PROMPT_OPEN.into()));
        }
        // A wait before any read still watches the apps' own trees, and
        // the student's own input.
        self.follow_rings().await;
        self.ensure_activity();
        crate::pap::serve::serve_wait(
            &self.desktop,
            &self.native,
            cond,
            timeout,
            self,
            &self.config.waits,
        )
        .await
    }

    pub fn new(config: PikkoConfig) -> Self {
        let windows: Arc<dyn WindowSource> = Arc::new(LiveSource::new(config.display.clone()));
        let break_flag = BreakFlag::new();
        let allow_shared = Arc::new(std::sync::atomic::AtomicBool::new(false));
        Self {
            guard: Arc::new(elements::SharedOk::new(
                Arc::new(NoShellGuard),
                allow_shared.clone(),
            )),
            allow_shared,
            config,
            wl: tokio::sync::Mutex::new(None),
            latest: tokio::sync::Mutex::new(None),
            windows,
            latch: Arc::new(PauseLatch::new(break_flag.clone())),
            activity: std::sync::Mutex::new(None),
            break_flag,
            input: Arc::new(std::sync::Mutex::new(None)),
            atspi: Arc::new(std::sync::Mutex::new(None)),
            listening: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            desktop: Arc::new(std::sync::Mutex::new(Desktop::new())),
            pap_config: std::sync::Mutex::new(PapConfig::default()),
            canvases: tokio::sync::Mutex::new(crate::pap::canvas::Canvases::default()),
            pap_rights: Arc::new(std::sync::Mutex::new(None)),
            pap_sites: Arc::new(std::sync::Mutex::new(None)),
            teach: Arc::default(),
            teach_task: std::sync::Mutex::new(None),
            teach_one: Arc::default(),
            held_events: std::sync::Mutex::default(),
            request_ids: RequestIds::new(),
            native: SharedSources::default(),
            rings: tokio::sync::Mutex::default(),
            browser_door: tokio::sync::Mutex::new(None),
            browser_sites: tokio::sync::watch::Sender::new(Vec::new()),
            browser_said: std::sync::atomic::AtomicBool::new(false),
            bridge_rate: BridgeRate::default(),
            linger: Arc::new(std::sync::Mutex::new(None)),
            releaser: std::sync::atomic::AtomicBool::new(false),
            #[cfg(feature = "test-hooks")]
            delay_before_copy: std::env::var("PIKKO_HELPER_DELAY_BEFORE_COPY_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .map(std::time::Duration::from_millis),
            #[cfg(feature = "test-hooks")]
            delay_after_copy: std::env::var("PIKKO_HELPER_DELAY_AFTER_COPY_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .map(std::time::Duration::from_millis),
            #[cfg(feature = "test-hooks")]
            held_invoke: std::sync::Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            held_runs: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    #[cfg(feature = "test-hooks")]
    pub fn with_fake_guard(mut self, file: std::path::PathBuf) -> Self {
        self.guard = Arc::new(elements::SharedOk::new(
            Arc::new(elements::FileGuard(file)),
            self.allow_shared.clone(),
        ));
        self
    }

    /// Uses `guard` to reach the shell.
    pub fn with_guard(mut self, guard: Arc<dyn ShellGuard>) -> Self {
        self.guard = Arc::new(elements::SharedOk::new(guard, self.allow_shared.clone()));
        self
    }

    /// Reads the windows and the accessibility tree once, on a blocking
    /// thread. The accessibility switch is on for the length of the read and
    /// put back after (R16).
    async fn read_seen(&self, screens: Vec<Rect>, want_focus: bool) -> Result<Seen, HelperError> {
        let windows = self.windows.clone();
        let atspi = self.atspi.clone();
        let never_show = self.config.never_show.clone();
        let listen = self.listening.load(std::sync::atomic::Ordering::SeqCst);
        tokio::task::spawn_blocking(move || {
            let list = windows
                .windows()
                .map_err(|_| HelperError::Failed("I can't list the windows right now.".into()))?;
            let status = ZbusA11yStatus::connect();
            let _switch = status.as_ref().ok().map(|s| A11ySwitch::on(s));
            let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                // A bus that can't be reached reads nothing: every window is hidden whole.
                *slot = ZbusAtspi::connect()
                    .ok()
                    .map(|r| AtspiTree::new(r, Vec::new()));
            }
            if let Some(t) = slot.as_mut() {
                t.set_listening(listen);
                t.set_window_refs(windows.a11y_refs());
            }
            Ok(elements::collect(
                slot.as_mut(),
                &list,
                &never_show,
                &screens,
                &proc_scope_app_id,
                want_focus,
            ))
        })
        .await
        .map_err(|_| HelperError::Failed("I couldn't read the screen.".into()))?
    }

    /// Reads the desktop for PAP after the guard answered `state`: runs `f`
    /// on the desktop, the AT-SPI reader and what the read sees, on a
    /// blocking thread, with the accessibility switch on for the length of
    /// the read (R16).
    async fn on_desktop<T: Send + 'static>(
        &self,
        state: &elements::GuardState,
        screens: Vec<Rect>,
        f: impl FnOnce(&mut Desktop, Option<&mut AtspiTree<ZbusAtspi>>, &View) -> T + Send + 'static,
    ) -> Result<T, HelperError> {
        let (windows, atspi, desktop, native) = (
            self.windows.clone(),
            self.atspi.clone(),
            self.desktop.clone(),
            self.native.clone(),
        );
        let never_show = self.config.never_show.clone();
        let listen = self.listening.load(std::sync::atomic::Ordering::SeqCst);
        let system_prompt = state.system_prompt;
        let protected: Vec<Rect> = state.protected.iter().map(|p| p.rect).collect();
        self.ensure_releaser();
        let linger = self.linger.clone();
        tokio::task::spawn_blocking(move || {
            let list = windows
                .windows()
                .map_err(|_| HelperError::Failed("I can't list the windows right now.".into()))?;
            let gap = a11y_touch(&linger);
            let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                // A bus that can't be reached reads nothing: every window is hidden whole.
                *slot = ZbusAtspi::connect()
                    .ok()
                    .map(|r| AtspiTree::new(r, Vec::new()));
            }
            if let Some(t) = slot.as_mut() {
                t.set_listening(listen);
                t.set_window_refs(windows.a11y_refs());
                // Apps that go quiet while the switch is off said nothing
                // of what changed meanwhile (Task 41).
                if gap {
                    t.note_gap();
                }
            }
            let mut desktop = desktop.lock().unwrap_or_else(|e| e.into_inner());
            let view = View {
                windows: &list,
                screens: &screens,
                never_show: &never_show,
                scope_of: &proc_scope_app_id,
                system_prompt,
                protected: &protected,
                native: Some(&native),
            };
            let out = f(&mut desktop, slot.as_mut(), &view);
            // The live tests read how a read went (Task 41).
            #[cfg(feature = "test-hooks")]
            if let Some(tree) = slot.as_ref() {
                eprintln!(
                    "pap read: {} object(s) asked of the bus, {} kept, {}",
                    tree.stats().asked,
                    tree.stats().kept,
                    if tree.stats().full {
                        "read in full"
                    } else {
                        "kept what was still true"
                    }
                );
            }
            a11y_touch(&linger);
            Ok(out)
        })
        .await
        .map_err(|_| HelperError::Failed("I couldn't read the screen.".into()))?
    }

    /// Starts the task that lets the accessibility switch go once PAP reads
    /// and actions stop (see [`Linger`]), if it isn't running.
    fn ensure_releaser(&self) {
        use std::sync::atomic::Ordering;
        if self.releaser.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            self.releaser.store(false, Ordering::SeqCst);
            return;
        };
        let (linger, atspi) = (self.linger.clone(), self.atspi.clone());
        rt.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let (linger, atspi) = (linger.clone(), atspi.clone());
                let _ =
                    tokio::task::spawn_blocking(move || a11y_release(&linger, &atspi, false)).await;
            }
        });
    }

    /// Opens the virtual devices if needed and does one action whose points
    /// are already found (`perform`, Task 30, has run every check).
    async fn run_act(&self, action: Act, screens: Vec<Rect>) -> Result<(), HelperError> {
        let (input, display, breaks) = (
            self.input.clone(),
            self.config.display.clone(),
            self.break_flag.clone(),
        );
        let (atspi, windows) = (self.atspi.clone(), self.windows.clone());
        tokio::task::spawn_blocking(move || {
            let mut slot = input.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = Some(Input::connect(&display, breaks)?);
            }
            let Some(inp) = slot.as_mut() else {
                return Err(HelperError::Unreachable);
            };
            let result = inp.run(&action, &screens, &atspi, &*windows);
            if matches!(&result, Err(HelperError::Failed(w)) if w == super::input::LOST)
                || matches!(result, Err(HelperError::Unreachable))
            {
                *slot = None; // a broken connection is made again next time
            }
            result
        })
        .await
        .map_err(|_| HelperError::Failed("I couldn't do that.".into()))?
    }

    /// Starts the hardware-input watcher if it isn't running. Needs the
    /// runtime the shell calls run on. If the compositor has no such
    /// protocol the watcher stays absent and activity is unknown.
    fn ensure_activity(&self) {
        let mut slot = self.activity.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(Activity::alive) {
            return;
        }
        *slot = None;
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            *slot = Activity::start(
                &self.config.display,
                self.latch.clone(),
                self.guard.clone(),
                rt,
            );
        }
    }

    pub fn config(&self) -> &PikkoConfig {
        &self.config
    }

    /// Follows the apps' rings from now on, if it doesn't yet: the first
    /// read of a session or a dump waits a moment for the apps' first
    /// trees. Without rings (an older compositor, say) every window is read
    /// as before.
    async fn follow_rings(&self) {
        let limits = &self.config.rings;
        let mut rings = self.rings.lock().await;
        if rings.live.as_ref().is_some_and(Consumer::alive) {
            return;
        }
        rings.live = None;
        if rings
            .failed
            .is_some_and(|t| t.elapsed() < limits.connect_again)
        {
            return;
        }
        match Consumer::start(
            self.config.display.clone(),
            limits.clone(),
            self.config.never_show.clone(),
            self.native.clone(),
        )
        .await
        {
            Ok(c) => {
                c.ready().await;
                *rings = Rings {
                    live: Some(c),
                    failed: None,
                };
            }
            Err(e) => {
                // Once, not at every read.
                if rings.failed.replace(Instant::now()).is_none() {
                    eprintln!("pap rings: not followed: {e}");
                }
            }
        }
    }

    /// Opens the browser's way in (Task 44c), if agentd turned the add-on's
    /// route on (`[pap] browser_addon`, ADR-0043: off by default), a session
    /// that decided sites reads, and it isn't open yet. Without
    /// `$XDG_RUNTIME_DIR` there is none. Without it, the bridge reads every
    /// page.
    async fn open_browser_door(&self) {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from);
        self.open_browser_door_in(runtime.as_deref()).await;
    }

    async fn open_browser_door_in(&self, runtime: Option<&std::path::Path>) {
        if !self
            .pap_config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .browser_addon
        {
            return;
        }
        if self
            .pap_sites
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
        {
            return;
        }
        let mut door = self.browser_door.lock().await;
        if door.as_ref().is_some_and(BrowserDoor::open_now) {
            return;
        }
        if let Some(old) = door.take() {
            old.close().await;
        }
        let Some(runtime) = runtime else {
            return;
        };
        let rules = PeerRules {
            host_exe: std::path::PathBuf::from(HOST_EXE),
            owners: Arc::new(LiveOwners(self.windows.clone())),
        };
        match BrowserDoor::open(
            &socket_in(runtime),
            rules,
            self.native.clone(),
            self.browser_sites.subscribe(),
        ) {
            Ok(d) => *door = Some(d),
            Err(e) => {
                if !self
                    .browser_said
                    .swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    eprintln!("pap browser: no way in for the browser's pages: {e}");
                }
            }
        }
    }

    /// One read of the desktop for PAP: what `f` makes of it.
    async fn read_pap<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Desktop, Option<&mut AtspiTree<ZbusAtspi>>, &View) -> Result<T, HelperError>
        + Send
        + 'static,
    ) -> Result<T, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        // The shell is asked first (R5): a locked or shared screen is refused.
        let state = elements::check(&*self.guard).await?;
        // Nothing is read while a system prompt is open.
        if !state.system_prompt {
            self.follow_rings().await;
            self.open_browser_door().await;
        }
        // Each screen's device scale, for placing a browser's pages (Task
        // 44c): none known, none placed.
        let scales = match self.wl().await {
            Ok(wl) => wl.outputs().await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        // Pictures of the browsers' pages, masked by the compositor, for
        // this read only (Task 44g): an outside page's words are read where
        // they show. Handed to the read itself, so a read that stops
        // before it lets them go (wiped) with it.
        let ink = if state.system_prompt {
            None
        } else {
            self.ink_now(&scales).await
        };
        self.desktop
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_output_scales(scales.into_iter().map(|o| (o.name, o.scale)).collect());
        let screens = self.screens_now().await?;
        let native = self.native.clone();
        self.on_desktop(&state, screens, move |desktop, tree, view| {
            log_native(&native, view);
            desktop.set_ink(ink);
            let out = f(desktop, tree, view);
            desktop.set_ink(None);
            out
        })
        .await?
    }

    /// Pictures of the browsers' open pages to check a page's words against
    /// (Task 44g): each screen a browser window is on, copied masked by the
    /// compositor to the browsers (ADR-0036, by the app each is to the
    /// compositor: its unit's), cut to each window's page as last read
    /// (else its window), the rest wiped at once. Taken only when some
    /// site has its text right, of browsers in a unit that names them
    /// (proven), that the session may see with their text. A copy the
    /// compositor can't mask is not taken: None, and no page's words are
    /// read. Kept in memory for one read, never sent, wiped when let go.
    async fn ink_now(&self, outputs: &[OutputInfo]) -> Option<Ink> {
        let areas = {
            let d = self.desktop.lock().unwrap_or_else(|e| e.into_inner());
            if !d.sites_with_text() {
                return None;
            }
            d.page_areas().clone()
        };
        let decided = self
            .pap_rights
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let list = windows_now(self.windows.clone()).await.ok()?;
        let browsers: Vec<(&CompWindow, String)> = list
            .iter()
            .filter(|w| !w.minimised())
            .filter_map(|w| {
                let who = crate::pap::desktop::identify(w, &proc_scope_app_id);
                let seen = decided
                    .as_ref()
                    .is_none_or(|d| d.get(&who.app).is_some_and(|r| r & 3 == 3));
                (who.in_unit && !who.unproven && pap_tree::is_browser(&who.app) && seen)
                    .then_some((w, who.app))
            })
            .collect();
        if browsers.is_empty() {
            return None;
        }
        let mut mask: Vec<String> = browsers.iter().map(|(_, app)| app.clone()).collect();
        mask.sort();
        mask.dedup();
        let mut shots = Vec::new();
        let mut how: Vec<String> = Vec::new();
        for out in outputs
            .iter()
            .filter(|o| browsers.iter().any(|(w, _)| w.output == o.name))
        {
            // As every picture is taken (`copy_screen`). A copy whose
            // browsers come out one colour (a fresh copy session's first
            // frame may be empty) is taken once more; still so, it shows no
            // words.
            let mut frame = match self.copy_screen(&out.name, Some(mask.clone())).await {
                Ok(f) => f,
                Err(e) => {
                    how.push(format!("{}: no masked copy ({e:?})", out.name));
                    continue;
                }
            };
            if one_colour(&frame, out, &browsers) {
                frame.rgba.zeroize();
                frame = match self.copy_screen(&out.name, Some(mask.clone())).await {
                    Ok(f) => f,
                    Err(e) => {
                        how.push(format!("{}: no masked copy ({e:?})", out.name));
                        continue;
                    }
                };
                how.push(format!("{} copied again (one colour)", out.name));
            }
            how.push(format!("{} masked to {mask:?}", out.name));
            // Test builds only: how the same screen looks unmasked, to tell
            // a mask that blacks the browser from a copy that holds nothing.
            // Its colours are counted, then it is wiped; nothing else of it
            // is kept or looked at.
            #[cfg(feature = "test-hooks")]
            if let Ok(mut plain) = self.copy_screen(&out.name, None).await {
                how.push(format!(
                    "{}: masked {} colours, unmasked {} colours",
                    out.name,
                    super::capture::colour_count(&frame),
                    super::capture::colour_count(&plain)
                ));
                plain.rgba.zeroize();
            }
            // Pixels per point, from the picture itself (as `capture_now`).
            let out = &OutputInfo {
                scale: f64::from(frame.width) / f64::from(out.logical_w.max(1)),
                ..out.clone()
            };
            for (w, _) in browsers.iter().filter(|(w, _)| w.output == out.name) {
                let area = areas
                    .get(&w.id)
                    .and_then(|a| intersect(a, &w.rect))
                    .unwrap_or(w.rect);
                if let Some(shot) = cut_shot(&frame, out, area) {
                    shots.push(shot);
                }
            }
            frame.rgba.zeroize();
        }
        #[cfg(feature = "test-hooks")]
        {
            // The app each browser window's scene has, as the compositor
            // knows it (what its mask goes by).
            let scenes: Vec<String> = {
                let all = self.native.lock().unwrap_or_else(|e| e.into_inner());
                all.iter()
                    .filter(|(_, s)| {
                        s.window_id
                            .is_some_and(|id| browsers.iter().any(|(w, _)| u64::from(w.id) == id))
                    })
                    .map(|(_, s)| format!("window {:?} is {}", s.window_id, s.app_id))
                    .collect()
            };
            eprintln!(
                "pap read: pictures for a page's words: {}; scenes: {}",
                how.join("; "),
                scenes.join(", ")
            );
        }
        if shots.is_empty() {
            return None;
        }
        let mut ink = Ink::new(shots);
        ink.how = how.join("; ");
        Some(ink)
    }

    /// Lets the accessibility switch go now (the session ended).
    async fn release_switch(&self) {
        let (linger, atspi) = (self.linger.clone(), self.atspi.clone());
        let _ = tokio::task::spawn_blocking(move || a11y_release(&linger, &atspi, true)).await;
    }

    /// Whether the trusted display accepts a connection. Nothing is sent.
    pub fn display_reachable(&self) -> bool {
        std::os::unix::net::UnixStream::connect(&self.config.display).is_ok()
    }

    /// What follows the teaching marks (PAP Task 32).
    fn teacher(&self) -> Teacher {
        Teacher {
            pinned: self.teach.clone(),
            desktop: self.desktop.clone(),
            native: self.native.clone(),
            windows: self.windows.clone(),
            guard: self.guard.clone(),
            decided: self.pap_rights.clone(),
            one: self.teach_one.clone(),
        }
    }

    /// Stops following the teaching marks.
    fn stop_teaching(&self) {
        let task = self
            .teach_task
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(t) = task {
            t.abort();
        }
    }
}

/// Teaching marks pinned to nodes, as the live helper follows them (PAP
/// Task 32): on every frame an app's ring brings, every change of the
/// window list and every tree the helper sends, the marks are placed again
/// (`pap::teach`), and the shell is sent them only when that changed.
#[derive(Clone)]
struct Teacher {
    pinned: Arc<std::sync::Mutex<Pinned>>,
    desktop: Arc<std::sync::Mutex<Desktop>>,
    native: SharedSources,
    windows: Arc<dyn WindowSource>,
    guard: Arc<dyn ShellGuard>,
    decided: Arc<std::sync::Mutex<Option<invoke::Decided>>>,
    one: Arc<tokio::sync::Mutex<()>>,
}

fn pinned(m: &std::sync::Mutex<Pinned>) -> std::sync::MutexGuard<'_, Pinned> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a list of marks none of which can be shown is refused with.
const NOTHING_TO_MARK: &str = "I can't show those marks: what they point at isn't on screen, \
                               or its app doesn't allow teaching marks.";

impl Teacher {
    /// The marks as they are to be drawn now, kept off `protected`.
    fn place(&self, windows: &[CompWindow], protected: &[Rect]) -> Vec<Drawn> {
        let decided = self
            .decided
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // The desktop first, then the sources (the order every reader takes).
        let d = self.desktop.lock().unwrap_or_else(|e| e.into_inner());
        let s = self.native.lock().unwrap_or_else(|e| e.into_inner());
        let p = pinned(&self.pinned);
        let scene = Scene {
            desktop: &d,
            sources: &s,
            windows,
            decided: decided.as_ref(),
            scope_of: &proc_scope_app_id,
            protected,
        };
        resolve(p.marks(), &scene)
    }

    /// Places the marks again and sends the shell what changed, if anything
    /// did. Answers how many are drawn. Marks are drawn only after the
    /// shell's guard (R5): a locked or shared screen, or a system prompt,
    /// sends nothing and says why; a clear is always sent.
    async fn push(&self) -> Result<usize, HelperError> {
        let _one = self.one.lock().await;
        let windows = windows_now(self.windows.clone()).await?;
        let first = self.place(&windows, &[]);
        let now = if first.is_empty() {
            first
        } else {
            if !pinned(&self.pinned).differs(&first) {
                return Ok(first.len());
            }
            let state = elements::check(&*self.guard).await?;
            if state.system_prompt {
                return Err(HelperError::Failed(SYSTEM_PROMPT_OPEN.into()));
            }
            let protected: Vec<Rect> = state.protected.iter().map(|p| p.rect).collect();
            self.place(&windows, &protected)
        };
        let shown = now.len();
        let send = pinned(&self.pinned).next(now);
        if let Some(drawn) = send
            && let Err(e) = self.guard.teach_marks(&marks_json(&drawn)).await
        {
            pinned(&self.pinned).unsent();
            return Err(e);
        }
        Ok(shown)
    }

    /// Follows the marks until there are none (`wake`: the apps' frames,
    /// and moves).
    async fn follow(
        self,
        mut wake: (
            tokio::sync::watch::Receiver<u64>,
            tokio::sync::watch::Receiver<u64>,
        ),
    ) {
        let mut said = false;
        loop {
            tokio::select! {
                r = wake.0.changed() => if r.is_err() { return; },
                r = wake.1.changed() => if r.is_err() { return; },
            }
            if pinned(&self.pinned).idle() {
                return;
            }
            // Said once: words only, never a node or a place.
            if let Err(e) = self.push().await
                && !std::mem::replace(&mut said, true)
            {
                eprintln!("pap teach: the marks weren't placed again: {e}");
            }
        }
    }
}

#[async_trait]
impl InputHelper for PikkoHelper {
    async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        self.screens_now().await
    }
    async fn capture(&self, window: Option<&str>) -> Result<Capture, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        self.capture_now(window).await
    }
    async fn elements(&self) -> Result<Vec<Element>, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        // The shell is asked first (R5), before anything is read.
        let state = elements::check(&*self.guard).await?;
        let screens = self.screens_now().await?;
        let all = elements::elements_after_guard(
            &state,
            &screens,
            &self.config.never_show,
            self.read_seen(screens.clone(), false),
        )
        .await?;
        // A text-loop session (Task 24): only elements of windows it may see
        // and read, as the windows are now (the picture keeps the same).
        let decided = self
            .pap_rights
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(decided) = decided else {
            return Ok(all);
        };
        let list = windows_now(self.windows.clone()).await?;
        Ok(all
            .into_iter()
            .filter(|e| invoke::seen_at(&list, centre(&e.frame), &decided, &proc_scope_app_id))
            .collect())
    }
    async fn element_at(&self, p: Point) -> Result<Option<Element>, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        let state = elements::check(&*self.guard).await?;
        let screens = self.screens_now().await?;
        elements::element_at_after_guard(
            &state,
            &screens,
            p,
            self.read_seen(screens.clone(), false),
        )
        .await
    }
    async fn focused(&self) -> Result<Option<Element>, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        let state = elements::check(&*self.guard).await?;
        let screens = self.screens_now().await?;
        elements::focused_after_guard(&state, &screens, self.read_seen(screens.clone(), true)).await
    }
    async fn perform(&self, a: &ComputerAction) -> Result<(), HelperError> {
        self.perform_seen(a, None).await
    }
    async fn perform_seen(
        &self,
        a: &ComputerAction,
        pap_seq: Option<u64>,
    ) -> Result<(), HelperError> {
        // A lesson never acts (ADR-0040): the helper refuses it itself.
        if self.latch.lesson() {
            return Err(HelperError::Failed(LESSON_REFUSES.into()));
        }
        // The shell opens apps and needs no screen; everything else does.
        let on_screen = !matches!(
            a,
            ComputerAction::Look { .. }
                | ComputerAction::Done { .. }
                | ComputerAction::GiveUp { .. }
                | ComputerAction::AskUser { .. }
                | ComputerAction::OpenApp { .. }
        );
        if on_screen && !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        perform::perform_seen(&*self.guard, &Live(self), a, pap_seq).await
    }
    async fn user_active_since(&self, t: Instant) -> Result<bool, HelperError> {
        self.ensure_activity();
        // Unknown counts as active: the safe answer is to pause.
        Ok(self.latch.since(t).unwrap_or(true))
    }
    async fn bar(&self, state: BarState) -> Result<(), HelperError> {
        // The shell takes the teaching marks away with the bar (PAP Task
        // 31): nothing follows them after.
        if state == BarState::Hidden {
            pinned(&self.teach).forget();
            self.stop_teaching();
        }
        // The watcher is on before any bar is up, and the latch knows the new
        // state before the shell does, so a key pressed while the call is in
        // flight is judged by the state the person is about to see.
        self.ensure_activity();
        self.latch.bar_sent(&state);
        self.guard.bar(state).await
    }
    async fn shared(&self) -> Result<bool, HelperError> {
        Ok(self.guard.guard().await?.shared)
    }
    async fn allow_shared(&self, allow: bool) -> Result<(), HelperError> {
        self.allow_shared
            .store(allow, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    async fn pap_read(&self, req: PapRead) -> Result<PapUpdate, HelperError> {
        self.read_pap(move |desktop, tree, view| serve(desktop, tree, view, &req))
            .await
    }
    async fn pap_read_lasting(
        &self,
        req: PapRead,
        mut strings: StringTable,
    ) -> Result<(PapUpdate, StringTable), HelperError> {
        self.read_pap(move |desktop, tree, view| {
            let mut update = serve_into(desktop, tree, view, &req, &mut strings)?;
            update.lasting = true;
            Ok((update, strings))
        })
        .await
    }
    async fn pap_rights(
        &self,
        rights: std::collections::BTreeMap<String, u8>,
    ) -> Result<(), HelperError> {
        let decided: invoke::Decided = rights.into_iter().collect();
        // A window with no tree is a canvas only for an app decided with
        // `pixels` (Task 34).
        self.desktop
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pixels_from(Some(&decided));
        *self.pap_rights.lock().unwrap_or_else(|e| e.into_inner()) = Some(decided);
        // No canvas picture kept under the old rights is sent again.
        self.end_canvases().await;
        Ok(())
    }
    async fn pap_sites(
        &self,
        sites: std::collections::BTreeMap<String, u8>,
    ) -> Result<(), HelperError> {
        let decided: invoke::Decided = sites.into_iter().collect();
        // The add-on may read the sites with `see`, and no never-show one.
        let mut seen: Vec<String> = decided
            .iter()
            .filter(|(site, r)| *r & 1 != 0 && !self.config.never_show.hides_site(site))
            .map(|(site, _)| site.clone())
            .collect();
        seen.sort();
        self.browser_sites.send_if_modified(|now| {
            let changed = *now != seen;
            *now = seen;
            changed
        });
        // From the next read, a page is read by its site's rights.
        self.desktop
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_sites(Some(decided.clone()));
        *self.pap_sites.lock().unwrap_or_else(|e| e.into_inner()) = Some(decided);
        Ok(())
    }
    async fn pap_end(&self) -> Result<(), HelperError> {
        // A lesson lasts its session.
        self.latch.set_lesson(false);
        // The session is over: its teaching marks go (best effort).
        self.stop_teaching();
        let teacher = self.teacher();
        if !pinned(&teacher.pinned).idle() {
            pinned(&teacher.pinned).set(Vec::new());
            let _ = teacher.push().await;
        }
        // Input goes by the other rules again.
        *self.pap_rights.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.pap_sites.lock().unwrap_or_else(|e| e.into_inner()) = None;
        {
            let mut desktop = self.desktop.lock().unwrap_or_else(|e| e.into_inner());
            desktop.pixels_from(None);
            desktop.set_sites(None);
        }
        self.end_canvases().await;
        let live = self.rings.lock().await.live.take();
        if let Some(c) = live {
            c.stop().await;
        }
        // The browser's way in goes, socket and all, and its pages with it.
        self.browser_sites.send_replace(Vec::new());
        let door = self.browser_door.lock().await.take();
        if let Some(d) = door {
            d.close().await;
        }
        // Nobody reads: the AT-SPI reader stops listening, so no events pile
        // up while the helper is idle, and apps stop sending them.
        self.listening
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let atspi = self.atspi.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(t) = atspi.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                t.set_listening(false);
            }
        })
        .await;
        self.release_switch().await;
        Ok(())
    }
    async fn pap_canvas(&self, node: u64) -> Result<Capture, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        self.canvas_now(node).await
    }
    async fn pap_config(&self, c: PapConfig) -> Result<(), HelperError> {
        // A lesson (ADR-0040), or a session that isn't one.
        self.latch.set_lesson(c.lesson);
        let addon = c.browser_addon;
        // Kept for the stages that use it (settle, canvas).
        *self.pap_config.lock().unwrap_or_else(|e| e.into_inner()) = c;
        // The add-on's route off (ADR-0043): its way in closes, socket and
        // pages with it.
        if !addon {
            let door = self.browser_door.lock().await.take();
            if let Some(d) = door {
                d.close().await;
            }
        }
        // A session reads from now: the AT-SPI reader listens at its next
        // read.
        self.listening
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    async fn pap_invoke(&self, inv: PapInvoke) -> Result<PapInvokeOutcome, HelperError> {
        if self.latch.lesson() {
            return Err(HelperError::Failed(LESSON_REFUSES.into()));
        }
        #[cfg(feature = "test-hooks")]
        if let Some(ms) = std::env::var("PIKKO_HELPER_TEST_INVOKE_IN_NEXT_WAIT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            *self.held_invoke.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((inv, std::time::Duration::from_millis(ms)));
            eprintln!("test hook: the invoke is held for the next wait");
            return Ok(PapInvokeOutcome::Done {
                result_seq: 0,
                undo_token: None,
            });
        }
        self.invoke_now(inv).await
    }
    async fn pap_wait(
        &self,
        cond: &str,
        timeout: std::time::Duration,
    ) -> Result<pap_tree::WaitOutcome, HelperError> {
        #[cfg(feature = "test-hooks")]
        {
            let held = self
                .held_invoke
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some((inv, after)) = held {
                let (out, done) = tokio::join!(self.wait_now(cond, timeout), async {
                    tokio::time::sleep(after).await;
                    // A lesson never acts, in test builds too (ADR-0040).
                    if self.latch.lesson() {
                        return Err(HelperError::Failed(LESSON_REFUSES.into()));
                    }
                    self.held_runs
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    self.invoke_now(inv).await
                });
                eprintln!("test hook: the held invoke ran during the wait: {done:?}");
                return out;
            }
        }
        self.wait_now(cond, timeout).await
    }
    async fn pap_teach(&self, marks: Vec<Mark>) -> Result<(), HelperError> {
        if let Some(why) = marks_problem(&marks) {
            return Err(HelperError::Failed(why));
        }
        let clearing = marks.is_empty();
        if !clearing && !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        self.stop_teaching();
        let teacher = self.teacher();
        // Woken from now on: nothing that moves after this push is missed.
        let wake = (
            crate::pap::wait::watch_applied(),
            crate::pap::teach::watch_moved(),
        );
        pinned(&teacher.pinned).set(marks);
        match teacher.push().await {
            Ok(_) if clearing => Ok(()),
            Ok(0) => {
                pinned(&teacher.pinned).forget();
                Err(HelperError::Failed(NOTHING_TO_MARK.into()))
            }
            Ok(_) => {
                let Ok(rt) = tokio::runtime::Handle::try_current() else {
                    return Ok(());
                };
                let task = rt.spawn(teacher.follow(wake));
                *self.teach_task.lock().unwrap_or_else(|e| e.into_inner()) = Some(task);
                Ok(())
            }
            Err(e) => {
                // Nothing of these is left drawn, or followed.
                pinned(&teacher.pinned).set(Vec::new());
                let _ = teacher.push().await;
                Err(e)
            }
        }
    }
    async fn pap_files(&self, q: PapFilesQuery) -> Result<PapFiles, HelperError> {
        if !self.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        // A locked or shared screen is refused, as for any read.
        elements::check(&*self.guard).await?;
        // The desktop first, then the sources (the order every reader takes).
        let d = self.desktop.lock().unwrap_or_else(|e| e.into_inner());
        let s = self.native.lock().unwrap_or_else(|e| e.into_inner());
        Ok(invoke::files(&d, &s, &q))
    }
    async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
        // What a wait heard from the shell first (it came first), then the
        // shell's own events (its buttons) and the latch's Pause, in order.
        let shell = self.guard.events().await;
        let mut out = std::mem::take(&mut *held(&self.held_events));
        let own = self.latch.take_events();
        match shell {
            Ok(all) => {
                out.extend(all);
                out.extend(own);
                Ok(out)
            }
            // The shell not answering must not lose a Pause the helper noticed
            // itself, nor what a wait heard.
            Err(_) if !out.is_empty() || !own.is_empty() => {
                out.extend(own);
                Ok(out)
            }
            Err(e) => Err(e),
        }
    }
}

fn held(m: &std::sync::Mutex<Vec<HelperEvent>>) -> std::sync::MutexGuard<'_, Vec<HelperEvent>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What ends a wait early, as the live helper knows it (Task 28).
#[async_trait]
impl crate::pap::wait::WaitWatch for PikkoHelper {
    async fn ended(
        &self,
        since: Instant,
        input_expected: bool,
    ) -> Result<Option<pap_tree::WaitOutcome>, HelperError> {
        use pap_tree::WaitOutcome;
        // Nothing about the trees under a lock, a shared screen or a
        // system prompt.
        let state = elements::check(&*self.guard).await?;
        if state.system_prompt {
            return Err(HelperError::Failed(SYSTEM_PROMPT_OPEN.into()));
        }
        // The bar's buttons: heard here, kept for agentd's next `events`.
        if let Ok(heard) = self.guard.events().await
            && !heard.is_empty()
        {
            let stop = heard.contains(&HelperEvent::Stop);
            let pause = heard.contains(&HelperEvent::Pause);
            held(&self.held_events).extend(heard);
            if stop {
                return Ok(Some(WaitOutcome::Stopped));
            }
            if pause {
                return Ok(Some(WaitOutcome::Interrupted));
            }
        }
        // The student's mouse or keyboard ends it, but for the keys a wait
        // for their press expects (the latch doesn't count those).
        let _ = input_expected;
        if self.latch.since(since) == Some(true) {
            return Ok(Some(WaitOutcome::Interrupted));
        }
        Ok(None)
    }
    fn input_between(&self, from: Instant, to: Instant) -> Option<bool> {
        self.latch.input_between(from, to)
    }
    /// A look (`PapScope::Settle`: the focused window, the others by id
    /// only; nothing kept, no id aged), through the same guard as any read.
    async fn glance(&self) -> Option<crate::pap::bridge::Glance> {
        // No window on screen without its own tree: nothing is bridge-read,
        // and nothing is looked at.
        let list = windows_now(self.windows.clone()).await.ok()?;
        let native: std::collections::HashSet<u64> = {
            let s = self.native.lock().unwrap_or_else(|e| e.into_inner());
            s.iter().filter_map(|(_, src)| src.window_id).collect()
        };
        if list.iter().all(|w| native.contains(&u64::from(w.id))) {
            return None;
        }
        let req = PapRead {
            keep: false,
            since: None,
            scope: PapScope::Settle,
            shape: pap_tree::Shape::default(),
        };
        let decided = crate::pap::wait::WaitWatch::decided(self);
        self.read_pap(move |desktop, tree, view| {
            let u = serve(desktop, tree, view, &req)?;
            Ok(crate::pap::wait::glance(desktop, &u, decided.as_ref()))
        })
        .await
        .ok()
        .flatten()
    }
    fn decided(&self) -> Option<invoke::Decided> {
        self.pap_rights
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn settle_ms(&self) -> u32 {
        self.pap_config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settle_ms
    }
    fn expect_press(&self) {
        self.latch.expect_press();
    }
    async fn keys_go_to(&self, window: u64) -> Option<bool> {
        let list = windows_now(self.windows.clone()).await.ok()?;
        Some(
            list.iter()
                .any(|w| u64::from(w.id) == window && w.focused()),
        )
    }
    fn keys_expected(&self, on: bool) {
        self.latch.keys_expected(on);
    }
    fn press_over(&self, press: Option<Instant>, within: std::time::Duration) {
        self.latch.press_over(press, within);
    }
    /// The bar says it is the student's turn. agentd shows its own bar
    /// again after the wait.
    async fn your_turn(&self, words: &str) {
        let _ = InputHelper::bar(self, BarState::NeedsYou(words.to_string())).await;
    }
    fn lesson(&self) -> bool {
        self.latch.lesson()
    }
}

const SYSTEM_PROMPT_OPEN: &str = "This needs you: Your computer is asking you to prove it's you.";
const CANT_LIST: &str = "I can't list the windows right now.";

/// The compositor's windows now, read on a blocking thread.
async fn windows_now(windows: Arc<dyn WindowSource>) -> Result<Vec<CompWindow>, HelperError> {
    tokio::task::spawn_blocking(move || windows.windows())
        .await
        .map_err(|_| HelperError::Failed(CANT_LIST.into()))?
        .map_err(|_| HelperError::Failed(CANT_LIST.into()))
}

/// The processes that own a browser's window now (Task 44c): a window whose
/// app is a browser by its unit (proven), never by what it calls itself.
struct LiveOwners(Arc<dyn WindowSource>);

#[async_trait]
impl Owners for LiveOwners {
    async fn browsers(&self) -> Vec<(i32, String)> {
        let Ok(list) = windows_now(self.0.clone()).await else {
            return Vec::new();
        };
        let mut out: Vec<(i32, String)> = list
            .iter()
            .filter_map(|w| {
                let who = crate::pap::desktop::identify(w, &proc_scope_app_id);
                (who.in_unit && !who.unproven && pap_tree::is_browser(&who.app))
                    .then_some((w.pid, who.app))
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// Whether every browser window on screen `out` is one colour in `frame`
/// (a sample of it).
fn one_colour(frame: &RgbaFrame, out: &OutputInfo, browsers: &[(&CompWindow, String)]) -> bool {
    let mut first: Option<[u8; 3]> = None;
    for (w, _) in browsers.iter().filter(|(w, _)| w.output == out.name) {
        let Some((l, t, bw, bh)) =
            super::layout::window_pixels(frame.width, frame.height, out, w.rect)
        else {
            continue;
        };
        for y in (t..t + bh).step_by(7) {
            for x in (l..l + bw).step_by(7) {
                let i = (y as usize * frame.width as usize + x as usize) * 4;
                let Some(p) = frame.rgba.get(i..i + 3) else {
                    continue;
                };
                let c = [p[0], p[1], p[2]];
                match first {
                    None => first = Some(c),
                    Some(f) if f != c => return false,
                    _ => {}
                }
            }
        }
    }
    true
}

/// The part of `a` inside `b`, if any.
fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
    let (l, t) = (a.x.max(b.x), a.y.max(b.y));
    let (r, btm) = (
        (a.x + a.width).min(b.x + b.width),
        (a.y + a.height).min(b.y + b.height),
    );
    (r > l && btm > t).then_some(Rect {
        x: l,
        y: t,
        width: r - l,
        height: btm - t,
    })
}

/// The part of `frame` (all of screen `out`) at `area` (screen points), as
/// a cut that knows where it is.
fn cut_shot(frame: &RgbaFrame, out: &OutputInfo, area: Rect) -> Option<Shot> {
    let (left, top, w, h) = super::layout::window_pixels(frame.width, frame.height, out, area)?;
    let cut = super::layout::crop_window(frame, out, area)?;
    Some(Shot {
        area: Rect {
            x: f64::from(out.x) + f64::from(left) / out.scale,
            y: f64::from(out.y) + f64::from(top) / out.scale,
            width: f64::from(w) / out.scale,
            height: f64::from(h) / out.scale,
        },
        scale: out.scale,
        frame: cut,
    })
}

/// The helper's live side, as `invoke` sees it (Task 17).
struct LiveEnv<'a>(&'a PikkoHelper);

#[async_trait]
impl InvokeEnv for LiveEnv<'_> {
    fn now_unix_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }
    async fn user_active_since(&self, t: Instant) -> Result<bool, HelperError> {
        InputHelper::user_active_since(self.0, t).await
    }
    async fn press_node(&self, id: u64, seq: u64, name: &str) -> Result<(), HelperError> {
        // Through `perform`: the node is found where it is now, it must
        // still have the name it was judged by in tree `seq`, and the shell,
        // Plutos's surfaces, Settings and see-only parts are checked.
        if !self.0.display_reachable() {
            return Err(HelperError::Unreachable);
        }
        perform::perform_press(&*self.0.guard, &Live(self.0), id, seq, name).await
    }
    fn watch(&self) -> &dyn crate::pap::wait::WaitWatch {
        self.0
    }
    fn wait_limits(&self) -> crate::pap::wait::WaitLimits {
        self.0.config.waits.clone()
    }
    async fn shortcut(&self, src: &SourceRef, combo: &str) -> Result<bool, HelperError> {
        let list = windows_now(self.0.windows.clone()).await?;
        let focused = {
            let sources = self.0.native.lock().unwrap_or_else(|e| e.into_inner());
            invoke::source_window_focused(&list, &sources, src)
        };
        // A key for another window would land there: none is pressed.
        if !focused {
            return Ok(false);
        }
        perform::perform_shortcut(&*self.0.guard, &Live(self.0), combo).await?;
        Ok(true)
    }
    fn bridge(&self) -> Option<&dyn BridgeBus> {
        Some(self)
    }
}

#[async_trait]
impl BridgeBus for LiveEnv<'_> {
    async fn locked(&self) -> Result<Option<String>, HelperError> {
        // The shell is asked again, just before the action.
        match elements::check(&*self.0.guard).await {
            Ok(state) if state.system_prompt => Ok(Some(SYSTEM_PROMPT_OPEN.into())),
            Ok(_) => Ok(None),
            Err(HelperError::Failed(w)) => Ok(Some(w)),
            Err(e) => Err(e),
        }
    }
    async fn gate(&self, window: u32) -> Result<Gate, HelperError> {
        let list = windows_now(self.0.windows.clone()).await?;
        // The rights the session decided (Task 24); none decided is no.
        let decided = self
            .0
            .pap_rights
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let sources = self.0.native.lock().unwrap_or_else(|e| e.into_inner());
        Ok(bridge_act::window_gate(
            &list,
            &sources,
            window,
            decided.as_ref(),
            &proc_scope_app_id,
        ))
    }
    fn rate(&self) -> &BridgeRate {
        &self.0.bridge_rate
    }
    async fn page_still(&self, page: &NodeRef, url: &str) -> Result<bool, HelperError> {
        let atspi = self.0.atspi.clone();
        let (page, url) = (page.clone(), url.to_string());
        Ok(tokio::task::spawn_blocking(move || {
            let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = ZbusAtspi::connect()
                    .ok()
                    .map(|r| AtspiTree::new(r, Vec::new()));
            }
            slot.as_mut().is_some_and(|tree| {
                bridge_act::page_is_at(
                    tree.reader_mut(),
                    &page,
                    &url,
                    std::time::Duration::from_millis(300),
                ) == Ok(true)
            })
        })
        .await
        .unwrap_or(false))
    }
    fn site_acts(&self, site: &str) -> bool {
        // Never-show sites are never in it (agentd leaves them out), and
        // never read either.
        !self.0.config.never_show.hides_site(site)
            && self
                .0
                .pap_sites
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .and_then(|s| s.get(site))
                .is_some_and(|r| u32::from(*r) & crate::pap::sources::ACT != 0)
    }
    async fn run(&self, job: BridgeJob, began: Instant) -> Result<BusDone, HelperError> {
        let (atspi, linger) = (self.0.atspi.clone(), self.0.linger.clone());
        let latch = self.0.latch.clone();
        self.0.ensure_releaser();
        tokio::task::spawn_blocking(move || {
            let gap = a11y_touch(&linger);
            let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = ZbusAtspi::connect()
                    .ok()
                    .map(|r| AtspiTree::new(r, Vec::new()));
            }
            // No bus: nothing was asked, and a press falls back as before.
            let done = match slot.as_mut() {
                Some(tree) => {
                    if gap {
                        tree.note_gap();
                    }
                    // Unknown counts as used: the safe answer is to pause.
                    let typing = || latch.since(began).unwrap_or(true);
                    bridge_act::act(tree.reader_mut(), &job, &typing)
                }
                None => BusDone::NoAction,
            };
            drop(slot);
            a11y_touch(&linger);
            Ok(done)
        })
        .await
        .map_err(|_| HelperError::Failed("I couldn't do that.".into()))?
    }
}

/// The helper's live side, as `perform` sees it.
struct Live<'a>(&'a PikkoHelper);

#[async_trait]
impl perform::Surface for Live<'_> {
    fn never_show(&self) -> &pikko_agent::computer::NeverShow {
        &self.0.config.never_show
    }
    async fn begin(&self) {
        self.0.break_flag.reset();
    }
    async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
        self.0.screens_now().await
    }
    async fn elements(
        &self,
        state: &elements::GuardState,
        screens: &[Rect],
    ) -> Result<Vec<Element>, HelperError> {
        elements::elements_after_guard(
            state,
            screens,
            &self.0.config.never_show,
            self.0.read_seen(screens.to_vec(), false),
        )
        .await
    }
    async fn run(&self, act: Act, screens: Vec<Rect>) -> Result<(), HelperError> {
        self.0.run_act(act, screens).await
    }
    async fn focused_window(&self) -> Result<Option<(String, String)>, HelperError> {
        let list = windows_now(self.0.windows.clone()).await?;
        Ok(list
            .into_iter()
            .filter(|w| w.focused() && !w.minimised())
            .min_by_key(|w| w.stacking)
            .map(|w| (w.app_id, w.title)))
    }
    async fn pap_ref(
        &self,
        state: &elements::GuardState,
        screens: &[Rect],
        r: &str,
        pap_seq: Option<u64>,
    ) -> Result<Option<Element>, HelperError> {
        // Read now, not the last tree sent: a window may have moved since.
        // Input lands where the read says, so this read walks afresh: an
        // object can move inside its window without a change signal from
        // some toolkits, and what is kept would put the click elsewhere
        // (Task 41).
        let r = r.to_string();
        self.0
            .on_desktop(state, screens.to_vec(), move |desktop, tree, view| {
                let mut tree = tree;
                if let Some(t) = tree.as_deref_mut() {
                    t.note_gap();
                }
                desktop.ref_now(tree, view, &r, pap_seq)
            })
            .await
    }
    async fn input_refusal(
        &self,
        _state: &elements::GuardState,
        at: Option<Point>,
    ) -> Result<Option<&'static str>, HelperError> {
        // The windows now: a Settings window anywhere it lands, and the
        // see-only parts of the apps' own trees.
        let list = windows_now(self.0.windows.clone()).await?;
        let decided = self
            .0
            .pap_rights
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let refused = {
            let sources = self.0.native.lock().unwrap_or_else(|e| e.into_inner());
            invoke::input_refusal_with(&list, &sources, at, decided.as_ref(), &proc_scope_app_id)
        };
        if let Some(w) = refused {
            return Ok(Some(w));
        }
        // A text-loop session: a browser's page by its site (Task 44a).
        if decided.is_none() {
            return Ok(None);
        }
        let sites = self
            .0
            .pap_sites
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (verdict, doc) = {
            let desktop = self.0.desktop.lock().unwrap_or_else(|e| e.into_inner());
            let sent = desktop.sent_trees();
            let v = invoke::site_refusal(
                &list,
                at,
                &sent,
                &|id| desktop.window_of_node(id),
                sites.as_ref(),
                &proc_scope_app_id,
            );
            let doc = match &v {
                invoke::SiteVerdict::Recheck { page, .. } => desktop.atspi_object(*page),
                _ => None,
            };
            (v, doc)
        };
        match verdict {
            invoke::SiteVerdict::Fine => Ok(None),
            invoke::SiteVerdict::Refuse(w) => Ok(Some(w)),
            // The page may have moved to another site since the tree was
            // read: its address now, just before the input (one call).
            invoke::SiteVerdict::Recheck { site, .. } => {
                let Some(doc) = doc else {
                    return Ok(Some(invoke::SITE_CHANGED_WORDS));
                };
                let atspi = self.0.atspi.clone();
                let still = tokio::task::spawn_blocking(move || {
                    let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.is_none() {
                        *slot = ZbusAtspi::connect()
                            .ok()
                            .map(|r| AtspiTree::new(r, Vec::new()));
                    }
                    slot.as_mut().is_some_and(|tree| {
                        bridge_act::page_is_still(
                            tree.reader_mut(),
                            &doc,
                            &site,
                            std::time::Duration::from_millis(300),
                        ) == Ok(true)
                    })
                })
                .await
                .unwrap_or(false);
                Ok((!still).then_some(invoke::SITE_CHANGED_WORDS))
            }
        }
    }
}

impl Input {
    fn connect(display: &std::path::Path, breaks: BreakFlag) -> Result<Self, HelperError> {
        let lookup = XkbLookup::from_env()?;
        let dev = WlInput::connect(display, lookup.keymap_text(), lookup.masks())?;
        #[allow(unused_mut)]
        let mut pad = Pad::new(dev, breaks);
        #[cfg(feature = "test-hooks")]
        {
            let ms = |k: &str| {
                std::env::var(k)
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(std::time::Duration::from_millis)
            };
            if let Some(d) = ms("PIKKO_HELPER_DRAG_STEP_MS") {
                pad.drag_step = d;
            }
            if let Some(d) = ms("PIKKO_HELPER_KEY_HOLD_MS") {
                pad.key_hold = d;
            }
        }
        Ok(Self { pad, lookup })
    }

    fn run(
        &mut self,
        a: &Act,
        screens: &[Rect],
        atspi: &Arc<std::sync::Mutex<Option<AtspiTree<ZbusAtspi>>>>,
        windows: &dyn WindowSource,
    ) -> Result<(), HelperError> {
        match a {
            Act::Click(p, b, n) => self.pad.click(*p, *b, *n, screens),
            Act::Drag(from, to) => self.pad.drag(*from, *to, screens),
            Act::Scroll(at, dir, amount) => self.pad.scroll(*at, *dir, *amount, screens),
            Act::Press(combo) => {
                let plan = key_plan(combo, &self.lookup)?;
                self.pad.keys(&plan)
            }
            Act::Shortcut(combo) => {
                let plan = shortcut_plan(combo, &self.lookup)?;
                self.pad.keys(&plan)
            }
            Act::Type(text) => {
                let steps = type_plan(text, &self.lookup);
                // Text the keys can't make goes in through AT-SPI. If there is
                // nowhere to put it, nothing at all is typed.
                if steps.iter().any(|s| matches!(s, TypeStep::Insert(_))) {
                    focused_editable(atspi, windows)
                        .map_err(|_| HelperError::Failed(CANT_TYPE.into()))?;
                }
                self.pad
                    .type_steps(&steps, &mut |t| insert_into_focused(atspi, windows, t))
            }
        }
    }
}

/// The focused node of the focused window's app, if it takes text.
fn focused_editable(
    atspi: &std::sync::Mutex<Option<AtspiTree<ZbusAtspi>>>,
    windows: &dyn WindowSource,
) -> Result<NodeRef, String> {
    let list = windows.windows()?;
    let win = list
        .iter()
        .filter(|w| w.focused() && !w.minimised())
        .min_by_key(|w| w.stacking)
        .cloned()
        .ok_or("no window has focus")?;
    let status = ZbusA11yStatus::connect();
    let _switch = status.as_ref().ok().map(|s| A11ySwitch::on(s));
    let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = ZbusAtspi::connect()
            .ok()
            .map(|r| AtspiTree::new(r, Vec::new()));
    }
    let tree = slot
        .as_mut()
        .ok_or("the accessibility bus is not reachable")?;
    tree.begin_read(list);
    let apps = tree.apps().ok_or("the accessibility bus did not answer")?;
    let app = apps
        .iter()
        .find(|a| a.pid == Some(win.pid))
        .ok_or("the focused app is not on the bus")?;
    let node = tree
        .focused_node(std::slice::from_ref(&app.root), elements::FOCUS_CAP)
        .ok_or("nothing in the window has keyboard focus")?;
    let raw = tree
        .reader_mut()
        .raw(&node)
        .ok_or("the focused object did not answer")?;
    if raw.states.iter().any(|s| s == "editable") {
        Ok(node)
    } else {
        Err("the focused object takes no text".into())
    }
}

fn insert_into_focused(
    atspi: &std::sync::Mutex<Option<AtspiTree<ZbusAtspi>>>,
    windows: &dyn WindowSource,
    text: &str,
) -> Result<(), String> {
    let node = focused_editable(atspi, windows)?;
    let status = ZbusA11yStatus::connect();
    let _switch = status.as_ref().ok().map(|s| A11ySwitch::on(s));
    let mut slot = atspi.lock().unwrap_or_else(|e| e.into_inner());
    let tree = slot
        .as_mut()
        .ok_or("the accessibility bus is not reachable")?;
    tree.reader_mut().insert_text(&node, text)
}

/// The middle of a rectangle.
fn centre(r: &Rect) -> Point {
    Point {
        x: r.x + r.width / 2.0,
        y: r.y + r.height / 2.0,
    }
}

#[cfg(test)]
mod log_tests {
    use super::native_line_due;

    #[test]
    fn native_counts_are_logged_only_when_they_change() {
        let last = std::sync::Mutex::new(None);
        assert_eq!(native_line_due(&last, (0, 0)), None, "nothing to say");
        assert_eq!(native_line_due(&last, (2, 1)), Some((2, 1)));
        for _ in 0..5 {
            assert_eq!(native_line_due(&last, (2, 1)), None, "the same reads");
        }
        assert_eq!(native_line_due(&last, (3, 1)), Some((3, 1)));
        assert_eq!(native_line_due(&last, (0, 0)), Some((0, 0)), "all gone");
    }
}

/// ADR-0040: while a lesson's flag is on, the helper itself refuses all of
/// the assistant's own input, whatever agentd asks. The flag lasts one
/// session: `pap_end` clears it, and a new helper (a restart) starts
/// without it.
#[cfg(test)]
mod lesson_tests {
    use super::*;
    use pikko_agent::computer::{Button, NeverShow, Point, Target};

    fn helper() -> PikkoHelper {
        PikkoHelper::new(PikkoConfig {
            never_show: NeverShow::default(),
            display: std::path::PathBuf::from("/nonexistent/plutos-lesson-test/wayland-0"),
            force_screencopy: false,
            rings: Default::default(),
            waits: Default::default(),
        })
    }

    fn refused<T: std::fmt::Debug>(r: Result<T, HelperError>) -> bool {
        matches!(r, Err(HelperError::Failed(w)) if w == LESSON_REFUSES)
    }

    /// Test builds: a named action held for the next wait (the rig's
    /// `PIKKO_HELPER_TEST_INVOKE_IN_NEXT_WAIT_MS`) never runs in a lesson.
    #[cfg(feature = "test-hooks")]
    #[tokio::test]
    async fn a_held_invoke_never_runs_in_a_lesson() {
        let h = helper();
        let inv = PapInvoke {
            node: Some(5),
            action: "press".into(),
            params: serde_json::json!({}),
            change_id: uuid::Uuid::new_v4(),
            pap_seq: 1,
            risk: pap_tree::Risk::Read,
            wait_for: None,
            timeout_ms: 2000,
            press_unchecked: false,
        };
        *h.held_invoke.lock().unwrap() = Some((inv, std::time::Duration::from_millis(1)));
        h.pap_config(PapConfig {
            lesson: true,
            ..PapConfig::default()
        })
        .await
        .unwrap();
        let _ = h
            .pap_wait("pressed save", std::time::Duration::from_millis(50))
            .await;
        assert_eq!(h.held_runs.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(h.held_invoke.lock().unwrap().is_none(), "dropped, not kept");
    }

    #[tokio::test]
    async fn a_lesson_refuses_the_assistants_own_input() {
        let lesson = PapConfig {
            lesson: true,
            ..PapConfig::default()
        };
        let click = ComputerAction::Click {
            target: Target::Point(Point { x: 1.0, y: 1.0 }),
            button: Button::Left,
            count: 1,
        };
        let typing = ComputerAction::Type { text: "a".into() };
        let invoke = PapInvoke {
            node: Some(5),
            action: "press".into(),
            params: serde_json::json!({}),
            change_id: uuid::Uuid::new_v4(),
            pap_seq: 1,
            risk: pap_tree::Risk::Read,
            wait_for: None,
            timeout_ms: 2000,
            press_unchecked: false,
        };
        let h = helper();
        assert!(!refused(h.perform(&click).await), "no lesson yet");
        h.pap_config(lesson.clone()).await.unwrap();
        assert!(refused(h.perform(&click).await));
        assert!(refused(h.perform_seen(&typing, Some(3)).await));
        assert!(refused(h.pap_invoke(invoke.clone()).await));
        // The session ends: no longer a lesson.
        tokio::time::timeout(std::time::Duration::from_secs(10), h.pap_end())
            .await
            .expect("pap_end answers")
            .unwrap();
        assert!(!refused(h.perform(&click).await));
        assert!(!refused(h.pap_invoke(invoke.clone()).await));
        // A session that isn't a lesson turns it off too.
        h.pap_config(lesson).await.unwrap();
        h.pap_config(PapConfig::default()).await.unwrap();
        assert!(!refused(h.perform(&click).await));
        // A restarted helper starts without it.
        assert!(!refused(helper().perform(&click).await));
    }
}

/// ADR-0043: the browser add-on's route for web pages is off unless agentd
/// says `browser_addon`. Off, the helper never opens the browser's socket
/// (the bridge reads every page); on, it opens it as Task 44c does.
#[cfg(all(test, target_os = "linux"))]
mod browser_route_tests {
    use super::*;
    use pikko_agent::computer::NeverShow;

    fn helper() -> PikkoHelper {
        PikkoHelper::new(PikkoConfig {
            never_show: NeverShow::default(),
            display: std::path::PathBuf::from("/nonexistent/plutos-route-test/wayland-0"),
            force_screencopy: false,
            rings: Default::default(),
            waits: Default::default(),
        })
    }

    #[tokio::test]
    async fn the_browser_socket_opens_only_with_the_route_on() {
        let runtime = std::env::temp_dir().join(format!("pap-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&runtime);
        std::fs::create_dir_all(&runtime).unwrap();
        let socket = socket_in(&runtime);
        let h = helper();
        let sites =
            std::collections::BTreeMap::from([("https://mail.example.com".to_string(), 3u8)]);
        // Off (the default): a session that decided sites reads, and no socket.
        h.pap_config(PapConfig::default()).await.unwrap();
        h.pap_sites(sites.clone()).await.unwrap();
        h.open_browser_door_in(Some(&runtime)).await;
        assert!(!socket.exists(), "no socket with the route off");
        // On: the socket, as before.
        h.pap_config(PapConfig {
            browser_addon: true,
            ..PapConfig::default()
        })
        .await
        .unwrap();
        h.open_browser_door_in(Some(&runtime)).await;
        assert!(socket.exists(), "the socket with the route on");
        // Turned off again: it goes at once.
        h.pap_config(PapConfig::default()).await.unwrap();
        assert!(
            !socket.exists(),
            "the socket goes when the route is turned off"
        );
        h.open_browser_door_in(Some(&runtime)).await;
        assert!(!socket.exists(), "and doesn't come back");
        let _ = std::fs::remove_dir_all(&runtime);
    }
}
