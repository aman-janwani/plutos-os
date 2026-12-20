//! What the on-screen helper can do, and a scripted stand-in for tests.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::action::{ComputerAction, Element, Point, Rect};
use super::pap::{
    CANT_CROP, CANT_INVOKE, CANT_NAME_FILES, CANT_READ_TREES, CANT_TEACH, Mark, PapConfig,
    PapFiles, PapFilesQuery, PapInvoke, PapInvokeOutcome, PapRead, PapScope, PapUpdate,
};

/// A screen image. `scale` is pixels per point; a point `p` lands on pixel
/// `(p - origin) * scale`.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    pub png: Vec<u8>,
    pub origin: Point,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Accessibility,
    ScreenRecording,
    InputMonitoring,
    /// Pikko's own screen-access switch (Settings, AI & privacy), not an OS prompt.
    PikkoScreenAccess,
}

impl Permission {
    /// The System Settings pane for this permission. Opened only when the
    /// person asks; nothing opens it on its own.
    pub fn settings_url(&self) -> &'static str {
        match self {
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            // Nothing to open: the switch is in Pikko's own Settings.
            Self::PikkoScreenAccess => "",
        }
    }

    /// What is missing and how to switch it on, in plain words.
    pub fn how_to_turn_on(&self) -> String {
        if *self == Self::PikkoScreenAccess {
            return "Plutos can't see or use the screen because screen access is off. To turn it on, \
                    open Settings, choose AI & privacy, and switch on \"Let Plutos see and use the screen\". \
                    From a terminal: pikko screen-access on. Then ask me again."
                .into();
        }
        let (what, pane) = match self {
            Self::Accessibility => ("use the mouse and keyboard", "Accessibility"),
            Self::ScreenRecording => (
                "see the screen",
                "Screen & System Audio Recording (called Screen Recording on older Macs)",
            ),
            Self::InputMonitoring => (
                "notice when you use the mouse or keyboard",
                "Input Monitoring",
            ),
            Self::PikkoScreenAccess => unreachable!("answered above"),
        };
        format!(
            "Plutos can't {what} because a permission is switched off. To switch it on: \
             open System Settings, choose Privacy & Security, then {pane}, and turn on agentd \
             (the Plutos service). If you started Plutos by hand from a terminal, macOS asks \
             about that terminal app instead, so turn it on for the terminal app. \
             Then ask me again."
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "error", content = "detail", rename_all = "snake_case")]
pub enum HelperError {
    #[error("Pikko needs a permission to control the screen.")]
    PermissionMissing { which: Permission },
    #[error("The screen helper isn't running.")]
    Unreachable,
    #[error("{0}")]
    Failed(String),
}

/// What a session says when its helper died under it.
pub const HELPER_STOPPED: &str = "The screen helper stopped, so I stopped.";

/// The helper's answer to an action that the person's own keyboard or mouse
/// cut short (the pause latch tripped); the session pauses instead of giving up.
pub const INPUT_CUT_SHORT: &str = "Stopped.";

/// What the status bar shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "text", rename_all = "snake_case")]
pub enum BarState {
    Hidden,
    /// The screen is being looked at (`pikko look`): a dot, no bar. A helper
    /// with no such dot treats it as `Hidden`.
    Looking,
    Working,
    Paused,
    NeedsYou(String),
}

/// Things the person did on the status bar or keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperEvent {
    Stop,
    Pause,
    Resume,
}

#[async_trait]
pub trait InputHelper: Send + Sync {
    async fn screens(&self) -> Result<Vec<Rect>, HelperError>;
    async fn capture(&self, window: Option<&str>) -> Result<Capture, HelperError>;
    /// The front window plus visible windows: every element that must be
    /// hidden (password boxes, never-show and notification windows) first and
    /// never cut, then at most 400 others (R8).
    async fn elements(&self) -> Result<Vec<Element>, HelperError>;
    async fn element_at(&self, p: Point) -> Result<Option<Element>, HelperError>;
    async fn focused(&self) -> Result<Option<Element>, HelperError>;
    async fn perform(&self, a: &ComputerAction) -> Result<(), HelperError>;
    /// `perform`, for an action that may name a node by a PAP key
    /// (`[save]`): `pap_seq` is the seq of the last `PapUpdate` shown to the
    /// model (the tree it saw), and a key is resolved in that tree. None (or
    /// a seq the helper no longer keeps) means the key must be unique on the
    /// whole desktop. A helper without PAP ignores it.
    async fn perform_seen(
        &self,
        a: &ComputerAction,
        pap_seq: Option<u64>,
    ) -> Result<(), HelperError> {
        let _ = pap_seq;
        self.perform(a).await
    }
    async fn user_active_since(&self, t: Instant) -> Result<bool, HelperError>;
    async fn bar(&self, state: BarState) -> Result<(), HelperError>;
    /// Stop, pause and resume requests since the last call.
    async fn events(&self) -> Result<Vec<HelperEvent>, HelperError>;
    /// True while the screen is shared with someone else (or a camera is in
    /// use). Asked once before a session is offered; a helper that cannot tell
    /// says no, and its own reads still refuse while it is shared.
    /// `do --even-while-sharing`: tells the helper that, for the session
    /// that starts now (`true`) or just ended (`false`), a shared screen is
    /// not a reason to refuse. A helper with no such check ignores it.
    async fn allow_shared(&self, allow: bool) -> Result<(), HelperError> {
        let _ = allow;
        Ok(())
    }
    async fn shared(&self) -> Result<bool, HelperError> {
        Ok(false)
    }
    /// Opens the System Settings pane for `which`. Call this only when the
    /// person asked for it: nothing may open Settings or prompt on its own.
    async fn open_settings(&self, which: Permission) -> Result<(), HelperError> {
        let _ = which;
        Err(HelperError::Failed(CANT_OPEN_SETTINGS.into()))
    }
    /// One read of the merged desktop tree as PAP frames (Task 4). A helper
    /// without PAP says it can't, and agentd keeps today's screenshot loop.
    async fn pap_read(&self, req: PapRead) -> Result<PapUpdate, HelperError> {
        let _ = req;
        Err(HelperError::Failed(CANT_READ_TREES.into()))
    }
    /// As `pap_read` for a read that keeps, its frames going on from
    /// `strings`, the stream's string table (fd 4, `pap::stream`): a diff
    /// extends it and a snapshot starts it again. Gives the table back as
    /// the frames leave it, with `PapUpdate::lasting` set. A helper without
    /// this answers as `pap_read` does.
    async fn pap_read_lasting(
        &self,
        req: PapRead,
        strings: pap_schema::StringTable,
    ) -> Result<(PapUpdate, pap_schema::StringTable), HelperError> {
        Ok((self.pap_read(req).await?, strings))
    }
    /// Nobody needs the apps' trees for now (a session or a dump has
    /// ended): the helper stops watching them. The next `pap_read` starts
    /// again by itself. A helper that watches nothing has nothing to do.
    async fn pap_end(&self) -> Result<(), HelperError> {
        Ok(())
    }
    /// agentd's `[pap]` values, sent once at session start (F28).
    async fn pap_config(&self, c: PapConfig) -> Result<(), HelperError> {
        let _ = c;
        Err(HelperError::Failed(CANT_READ_TREES.into()))
    }
    /// The apps' rights the text loop decided (Task 24), by app (its
    /// unit's id), sent whenever they change: from then until `pap_end`
    /// no input lands in a window whose app isn't in it with `act`, or is
    /// unproven. A helper that can't tell does nothing with it.
    async fn pap_rights(
        &self,
        rights: std::collections::BTreeMap<String, u8>,
    ) -> Result<(), HelperError> {
        let _ = rights;
        Ok(())
    }
    /// The sites' rights the text loop decided (Task 44a), by site (as
    /// `pap_tree::Site` writes it), sent before a read whenever they
    /// change: from then until `pap_end` a browser's page whose site isn't
    /// in it with `see` is one closed node, and nothing lands in one whose
    /// site isn't in it with `act`. A helper that can't tell does nothing.
    async fn pap_sites(
        &self,
        sites: std::collections::BTreeMap<String, u8>,
    ) -> Result<(), HelperError> {
        let _ = sites;
        Ok(())
    }
    /// One named action (Task 17): sent to the app that owns the node, with
    /// input only as the risk rules allow when it doesn't answer. A helper
    /// without named actions says it can't.
    async fn pap_invoke(&self, inv: PapInvoke) -> Result<PapInvokeOutcome, HelperError> {
        let _ = inv;
        Err(HelperError::Failed(CANT_INVOKE.into()))
    }
    /// The files a named action may change (Task 17a): the documents open
    /// in the node's window and the paths behind its file tokens. A helper
    /// that can't tell says so, and agentd treats the files as unknown.
    async fn pap_files(&self, q: PapFilesQuery) -> Result<PapFiles, HelperError> {
        let _ = q;
        Err(HelperError::Failed(CANT_NAME_FILES.into()))
    }
    /// Waits for `cond` (`pap_tree::parse`'s grammar, such as `node save
    /// enabled` or `settled 150`) on the apps' trees, for at most
    /// `timeout`, and answers once (Task 28). A condition it can't watch is
    /// refused in words. A helper that can't wait says so.
    async fn pap_wait(
        &self,
        cond: &str,
        timeout: Duration,
    ) -> Result<pap_tree::WaitOutcome, HelperError> {
        let _ = (cond, timeout);
        Err(HelperError::Failed(super::pap::wire::CANT_WAIT_HERE.into()))
    }
    /// Teaching marks pinned to nodes of the desktop tree (Task 32): from
    /// now until the next call the helper has the shell draw each where its
    /// node is, frame by frame, and not at all while the node is gone or
    /// offscreen or its app doesn't allow marks. An empty list takes them
    /// away. A list it can't show anything of is refused in words. A helper
    /// without marks says it can't.
    async fn pap_teach(&self, marks: Vec<Mark>) -> Result<(), HelperError> {
        let _ = marks;
        Err(HelperError::Failed(CANT_TEACH.into()))
    }
    /// A picture of canvas node `node` of the desktop tree alone (Task 35):
    /// a crop of the screen where the canvas is, taken through the same
    /// mask and black-out as a whole picture, at most `SNAPSHOT_WIDTH`
    /// (720) pixels wide. `origin` and `scale` place it on the screen as
    /// for `capture`. Refused, with nothing copied, for a node that isn't a
    /// canvas the helper sent or whose app the session's decided rights
    /// don't give `pixels` (`NO_CANVAS_PIXELS`). A helper that can't says
    /// so (`CANT_CROP`).
    async fn pap_canvas(&self, node: u64) -> Result<Capture, HelperError> {
        let _ = node;
        Err(HelperError::Failed(CANT_CROP.into()))
    }
}

/// What a test's app does when it is invoked, before it answers.
type InvokeEffect = Box<dyn FnOnce() + Send>;

/// What a test's helper answers one `pap_wait` with, made when it is asked.
type WaitAnswer = Box<dyn FnOnce() -> Result<pap_tree::WaitOutcome, HelperError> + Send>;

const CANT_OPEN_SETTINGS: &str = "I can't open System Settings from here.";
#[derive(Default)]
struct State {
    screens: Vec<Rect>,
    steps: VecDeque<(Vec<Element>, Capture)>,
    current: Option<(Vec<Element>, Capture)>,
    element_at: Option<Element>,
    element_in: Vec<(Rect, Option<Element>)>,
    events_on_activity_check: Option<Vec<HelperEvent>>,
    focused: Option<Element>,
    active: bool,
    /// The person's input came at this time: active since any earlier one.
    active_from: Option<Instant>,
    events: VecDeque<Vec<HelperEvent>>,
    fail: Option<HelperError>,
    /// `pap_read` alone fails with this.
    read_fail: Option<HelperError>,
    perform_fail: Option<HelperError>,
    performed: Vec<ComputerAction>,
    /// The `pap_seq` each `perform_seen` call carried (None for `perform`).
    perform_seqs: Vec<Option<u64>>,
    bars: Vec<BarState>,
    captures: usize,
    /// The canvas nodes `pap_canvas` was asked for, in order.
    canvases: Vec<u64>,
    /// What `pap_canvas` answers: by default the current step's capture,
    /// as `capture` does.
    canvas_answer: Option<Result<Capture, HelperError>>,
    shared: bool,
    allow_shared: Vec<bool>,
    pap: VecDeque<Vec<Vec<u8>>>,
    pap_last: Option<Vec<Vec<u8>>>,
    /// The tree the last kept read's answer left agentd's copy at.
    pap_tree: Option<pap_tree::Mirror>,
    pap_looks: VecDeque<Vec<Vec<u8>>>,
    pap_look_last: Option<Vec<Vec<u8>>>,
    /// Settle looks are refused as an older helper refuses a scope it
    /// can't read.
    no_looks: bool,
    pap_reads: Vec<PapRead>,
    pap_configs: Vec<PapConfig>,
    /// What `pap_rights` was told, in order.
    pap_rights: Vec<std::collections::BTreeMap<String, u8>>,
    /// What `pap_sites` was told, in order.
    pap_sites: Vec<std::collections::BTreeMap<String, u8>>,
    pap_ends: usize,
    /// A lesson's flag (ADR-0040), as a real helper keeps it: set by a
    /// lesson's `pap_config`, cleared by a `pap_end` that works or a
    /// restart. While it is on, the assistant's input is refused.
    lesson: bool,
    /// `pap_end` fails (the helper can't confirm the session is over).
    pap_end_fails: bool,
    /// It can't run a lesson (an older helper).
    no_lessons: bool,
    /// "config" and "read", in the order they came.
    pap_calls: Vec<&'static str>,
    invokes: Vec<PapInvoke>,
    invoke_answers: VecDeque<(Result<PapInvokeOutcome, HelperError>, Option<InvokeEffect>)>,
    /// `pap_files`: each node's window documents, and each token's path.
    documents: std::collections::HashMap<u64, Vec<String>>,
    /// The nodes whose documents are several tabs'.
    shared_documents: std::collections::HashSet<u64>,
    file_tokens: std::collections::HashMap<String, String>,
    files_asked: Vec<PapFilesQuery>,
    /// `pap_wait`: each condition and timeout asked, and what to answer.
    waits: Vec<(String, Duration)>,
    wait_answers: VecDeque<WaitAnswer>,
    /// The bar last shown when each wait was asked.
    wait_bars: Vec<Option<BarState>>,
    /// Every `pap_teach`, in order, and what the next ones answer.
    teaches: Vec<Vec<Mark>>,
    teach_answers: VecDeque<Result<(), HelperError>>,
}

/// Scripted helper: nothing real is touched.
///
/// One step cursor serves `capture` and `elements`, so they always describe
/// the same moment. The cursor moves only when a test calls `advance`;
/// `perform` does not move it. Past the last step it stays.
///
/// `element_at` and `focused` are separate fixed values (`set_element_at`,
/// `set_focused`) that don't follow the cursor, so a test can change them
/// between a look and an action. `put_at` gives `element_at` a different
/// answer inside one area (the last area added wins).
#[derive(Default)]
pub struct FakeHelper {
    s: Mutex<State>,
}

impl FakeHelper {
    pub fn new() -> Self {
        Self::default()
    }
    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn set_screens(&self, screens: Vec<Rect>) {
        self.st().screens = screens;
    }
    /// Queues one step's element tree and image.
    pub fn push_step(&self, elements: Vec<Element>, capture: Capture) {
        let mut s = self.st();
        if s.current.is_none() {
            s.current = Some((elements, capture));
        } else {
            s.steps.push_back((elements, capture));
        }
    }
    /// Moves every read to the next queued step (the last step repeats).
    pub fn advance(&self) {
        let mut s = self.st();
        if let Some(next) = s.steps.pop_front() {
            s.current = Some(next);
        }
    }
    pub fn set_element_at(&self, e: Option<Element>) {
        self.st().element_at = e;
    }
    /// Makes `element_at` answer `e` for any point inside `area`.
    pub fn put_at(&self, area: Rect, e: Option<Element>) {
        self.st().element_in.push((area, e));
    }
    /// Queues these events the next time `user_active_since` is called, as if
    /// they arrived during that check.
    pub fn push_events_on_activity_check(&self, events: Vec<HelperEvent>) {
        self.st().events_on_activity_check = Some(events);
    }
    pub fn set_focused(&self, e: Option<Element>) {
        self.st().focused = e;
    }
    /// Makes `shared` answer yes or no.
    pub fn set_shared(&self, shared: bool) {
        self.st().shared = shared;
    }
    pub fn set_user_active(&self, active: bool) {
        self.st().active = active;
    }
    /// The person used the mouse or keyboard at `t`: `user_active_since`
    /// says yes for any earlier time.
    pub fn set_user_active_from(&self, t: Instant) {
        self.st().active_from = Some(t);
    }
    /// Queues the events returned by one `events` call.
    pub fn push_events(&self, events: Vec<HelperEvent>) {
        self.st().events.push_back(events);
    }
    /// Makes every call fail as if a permission were switched off.
    pub fn fail_with_permission(&self, which: Permission) {
        self.st().fail = Some(HelperError::PermissionMissing { which });
    }
    /// Makes the next `perform` fail with `e` (and only that one).
    pub fn fail_next_perform(&self, e: HelperError) {
        self.st().perform_fail = Some(e);
    }
    /// Makes every call fail with `e`.
    pub fn fail_with(&self, e: HelperError) {
        self.st().fail = Some(e);
    }
    /// Makes every `pap_read` fail with `e`; other calls still answer.
    pub fn fail_reads_with(&self, e: HelperError) {
        self.st().read_fail = Some(e);
    }
    /// Queues the frames one `pap_read` answers. Reads take them in order;
    /// past the last, the last repeats. With none pushed, `pap_read` says
    /// the helper can't read app trees, as an old helper does.
    pub fn push_pap(&self, frames: Vec<Vec<u8>>) {
        self.st().pap.push_back(frames);
    }
    /// Queues the frames one settle look (`PapScope::Settle`) answers, in
    /// order; past the last, the last repeats. With none pushed, a settle
    /// look answers a snapshot of the tree the last other read left.
    /// Other reads, looks or not, take `push_pap`'s queue.
    pub fn push_pap_look(&self, frames: Vec<Vec<u8>>) {
        self.st().pap_looks.push_back(frames);
    }
    /// Makes every settle look fail as an older helper's does (it can't
    /// read the `settle` scope); other reads still answer.
    pub fn refuse_looks(&self) {
        self.st().no_looks = true;
    }
    /// What `pap_read` was asked, in order.
    pub fn pap_reads(&self) -> Vec<PapRead> {
        self.st().pap_reads.clone()
    }
    /// The PAP calls ("config", "read"), in order.
    pub fn pap_calls(&self) -> Vec<&'static str> {
        self.st().pap_calls.clone()
    }
    /// What `pap_config` was told, in order.
    pub fn pap_configs(&self) -> Vec<PapConfig> {
        self.st().pap_configs.clone()
    }
    /// What `pap_rights` was told, in order.
    pub fn pap_rights_sent(&self) -> Vec<std::collections::BTreeMap<String, u8>> {
        self.st().pap_rights.clone()
    }
    /// What `pap_sites` was told, in order.
    pub fn pap_sites_sent(&self) -> Vec<std::collections::BTreeMap<String, u8>> {
        self.st().pap_sites.clone()
    }
    /// How many times it was told nobody needs the trees (`pap_end`).
    pub fn pap_ends(&self) -> usize {
        self.st().pap_ends
    }
    /// Whether a lesson's flag is on in it (ADR-0040).
    pub fn in_lesson(&self) -> bool {
        self.st().lesson
    }
    /// Makes `pap_end` fail (true), or work again.
    pub fn fail_pap_end(&self, fail: bool) {
        self.st().pap_end_fails = fail;
    }
    /// It answers a lesson's config as a helper that can't run one.
    pub fn refuse_lessons(&self) {
        self.st().no_lessons = true;
    }
    /// A new helper process starts (a test factory's restart): no lesson.
    pub fn restarted(&self) {
        self.st().lesson = false;
    }
    /// Queues what one `pap_invoke` answers. With none queued it answers
    /// done.
    pub fn push_invoke(&self, answer: Result<PapInvokeOutcome, HelperError>) {
        self.st().invoke_answers.push_back((answer, None));
    }
    /// Like [`Self::push_invoke`], and `effect` runs before it answers: what
    /// the app did (it saved, renamed, exported) before it said so.
    pub fn push_invoke_doing(
        &self,
        answer: Result<PapInvokeOutcome, HelperError>,
        effect: impl FnOnce() + Send + 'static,
    ) {
        self.st()
            .invoke_answers
            .push_back((answer, Some(Box::new(effect))));
    }
    /// What `pap_invoke` was asked, in order.
    /// Queues what one `pap_wait` answers. With none queued it answers
    /// true at once.
    pub fn push_wait(&self, answer: Result<pap_tree::WaitOutcome, HelperError>) {
        self.push_wait_with(move || answer);
    }
    /// Like [`Self::push_wait`], and `effect` runs during the wait: what
    /// happened on screen (the person's press) before it answered.
    pub fn push_wait_doing(
        &self,
        answer: Result<pap_tree::WaitOutcome, HelperError>,
        effect: impl FnOnce() + Send + 'static,
    ) {
        self.push_wait_with(move || {
            effect();
            answer
        });
    }
    /// Queues what one `pap_wait` answers, made when it is asked (an
    /// answer that names the time, say).
    pub fn push_wait_with(
        &self,
        answer: impl FnOnce() -> Result<pap_tree::WaitOutcome, HelperError> + Send + 'static,
    ) {
        self.st().wait_answers.push_back(Box::new(answer));
    }
    /// The bar shown while each `pap_wait` was asked, in order.
    pub fn bar_during_waits(&self) -> Vec<Option<BarState>> {
        self.st().wait_bars.clone()
    }
    /// Every `pap_wait` asked: its condition and timeout, in order.
    pub fn pap_waits(&self) -> Vec<(String, Duration)> {
        self.st().waits.clone()
    }
    pub fn invokes(&self) -> Vec<PapInvoke> {
        self.st().invokes.clone()
    }
    /// Every `pap_teach` asked, in order (Task 32).
    pub fn teaches(&self) -> Vec<Vec<Mark>> {
        self.st().teaches.clone()
    }
    /// Queues what one `pap_teach` answers. With none queued it answers
    /// done.
    pub fn push_teach(&self, answer: Result<(), HelperError>) {
        self.st().teach_answers.push_back(answer);
    }
    /// Makes `pap_files` name these documents for an action on `node`.
    pub fn set_documents(&self, node: u64, documents: Vec<String>) {
        self.st().documents.insert(node, documents);
    }
    /// Like [`Self::set_documents`], for a node in one of several tabs: they
    /// are all the tabs' (`PapFiles::shared`).
    pub fn set_shared_documents(&self, node: u64, documents: Vec<String>) {
        self.set_documents(node, documents);
        self.st().shared_documents.insert(node);
    }
    /// Makes `pap_files` say file token `token` is the file at `path`.
    pub fn set_file_token(&self, token: &str, path: &str) {
        self.st().file_tokens.insert(token.into(), path.into());
    }
    /// What `pap_files` was asked, in order.
    pub fn files_asked(&self) -> Vec<PapFilesQuery> {
        self.st().files_asked.clone()
    }
    /// What `allow_shared` was told, in order.
    pub fn allow_shared_calls(&self) -> Vec<bool> {
        self.st().allow_shared.clone()
    }
    pub fn clear_failure(&self) {
        self.st().fail = None;
    }
    pub fn performed(&self) -> Vec<ComputerAction> {
        self.st().performed.clone()
    }
    /// The `pap_seq` of each action in `performed`, in order.
    pub fn perform_seqs(&self) -> Vec<Option<u64>> {
        self.st().perform_seqs.clone()
    }
    pub fn bar_states(&self) -> Vec<BarState> {
        self.st().bars.clone()
    }
    /// How many times the screen was captured.
    pub fn captures(&self) -> usize {
        self.st().captures
    }
    /// The canvas nodes `pap_canvas` was asked for, in order (Task 35).
    pub fn canvases(&self) -> Vec<u64> {
        self.st().canvases.clone()
    }
    /// What every `pap_canvas` answers from now on.
    pub fn answer_canvas(&self, answer: Result<Capture, HelperError>) {
        self.st().canvas_answer = Some(answer);
    }
    fn check(&self) -> Result<(), HelperError> {
        match &self.st().fail {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl InputHelper for FakeHelper {
    async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
        self.check()?;
        Ok(self.st().screens.clone())
    }
    async fn capture(&self, _window: Option<&str>) -> Result<Capture, HelperError> {
        self.check()?;
        let mut s = self.st();
        s.captures += 1;
        s.current
            .as_ref()
            .map(|(_, c)| c.clone())
            .ok_or_else(|| HelperError::Failed("There is nothing on screen to look at.".into()))
    }
    async fn pap_canvas(&self, node: u64) -> Result<Capture, HelperError> {
        self.check()?;
        let mut s = self.st();
        s.canvases.push(node);
        if let Some(a) = &s.canvas_answer {
            return a.clone();
        }
        s.current
            .as_ref()
            .map(|(_, c)| c.clone())
            .ok_or_else(|| HelperError::Failed("There is nothing on screen to look at.".into()))
    }
    async fn elements(&self) -> Result<Vec<Element>, HelperError> {
        self.check()?;
        Ok(self
            .st()
            .current
            .as_ref()
            .map(|(e, _)| e.clone())
            .unwrap_or_default())
    }
    async fn element_at(&self, p: Point) -> Result<Option<Element>, HelperError> {
        self.check()?;
        let s = self.st();
        match s.element_in.iter().rev().find(|(area, _)| area.contains(p)) {
            Some((_, e)) => Ok(e.clone()),
            None => Ok(s.element_at.clone()),
        }
    }
    async fn focused(&self) -> Result<Option<Element>, HelperError> {
        self.check()?;
        Ok(self.st().focused.clone())
    }
    async fn perform(&self, a: &ComputerAction) -> Result<(), HelperError> {
        self.perform_seen(a, None).await
    }
    async fn perform_seen(
        &self,
        a: &ComputerAction,
        pap_seq: Option<u64>,
    ) -> Result<(), HelperError> {
        self.check()?;
        if self.st().lesson {
            return Err(HelperError::Failed(super::pap::wire::LESSON_REFUSES.into()));
        }
        if let Some(e) = self.st().perform_fail.take() {
            return Err(e);
        }
        self.st().performed.push(a.clone());
        self.st().perform_seqs.push(pap_seq);
        Ok(())
    }
    async fn user_active_since(&self, t: Instant) -> Result<bool, HelperError> {
        self.check()?;
        let mut s = self.st();
        if let Some(events) = s.events_on_activity_check.take() {
            s.events.push_back(events);
        }
        Ok(s.active || s.active_from.is_some_and(|a| a > t))
    }
    async fn bar(&self, state: BarState) -> Result<(), HelperError> {
        self.check()?;
        self.st().bars.push(state);
        Ok(())
    }
    async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
        self.check()?;
        Ok(self.st().events.pop_front().unwrap_or_default())
    }
    async fn shared(&self) -> Result<bool, HelperError> {
        self.check()?;
        Ok(self.st().shared)
    }
    async fn allow_shared(&self, allow: bool) -> Result<(), HelperError> {
        self.check()?;
        self.st().allow_shared.push(allow);
        Ok(())
    }
    async fn pap_read(&self, req: PapRead) -> Result<PapUpdate, HelperError> {
        self.check()?;
        let mut s = self.st();
        let settle = req.scope == PapScope::Settle;
        s.pap_reads.push(req);
        s.pap_calls.push("read");
        if let Some(e) = s.read_fail.clone() {
            return Err(e);
        }
        if settle {
            if s.no_looks {
                return Err(HelperError::Failed(CANT_READ_TREES.into()));
            }
            if let Some(next) = s.pap_looks.pop_front() {
                s.pap_look_last = Some(next);
            }
            if let Some(frames) = &s.pap_look_last {
                return Ok(PapUpdate {
                    frames: frames.clone(),
                    lasting: false,
                });
            }
            return match &s.pap_tree {
                Some(m) => {
                    let mut strings = pap_schema::StringTable::default();
                    let parts = m.to_snapshot(&mut strings);
                    Ok(PapUpdate {
                        frames: pap_schema::encode_parts(1, &parts),
                        lasting: false,
                    })
                }
                None => Err(HelperError::Failed(CANT_READ_TREES.into())),
            };
        }
        if let Some(next) = s.pap.pop_front() {
            s.pap_last = Some(next);
        }
        let Some(frames) = s.pap_last.clone() else {
            return Err(HelperError::Failed(CANT_READ_TREES.into()));
        };
        // Follow the tree the answer leaves agentd's copy at.
        let mut m = s.pap_tree.clone().unwrap_or_default();
        m.clear_strings();
        let applied = frames.iter().all(|f| {
            pap_schema::decode_frame(f, pap_schema::MAX_PART_BYTES)
                .ok()
                .is_some_and(|frame| m.apply(&frame).is_ok())
        });
        if applied {
            s.pap_tree = Some(m);
        }
        Ok(PapUpdate {
            frames,
            lasting: false,
        })
    }
    async fn pap_end(&self) -> Result<(), HelperError> {
        self.check()?;
        let mut s = self.st();
        s.pap_ends += 1;
        if s.pap_end_fails {
            return Err(HelperError::Unreachable);
        }
        s.lesson = false;
        Ok(())
    }
    async fn pap_rights(
        &self,
        rights: std::collections::BTreeMap<String, u8>,
    ) -> Result<(), HelperError> {
        self.check()?;
        self.st().pap_rights.push(rights);
        Ok(())
    }
    async fn pap_sites(
        &self,
        sites: std::collections::BTreeMap<String, u8>,
    ) -> Result<(), HelperError> {
        self.check()?;
        self.st().pap_sites.push(sites);
        Ok(())
    }
    async fn pap_config(&self, c: PapConfig) -> Result<(), HelperError> {
        self.check()?;
        let mut s = self.st();
        let lesson = c.lesson;
        s.pap_configs.push(c);
        s.pap_calls.push("config");
        if lesson && s.no_lessons {
            return Err(HelperError::Failed(super::pap::wire::NO_LESSON_HERE.into()));
        }
        s.lesson = lesson;
        Ok(())
    }
    async fn pap_invoke(&self, inv: PapInvoke) -> Result<PapInvokeOutcome, HelperError> {
        self.check()?;
        if self.st().lesson {
            return Err(HelperError::Failed(super::pap::wire::LESSON_REFUSES.into()));
        }
        let next = {
            let mut s = self.st();
            s.invokes.push(inv);
            s.invoke_answers.pop_front()
        };
        let Some((answer, effect)) = next else {
            return Ok(PapInvokeOutcome::Done {
                result_seq: 0,
                undo_token: None,
            });
        };
        if let Some(effect) = effect {
            effect();
        }
        answer
    }
    async fn pap_files(&self, q: PapFilesQuery) -> Result<PapFiles, HelperError> {
        self.check()?;
        let mut s = self.st();
        let answer = PapFiles {
            documents: s.documents.get(&q.node).cloned().unwrap_or_default(),
            shared: s.shared_documents.contains(&q.node),
            tokens: q
                .tokens
                .iter()
                .map(|t| s.file_tokens.get(t).cloned())
                .collect(),
        };
        s.files_asked.push(q);
        Ok(answer)
    }
    async fn pap_wait(
        &self,
        cond: &str,
        timeout: Duration,
    ) -> Result<pap_tree::WaitOutcome, HelperError> {
        self.check()?;
        let answer = {
            let mut s = self.st();
            s.waits.push((cond.to_string(), timeout));
            let bar = s.bars.last().cloned();
            s.wait_bars.push(bar);
            s.wait_answers.pop_front()
        };
        // Made (and any effect run) with the state unlocked.
        match answer {
            Some(answer) => answer(),
            None => Ok(pap_tree::WaitOutcome::True {
                after_ms: 0,
                idle: None,
            }),
        }
    }
    async fn pap_teach(&self, marks: Vec<Mark>) -> Result<(), HelperError> {
        self.check()?;
        let mut s = self.st();
        s.teaches.push(marks);
        s.teach_answers.pop_front().unwrap_or(Ok(()))
    }
}
