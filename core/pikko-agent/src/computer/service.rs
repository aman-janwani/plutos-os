//! agentd's side of computer control: `look` with consent, redaction and the
//! helper's life (started on use, dropped 30 s after the last use).
//!
//! Screenshots never touch disk: a capture lives in memory from the helper's
//! answer until it has been redacted and sent, and is then dropped.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::sync::{Notify, mpsc, watch};
use uuid::Uuid;

use super::consent::{PendingStore, QUESTION_TTL, ScreenAccess};
pub use super::helper::HELPER_STOPPED;
use super::helper::{BarState, Capture, HelperError, HelperEvent, InputHelper, Permission};
use super::redact::{redact, redact_image, to_snapshot_jpeg};
use super::remote::{ChildLauncher, RemoteHelper, trusted_launcher};
use super::rules::NeverShow;
use super::session::{
    CANT_HIDE, Clock, Session, SessionDeps, SessionState, StepLog, outline, start_preview,
};
use super::{ComputerAction, Element, Point, Rect};
use crate::events::EventHub;
use crate::ipc::{PendingQuestion, Response, SessionPhase, SessionView, Settled, Where};
use crate::lock::{LOCKED_REFUSAL, LockWatch};
use crate::model::{Used, VisionHandle, VisionRoute, VisionSetupError};

/// The sentence every look asks with (R11).
pub const CLOUD_LOOK_SENTENCE: &str =
    "This uses a cloud model. It will see your screen (with passwords hidden).";
/// The reply with "This device only" on (R11).
pub const DEVICE_ONLY_WORDS: &str = "This computer is set to keep everything on the device, and the on-device model arrives in an update. Turn off \"This device only\" to let me use a cloud model for this.";
const NO_TRUSTED_DISPLAY: &str =
    "I can't reach the screen yet because the desktop isn't ready. Try again in a moment.";
const SPENT_WORDS: &str = "You've reached your monthly limit for cloud AI.";
/// What a second `do` is told while one is running.
pub const BUSY_WORDS: &str = "I'm already using your computer for another job.";
/// What `do` is told while the screen is shared, unless the person allowed it.
pub const SHARED_WORDS: &str = "Your screen is being shared with someone else, so I stopped.";
const NOTHING_RUNNING: &str = "I'm not using your computer right now.";
const STOPPED_WORDS: &str = "Stopped. I won't do anything more.";
const SWITCHED_OFF: &str = "You turned off screen access, so I stopped.";
/// How long a finished session's step log is kept in memory.
pub const LOG_KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The driver reads the bar's Pause and Stop this often, even mid model call.
const POLL: Duration = Duration::from_millis(25);
/// A picture's length for the cost estimate (a full screen, as the spending check assumes).
const ESTIMATE_IMAGE_BYTES: usize = 500_000;
/// Steps a small and a large job take, for the estimate (R17).
const ESTIMATE_STEPS: (f64, f64) = (8.0, 15.0);
/// The symbol when the spending cap carries none (R17).
const DEFAULT_SYMBOL: &str = "\u{20b9}";

/// "about ₹4–8 for this task" (R17).
pub fn estimate_text(low: f64, high: f64, symbol: &str) -> String {
    fn amount(v: f64) -> String {
        if v >= 1.0 {
            format!("{v:.0}")
        } else {
            format!("{v:.2}")
        }
    }
    format!(
        "about {symbol}{}\u{2013}{} for this task",
        amount(low),
        amount(high)
    )
}

/// The helper is dropped this long after its last use (R13).
pub const DEFAULT_IDLE_CLOSE: Duration = Duration::from_secs(30);

/// Where the screen-reading model comes from.
#[async_trait]
pub trait VisionSource: Send + Sync {
    fn device_only(&self) -> bool;
    /// The cloud model with its spending check.
    async fn cloud_route(&self) -> Result<VisionRoute, VisionSetupError>;
}

/// The real source: the chooser and its `models.toml`.
pub struct ChooserVision(pub VisionHandle);

#[async_trait]
impl VisionSource for ChooserVision {
    fn device_only(&self) -> bool {
        self.0.is_device_only()
    }
    async fn cloud_route(&self) -> Result<VisionRoute, VisionSetupError> {
        self.0.route(false).await
    }
}

/// Starts a helper. Errors are plain words.
pub trait HelperFactory: Send + Sync {
    fn start(&self) -> Result<Arc<dyn InputHelper>, String>;
}

/// Starts the real helper with the trusted display from the runtime folder.
pub struct RemoteHelperFactory {
    base: ChildLauncher,
    runtime_dir: PathBuf,
}

impl RemoteHelperFactory {
    pub fn new(base: ChildLauncher, runtime_dir: PathBuf) -> Self {
        Self { base, runtime_dir }
    }
}

impl HelperFactory for RemoteHelperFactory {
    fn start(&self) -> Result<Arc<dyn InputHelper>, String> {
        let launcher = trusted_launcher(self.base.clone(), &self.runtime_dir)
            .map_err(|_| NO_TRUSTED_DISPLAY.to_string())?;
        Ok(Arc::new(RemoteHelper::new(Box::new(launcher))))
    }
}

enum Question {
    Look {
        window: Option<String>,
        route: VisionRoute,
    },
    /// The start of a `do`; a yes spawns the session.
    Start {
        goal: String,
        route: VisionRoute,
        estimate: Option<String>,
        allow_shared: bool,
    },
    /// A risky click inside the running session `sid`; the driver waits on `answers`.
    Click {
        sid: u64,
        answers: mpsc::UnboundedSender<Answer>,
    },
}

enum Answer {
    Yes,
    No,
}

/// The one running session, as `stop` and the busy check see it.
struct Active {
    sid: u64,
    stop: Arc<Notify>,
    finished: watch::Receiver<bool>,
}

#[derive(Default)]
struct Slot {
    helper: Option<Arc<dyn InputHelper>>,
    /// Bumped on every use; an idle timer only closes the helper if no use came after it.
    uses: u64,
}

pub struct ComputerService {
    me: Weak<ComputerService>,
    access: Arc<dyn ScreenAccess>,
    lock: Arc<dyn LockWatch>,
    events: Arc<EventHub>,
    vision: Arc<dyn VisionSource>,
    factory: Arc<dyn HelperFactory>,
    clock: Arc<dyn Clock>,
    never_show: NeverShow,
    idle_close: Duration,
    questions: PendingStore<Question>,
    slot: Mutex<Slot>,
    /// One look at a time.
    busy: tokio::sync::Mutex<()>,
    /// At most one session at a time.
    active: Mutex<Option<Active>>,
    next_session: AtomicU64,
    /// The step log of the last session, kept in memory for `LOG_KEEP`.
    log: Mutex<Option<(Instant, Vec<StepLog>)>>,
}

impl ComputerService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        access: Arc<dyn ScreenAccess>,
        lock: Arc<dyn LockWatch>,
        events: Arc<EventHub>,
        vision: Arc<dyn VisionSource>,
        factory: Arc<dyn HelperFactory>,
        clock: Arc<dyn Clock>,
        idle_close: Duration,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| ComputerService {
            me: me.clone(),
            access,
            lock,
            events,
            vision,
            factory,
            clock,
            never_show: NeverShow::default(),
            idle_close,
            questions: PendingStore::new(QUESTION_TTL),
            slot: Mutex::new(Slot::default()),
            busy: tokio::sync::Mutex::new(()),
            active: Mutex::new(None),
            next_session: AtomicU64::new(1),
            log: Mutex::new(None),
        })
    }

    /// True while a helper process exists.
    pub fn helper_running(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .helper
            .is_some()
    }

    /// One waiting question, as the person is asked it.
    pub fn pending_one(&self, id: Uuid) -> Option<PendingQuestion> {
        self.pending().into_iter().find(|q| q.id == id)
    }

    /// The questions waiting for an answer.
    pub fn pending(&self) -> Vec<PendingQuestion> {
        self.questions.list(self.clock.now())
    }

    fn refused(message: impl Into<String>) -> Response {
        Response::Refused {
            message: message.into(),
            place: None,
        }
    }

    /// The refusals every look goes through, in order, before anything starts.
    fn gate(&self) -> Option<Response> {
        if !self.access.allowed() {
            return Some(Self::refused(
                Permission::PikkoScreenAccess.how_to_turn_on(),
            ));
        }
        if self.lock.locked() {
            return Some(Self::refused(LOCKED_REFUSAL));
        }
        None
    }

    pub async fn look(&self, window: Option<String>) -> Response {
        if let Some(refusal) = self.gate() {
            return refusal;
        }
        if self.vision.device_only() {
            return Self::refused(DEVICE_ONLY_WORDS);
        }
        let route = match self.vision.cloud_route().await {
            Ok(r) => r,
            Err(e) => return Self::refused(e.to_string()),
        };
        // Cloud only (R11): every look asks first.
        let id = Uuid::new_v4();
        let question = PendingQuestion {
            id,
            summary: "Look at your screen".into(),
            details: vec![CLOUD_LOOK_SENTENCE.into()],
            approve_label: Some("Look".into()),
            place: Some(Where::Cloud),
        };
        self.questions.add(
            question.clone(),
            Question::Look { window, route },
            self.clock.now(),
        );
        self.publish_question(&question);
        Self::needs_approval(&question)
    }

    /// `do`: the refusals in order, then the question that starts the session.
    pub async fn start(&self, goal: String, allow_while_shared: bool) -> Response {
        if let Some(refusal) = self.gate() {
            return refusal;
        }
        if self.session_active() {
            return Self::refused(BUSY_WORDS);
        }
        if self.vision.device_only() {
            return Self::refused(DEVICE_ONLY_WORDS);
        }
        let route = match self.vision.cloud_route().await {
            Ok(r) => r,
            Err(e) => return Self::refused(e.to_string()),
        };
        if !allow_while_shared {
            let helper = match self.helper() {
                Ok(h) => h,
                Err(words) => return Self::refused(words),
            };
            let shared = helper.shared().await;
            drop(helper);
            self.slot.lock().unwrap_or_else(|e| e.into_inner()).uses += 1;
            self.schedule_idle_close();
            match shared {
                Ok(false) => {}
                Ok(true) => return Self::refused(SHARED_WORDS),
                Err(e) => return helper_failure(e),
            }
        }
        let estimate = route
            .budget
            .step_estimate(ESTIMATE_IMAGE_BYTES)
            .map(|c| estimate_text(c * ESTIMATE_STEPS.0, c * ESTIMATE_STEPS.1, DEFAULT_SYMBOL));
        let mut details = vec![start_preview(&goal)];
        if route.used == Used::Cloud {
            details.push(CLOUD_LOOK_SENTENCE.into());
        }
        details.extend(estimate.clone());
        let question = PendingQuestion {
            id: Uuid::new_v4(),
            summary: format!("Use your computer to: {}", goal.trim()),
            details,
            approve_label: Some("Start".into()),
            place: Some(Where::Cloud),
        };
        self.questions.add(
            question.clone(),
            Question::Start {
                goal,
                route,
                estimate,
                allow_shared: allow_while_shared,
            },
            self.clock.now(),
        );
        self.publish_question(&question);
        Self::needs_approval(&question)
    }

    /// True while a session is running or waiting for an answer.
    pub fn session_active(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// A yes to the start question: the session's driver task starts.
    async fn begin(
        &self,
        goal: String,
        route: VisionRoute,
        estimate: Option<String>,
        allow_shared: bool,
    ) -> Response {
        let Some(me) = self.me.upgrade() else {
            return Self::refused("I can't start that right now.");
        };
        let helper = match self.helper() {
            Ok(h) => h,
            Err(words) => return Self::refused(words),
        };
        let stop = Arc::new(Notify::new());
        let (done_tx, done_rx) = watch::channel(false);
        let sid = {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if active.is_some() {
                return Self::refused(BUSY_WORDS);
            }
            let sid = self.next_session.fetch_add(1, Ordering::SeqCst);
            *active = Some(Active {
                sid,
                stop: stop.clone(),
                finished: done_rx,
            });
            sid
        };
        let started = SessionView {
            phase: SessionPhase::Starting,
            text: "Starting.".into(),
            step: 0,
            place: Some(Where::Cloud),
            estimate: estimate.clone(),
        };
        tokio::spawn(async move {
            me.drive(sid, goal, route, helper, estimate, allow_shared, stop)
                .await;
            let _ = done_tx.send(true);
        });
        Response::Session(started)
    }

    /// `stop`: ends the running session and hides the bar before it answers.
    pub async fn stop(&self) -> Response {
        let found = {
            let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            active
                .as_ref()
                .map(|a| (a.stop.clone(), a.finished.clone()))
        };
        let Some((stop, mut finished)) = found else {
            return Response::Done {
                message: NOTHING_RUNNING.into(),
                place: None,
                change_id: None,
                result: None,
            };
        };
        stop.notify_one();
        let _ =
            tokio::time::timeout(Duration::from_secs(10), finished.wait_for(|done| *done)).await;
        Response::Done {
            message: STOPPED_WORDS.into(),
            place: None,
            change_id: None,
            result: None,
        }
    }

    /// The step log of the last session, while it is still within `LOG_KEEP`.
    pub fn last_session_log(&self) -> Vec<StepLog> {
        let now = self.clock.now();
        let mut log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        if log
            .as_ref()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= LOG_KEEP)
        {
            *log = None;
        }
        log.as_ref()
            .map(|(_, steps)| steps.clone())
            .unwrap_or_default()
    }

    /// The session's driver: steps until it is over, asks risky questions
    /// through the pending store, and reads the bar's Pause and Stop every
    /// 25 ms even while a model call is in flight.
    #[allow(clippy::too_many_arguments)]
    async fn drive(
        self: Arc<Self>,
        sid: u64,
        goal: String,
        route: VisionRoute,
        helper: Arc<dyn InputHelper>,
        estimate: Option<String>,
        allow_shared: bool,
        stop: Arc<Notify>,
    ) {
        let tee = Arc::new(Tee::new(helper.clone()));
        if allow_shared {
            // `--even-while-sharing`: the helper's own check lets this session through.
            let _ = tee.allow_shared(true).await;
        }
        let mut deps = SessionDeps::from_route(tee.clone(), route);
        deps.never_show = self.never_show.clone();
        deps.clock = self.clock.clone();
        // The cloud indicator is on for as long as the session can send a picture.
        let _cloud = self.events.cloud_use();
        let mut session = Session::new(&goal);
        session.approve(1);
        let mut last: Option<SessionView> = None;
        self.publish_view(&mut last, &session, &estimate);
        let mut final_note: Option<&str> = None;
        let mut stopped = false;
        while !stopped && !session.is_over() {
            if !self.access.allowed() {
                session.stop();
                final_note = Some(SWITCHED_OFF);
                break;
            }
            if let SessionState::WaitingApproval { id, preview } = session.state().clone() {
                let (tx, mut rx) = mpsc::unbounded_channel();
                let question = PendingQuestion {
                    id: Uuid::new_v4(),
                    summary: preview,
                    details: Vec::new(),
                    approve_label: Some("Click".into()),
                    place: Some(Where::Cloud),
                };
                self.questions.add(
                    question.clone(),
                    Question::Click { sid, answers: tx },
                    self.clock.now(),
                );
                self.publish_question(&question);
                self.publish_view(&mut last, &session, &estimate);
                loop {
                    tokio::select! {
                        answer = rx.recv() => {
                            // A question that expired is a no.
                            match answer {
                                Some(Answer::Yes) => session.approve(id),
                                _ => session.decline(id),
                            }
                            break;
                        }
                        _ = stop.notified() => { stopped = true; break; }
                        _ = tokio::time::sleep(POLL) => {
                            if tee.poll_stop().await || tee.gone() { stopped = true; break; }
                        }
                    }
                }
                self.questions
                    .remove_where(|q| matches!(q, Question::Click { sid: s, .. } if *s == sid));
            } else {
                let running = session.state() == &SessionState::Running;
                {
                    let step = session.step(&deps);
                    tokio::pin!(step);
                    loop {
                        tokio::select! {
                            _ = &mut step => break,
                            _ = stop.notified() => { stopped = true; break; }
                            _ = tokio::time::sleep(POLL) => {
                                if tee.poll_stop().await || tee.gone() { stopped = true; break; }
                            }
                        }
                    }
                }
                if !running && !stopped {
                    // Paused or handed over: wait for the bar's Resume without spinning.
                    tokio::time::sleep(POLL).await;
                }
            }
            self.publish_view(&mut last, &session, &estimate);
        }
        if stopped {
            session.stop();
        }
        if tee.gone() {
            // The helper died: there is no one to hide the bar (the shell's
            // watchdog does it) and no new helper is started just for that.
            if stopped {
                final_note = Some(HELPER_STOPPED);
            }
        } else {
            if allow_shared {
                let _ = helper.allow_shared(false).await;
            }
            // The bar goes away on every path.
            let _ = helper.bar(BarState::Hidden).await;
        }
        let mut view = view_of(&session, &estimate);
        if let Some(note) = final_note {
            view.text = note.into();
        }
        if last.as_ref() != Some(&view) {
            self.publish_session(view);
        }
        self.questions
            .remove_where(|q| matches!(q, Question::Click { sid: s, .. } if *s == sid));
        *self.log.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((self.clock.now(), session.steps().to_vec()));
        drop(deps);
        drop(tee);
        drop(helper);
        {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if active.as_ref().is_some_and(|a| a.sid == sid) {
                *active = None;
            }
        }
        // The helper is dropped after its idle time, like after a look.
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).uses += 1;
        self.schedule_idle_close();
    }

    /// A session view, and the same step as a plain `Progress` event.
    fn publish_session(&self, view: SessionView) {
        self.events.publish(Response::Progress {
            phase: view.phase,
            step: view.step,
            text: view.text.clone(),
        });
        self.events.publish(Response::Session(view));
    }

    /// Publishes the session's view when it differs from the last one.
    fn publish_view(
        &self,
        last: &mut Option<SessionView>,
        session: &Session,
        estimate: &Option<String>,
    ) {
        let view = view_of(session, estimate);
        if last.as_ref() != Some(&view) {
            *last = Some(view.clone());
            self.publish_session(view);
        }
    }

    /// Tells subscribers (the desktop, a phone) a question is waiting.
    fn publish_question(&self, q: &PendingQuestion) {
        self.events.publish(Self::needs_approval(q));
        self.events.publish(Response::Question {
            id: q.id,
            summary: q.summary.clone(),
            approve_label: q.approve_label.clone(),
            place: q.place,
            expires_in_secs: QUESTION_TTL.as_secs(),
        });
    }

    /// Tells subscribers about questions that ran out of time. The daemon
    /// calls this on its timer, like the executor's sweep.
    pub fn sweep_expired(&self) {
        for id in self.questions.drain_expired(self.clock.now()) {
            self.events.publish(Response::QuestionClosed {
                id,
                how: Settled::Expired,
            });
        }
    }

    fn needs_approval(q: &PendingQuestion) -> Response {
        Response::NeedsApproval {
            id: q.id,
            summary: q.summary.clone(),
            details: q.details.clone(),
            not_run: Vec::new(),
            approve_label: q.approve_label.clone(),
            place: q.place,
        }
    }

    /// A yes to one of this service's questions. `None` when the id is not
    /// one of ours (unknown, answered already, or expired).
    pub async fn approve(&self, id: Uuid) -> Option<Response> {
        let (_, what) = self.questions.take(id, self.clock.now())?;
        self.events.publish(Response::QuestionClosed {
            id,
            how: Settled::Approved,
        });
        // A risky click inside the running session: the driver carries on.
        if let Question::Click { answers, .. } = &what {
            let _ = answers.send(Answer::Yes);
            return Some(Response::Done {
                message: "Okay, I'll go ahead.".into(),
                place: None,
                change_id: None,
                result: None,
            });
        }
        // The switch, the lock and "This device only" are read again: they may have changed while it waited.
        if let Some(refusal) = self.gate() {
            return Some(refusal);
        }
        // "This device only" may have been switched on while it waited (R11).
        if self.vision.device_only() {
            return Some(Self::refused(DEVICE_ONLY_WORDS));
        }
        Some(match what {
            Question::Look { window, route } => self.do_look(window, route).await,
            Question::Start {
                goal,
                route,
                estimate,
                allow_shared,
            } => self.begin(goal, route, estimate, allow_shared).await,
            Question::Click { .. } => unreachable!("answered above"),
        })
    }

    pub fn decline(&self, id: Uuid) -> Option<Response> {
        let (_, what) = self.questions.take(id, self.clock.now())?;
        self.events.publish(Response::QuestionClosed {
            id,
            how: Settled::Declined,
        });
        if let Question::Click { answers, .. } = &what {
            let _ = answers.send(Answer::No);
            return Some(Response::Done {
                message: "Okay, I'll skip that.".into(),
                place: None,
                change_id: None,
                result: None,
            });
        }
        Some(Response::Done {
            message: "Okay, I won't do that.".into(),
            place: None,
            change_id: None,
            result: None,
        })
    }

    fn helper(&self) -> Result<Arc<dyn InputHelper>, String> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot.helper.is_none() {
            slot.helper = Some(self.factory.start()?);
        }
        slot.uses += 1;
        Ok(slot.helper.clone().expect("just set"))
    }

    /// Drops the helper `idle_close` after this use unless it is used again.
    fn schedule_idle_close(&self) {
        let uses = self.slot.lock().unwrap_or_else(|e| e.into_inner()).uses;
        let (me, wait) = (self.me.clone(), self.idle_close);
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(me) = me.upgrade() {
                let mut slot = me.slot.lock().unwrap_or_else(|e| e.into_inner());
                if slot.uses == uses {
                    slot.helper = None;
                }
            }
        });
    }

    /// One redacted, shrunk JPEG of the screen for the phone link. Nothing
    /// goes to a model, so it asks no question; it is refused whenever a look
    /// would be (screen access off, locked). It uses the same helper capture
    /// and the same redaction as a look, and the picture is never written to disk.
    pub async fn snapshot(&self) -> Response {
        if let Some(refusal) = self.gate() {
            return refusal;
        }
        let _one = self.busy.lock().await;
        let helper = match self.helper() {
            Ok(h) => h,
            Err(words) => return Self::refused(words),
        };
        // The "looking" dot shows while the picture is taken, unless a session
        // is running (its own bar is up, and must not be hidden here).
        let session = self.session_active();
        let result = self.snapshot_with(&*helper, !session).await;
        if !session {
            let _ = helper.bar(BarState::Hidden).await;
        }
        drop(helper);
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).uses += 1;
        self.schedule_idle_close();
        result
    }

    async fn snapshot_with(&self, helper: &dyn InputHelper, dot: bool) -> Response {
        use base64::Engine as _;
        if dot && let Err(e) = helper.bar(BarState::Looking).await {
            return helper_failure(e);
        }
        let capture = match helper.capture(None).await {
            Ok(c) => c,
            Err(e) => return helper_failure(e),
        };
        let elements = match helper.elements().await {
            Ok(e) => e,
            Err(e) => return helper_failure(e),
        };
        let img = redact_image(&capture, &elements, &self.never_show);
        drop(capture);
        let Some((jpeg, width, height)) = img.as_ref().and_then(to_snapshot_jpeg) else {
            return Self::refused(CANT_HIDE);
        };
        Response::Snapshot {
            width,
            height,
            jpeg_base64: base64::engine::general_purpose::STANDARD.encode(jpeg),
        }
    }

    async fn do_look(&self, window: Option<String>, route: VisionRoute) -> Response {
        let _one = self.busy.lock().await;
        let helper = match self.helper() {
            Ok(h) => h,
            Err(words) => return Self::refused(words),
        };
        let result = self.look_with(&*helper, window.as_deref(), &route).await;
        // The dot goes away on every path.
        let _ = helper.bar(BarState::Hidden).await;
        drop(helper);
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).uses += 1;
        self.schedule_idle_close();
        result
    }

    async fn look_with(
        &self,
        helper: &dyn InputHelper,
        window: Option<&str>,
        route: &VisionRoute,
    ) -> Response {
        if let Err(e) = helper.bar(BarState::Looking).await {
            return helper_failure(e);
        }
        let capture = match helper.capture(window).await {
            Ok(c) => c,
            Err(e) => return helper_failure(e),
        };
        let elements = match helper.elements().await {
            Ok(e) => e,
            Err(e) => return helper_failure(e),
        };
        let png = redact(&capture, &elements, &self.never_show);
        drop(capture);
        if png.is_empty() {
            return Self::refused(CANT_HIDE);
        }
        let outline = outline(&elements, &self.never_show);
        let Some(_hold) = route.budget.hold_step(png.len()) else {
            return Self::refused(SPENT_WORDS);
        };
        let _cloud = self.events.cloud_use();
        match route.model.describe(&png, &outline).await {
            Ok(description) => Response::Looked {
                description,
                place: Some(Where::Cloud),
            },
            Err(e) => Response::Error {
                message: e.to_string(),
            },
        }
    }
}

fn helper_failure(e: HelperError) -> Response {
    match e {
        HelperError::PermissionMissing { which } => {
            ComputerService::refused(which.how_to_turn_on())
        }
        other => Response::Error {
            message: other.to_string(),
        },
    }
}

/// A session's state in words for clients.
fn view_of(session: &Session, estimate: &Option<String>) -> SessionView {
    let (phase, text) = match session.state() {
        SessionState::Running => (SessionPhase::Running, session.report()),
        // A question is open: the bar and the pending list ask; the phase stays Running.
        SessionState::WaitingApproval { .. } => (SessionPhase::Running, session.report()),
        SessionState::Paused { .. } => (SessionPhase::Paused, session.report()),
        SessionState::HandedOver { reason } => (
            SessionPhase::HandedOver,
            format!("This needs you: {reason}"),
        ),
        SessionState::Done { .. } => (SessionPhase::Done, session.report()),
        SessionState::GaveUp { .. } => (SessionPhase::GaveUp, session.report()),
        SessionState::Stopped => (SessionPhase::Stopped, session.report()),
        SessionState::LimitReached { .. } => (SessionPhase::LimitReached, session.report()),
    };
    SessionView {
        phase,
        text,
        step: session.step_count(),
        place: Some(Where::Cloud),
        estimate: estimate.clone(),
    }
}

/// Wraps the helper so the driver can read the bar's Pause and Stop between
/// model calls without the session losing the Pause and Resume it reads itself.
///
/// The helper takes one call at a time. The driver polls while the session's
/// step is parked, and the session is not run while a poll waits; so a poll
/// must never wait for a call the session has in flight. `in_call` counts the
/// session's calls: a poll that finds one skips (the session reads the same
/// events itself, and the next tick polls again).
struct Tee {
    inner: Arc<dyn InputHelper>,
    held: Mutex<Vec<HelperEvent>>,
    in_call: AtomicUsize,
    /// Set when any call found the helper gone: it died under the session.
    gone: AtomicBool,
}

/// Marks one of the session's helper calls as in flight, until dropped.
struct InCall<'a>(&'a AtomicUsize);

impl<'a> InCall<'a> {
    fn enter(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}

impl Drop for InCall<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Tee {
    fn new(inner: Arc<dyn InputHelper>) -> Self {
        Self {
            inner,
            held: Mutex::new(Vec::new()),
            in_call: AtomicUsize::new(0),
            gone: AtomicBool::new(false),
        }
    }

    /// The helper hung up or was killed during this session.
    fn gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// Passes `r` on, remembering that the helper is gone.
    fn note<T>(&self, r: Result<T, HelperError>) -> Result<T, HelperError> {
        if matches!(r, Err(HelperError::Unreachable)) {
            self.gone.store(true, Ordering::SeqCst);
        }
        r
    }

    fn call(&self) -> InCall<'_> {
        InCall::enter(&self.in_call)
    }

    /// Reads the helper's events now. True if one was Stop; the rest are held
    /// for the session's next read. Skips (false) while the session has a call
    /// in flight.
    async fn poll_stop(&self) -> bool {
        if self.in_call.load(Ordering::SeqCst) > 0 {
            return false;
        }
        let Ok(events) = self.note(self.inner.events().await) else {
            return false;
        };
        let mut stop = false;
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        for e in events {
            if e == HelperEvent::Stop {
                stop = true;
            }
            held.push(e);
        }
        stop
    }
}

#[async_trait]
impl InputHelper for Tee {
    async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
        let _call = self.call();
        self.note(self.inner.screens().await)
    }
    async fn capture(&self, window: Option<&str>) -> Result<Capture, HelperError> {
        let _call = self.call();
        self.note(self.inner.capture(window).await)
    }
    async fn elements(&self) -> Result<Vec<Element>, HelperError> {
        let _call = self.call();
        self.note(self.inner.elements().await)
    }
    async fn element_at(&self, p: Point) -> Result<Option<Element>, HelperError> {
        let _call = self.call();
        self.note(self.inner.element_at(p).await)
    }
    async fn focused(&self) -> Result<Option<Element>, HelperError> {
        let _call = self.call();
        self.note(self.inner.focused().await)
    }
    async fn perform(&self, a: &ComputerAction) -> Result<(), HelperError> {
        let _call = self.call();
        self.note(self.inner.perform(a).await)
    }
    async fn user_active_since(&self, t: Instant) -> Result<bool, HelperError> {
        let _call = self.call();
        self.note(self.inner.user_active_since(t).await)
    }
    async fn bar(&self, state: BarState) -> Result<(), HelperError> {
        let _call = self.call();
        self.note(self.inner.bar(state).await)
    }
    async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
        let _call = self.call();
        let mut out = std::mem::take(&mut *self.held.lock().unwrap_or_else(|e| e.into_inner()));
        out.extend(self.note(self.inner.events().await)?);
        Ok(out)
    }
    async fn shared(&self) -> Result<bool, HelperError> {
        let _call = self.call();
        self.note(self.inner.shared().await)
    }
    async fn allow_shared(&self, allow: bool) -> Result<(), HelperError> {
        let _call = self.call();
        self.note(self.inner.allow_shared(allow).await)
    }
}
