//! Named actions on the nodes the AT-SPI bridge read (Task 41, route C):
//! "press Save" lands on that very button through the app's own
//! accessibility actions, and the pointer stays where the student left it.
//!
//! - `press`, `expand` and `collapse` are `Action.DoAction` with the index
//!   of the action whose name maps to the verb (as the bridge mapped it),
//!   `set_value` is `EditableText.SetTextContents` (or `Value.CurrentValue`
//!   on a slider, spin button or dial) and `focus` is the `focus` action or
//!   `Component.GrabFocus`.
//! - These calls don't pass through the compositor, so the helper is their
//!   only gate. Before each one it waits for nobody: if the person used the
//!   mouse or keyboard since the action began it pauses (`invoke`); it asks
//!   again whether the screen is locked (the shell's guard); it needs the
//!   `act` right the session decided for the window's app, by the app its
//!   unit names, never what it calls itself ([`window_gate`], fail closed:
//!   no decision is no); it keeps to the compositor's rate (64 a second for
//!   each app); and it looks at the object as it is now, within the
//!   invoke's time: the same role and name, still enabled and showing, a
//!   toggle checked as it was judged, still inside the window it was read
//!   in, and an action of that kind, or nothing is done ([`CHANGED`]). A
//!   look that isn't answered in time does nothing and is never clicked.
//!   A field that is, or ever was, a password is never written.
//! - On a browser's page (Task 44a) it also needs the `act` right the
//!   session decided for the page's site (`BridgeBus::site_acts`; none is
//!   no), and the page must still be that site when it looks: its address
//!   is read again, and the node must still be inside it ([`CHANGED`]
//!   otherwise).
//! - An AT-SPI "yes" means the app took the request, not that it worked:
//!   the answer is `Done` with no seq known to show it.
//! - A call that wasn't answered in time may still happen: it is never
//!   done again by input, whatever its risk; send, delete and spend hand
//!   over. A call the app turned down, or a node that has no such action
//!   now (and no actions at all), did nothing: a press then falls back to
//!   input as before Task 41 (`invoke`), within the same rules, and send,
//!   delete and spend still never do.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use pap_tree::{Mirror, Node, Risk, Role, Site};
use pikko_agent::computer::HelperError;
use pikko_agent::computer::pap::{CANT_CHECK_TOP, CHANGED, COVERED, PapInvoke, PapInvokeOutcome};
use pikko_agent::computer::rules::{
    CANT_DO_THAT, SEE_ONLY_WORDS, SETTINGS_APP, SETTINGS_WORDS, path_to, standard_verb, window_app,
};
use serde_json::Value;

use super::bridge::{
    VERB_COLLAPSE, VERB_EXPAND, VERB_FOCUS, VERB_PRESS, VERB_SET_VALUE, action_index, atspi_text,
    element_role, is_checked, settable_value_role,
};
use super::desktop::{Desktop, identity};
use super::invoke::{
    BAD_PARAMS, BUSY, Decided, LATE_HAND_OVER, NO_ACT_SITE_WORDS, NO_ACT_WORDS, PASSWORD,
    TIMED_OUT, app_refusal, input_refusal,
};
use super::sources::{ACT, Sources};
use crate::pikko::atspi::{AtspiRead, CallMiss, NodeRef, is_secure, may_read_text};
use crate::pikko::windows::CompWindow;

/// What the app is asked to do.
#[derive(Clone, PartialEq)]
pub enum Call {
    Press,
    Focus,
    Expand,
    Collapse,
    /// The new text (never logged).
    SetText(String),
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Call::Press => f.write_str("Press"),
            Call::Focus => f.write_str("Focus"),
            Call::Expand => f.write_str("Expand"),
            Call::Collapse => f.write_str("Collapse"),
            Call::SetText(_) => f.write_str("SetText(..)"),
        }
    }
}

/// One action on one AT-SPI object, with what was judged of it.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeJob {
    pub node: NodeRef,
    /// The compositor window the node was read in.
    pub window: u32,
    /// The node's role and name in the tree that was judged.
    pub role: Role,
    pub name: String,
    /// It was checked (a toggle that was on) when judged.
    pub checked: bool,
    /// The AT-SPI window object the node was read inside.
    pub window_root: NodeRef,
    /// On a browser's page (Task 44a): the page's document object and its
    /// site as judged.
    pub page: Option<(NodeRef, String)>,
    pub call: Call,
    /// How long the app has to answer.
    pub wait: Duration,
    /// A press on a page may go without the hit test before it, when that
    /// can't be done: the person said yes knowing (`press_unchecked`).
    pub unchecked_ok: bool,
}

/// What came of a job on the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusDone {
    /// The app said yes.
    Done,
    /// The app said no, or the call failed: nothing happened.
    NotDone,
    /// The object has no actions at all now: nothing was asked.
    NoAction,
    /// The object isn't what was judged (another role, name or action).
    Changed,
    /// The object has gone.
    Gone,
    /// The field is (or was) a password: nothing was written.
    Secure,
    /// The value isn't a number the object takes.
    BadValue,
    /// It didn't answer in time: it may still happen.
    Late,
    /// The look before the call wasn't answered in time: nothing was asked.
    Unanswered,
    /// The person used the mouse or keyboard: nothing was asked.
    Paused,
    /// Something else is on top of the page's button where it would be
    /// pressed: nothing was asked.
    Covered,
    /// What is on top of the page's button couldn't be checked: nothing
    /// was asked.
    TopUnchecked,
}

/// What a look that wasn't answered in time answers.
pub const UNANSWERED: &str = "The app didn't answer, so I didn't do it.";

/// Does `job` with `r`: looks at the object as it is now, then makes the
/// one call (see the module docs), all within `job.wait`. `typing` says
/// whether the person used the mouse or keyboard since the action began:
/// asked again right before the call, after the look. Blocking: run it off
/// the async threads.
pub fn act<R: AtspiRead>(r: &mut R, job: &BridgeJob, typing: &dyn Fn() -> bool) -> BusDone {
    let began = Instant::now();
    let left = || job.wait.saturating_sub(began.elapsed());
    let now = match r.now(&job.node, job.wait) {
        Ok(n) => n,
        Err(CallMiss::Error) => return BusDone::Gone,
        Err(CallMiss::Timeout) => return BusDone::Unanswered,
    };
    let has = |s: &str| now.states.iter().any(|x| x == s);
    if element_role(&now, has("multi line")) != job.role || atspi_text(&now.name) != job.name {
        return BusDone::Changed;
    }
    // Still usable, on screen, and a toggle still the way it was judged.
    if !(has("sensitive") || has("enabled")) || !has("showing") {
        return BusDone::Changed;
    }
    if job.call == Call::Press && is_checked(&now) != job.checked {
        return BusDone::Changed;
    }
    // Still inside the window it was judged in, and the page.
    if job.node != job.window_root {
        match r.ancestors(&job.node, left()) {
            Ok(up)
                if up.contains(&job.window_root)
                    && job
                        .page
                        .as_ref()
                        .is_none_or(|(doc, _)| *doc == job.node || up.contains(doc)) => {}
            Ok(_) => return BusDone::Changed,
            Err(CallMiss::Error) => return BusDone::Gone,
            Err(CallMiss::Timeout) => return BusDone::Unanswered,
        }
    }
    // The page is still the site judged (it may have moved on).
    if let Some((doc, site)) = &job.page {
        match page_is_still(r, doc, site, left()) {
            Ok(true) => {}
            Ok(false) => return BusDone::Changed,
            Err(_) => return BusDone::Unanswered,
        }
    }
    // A press on a page lands only where the button is on top, at its
    // middle (Task 44f): never through something drawn over it.
    if job.call == Call::Press
        && let Some((doc, _)) = &job.page
    {
        match on_top(r, &job.node, doc, &left) {
            Ok(true) => {}
            Ok(false) => return BusDone::Covered,
            Err(_) if job.unchecked_ok => {}
            Err(_) => return BusDone::TopUnchecked,
        }
    }
    if left().is_zero() {
        return BusDone::Unanswered;
    }
    // Nothing lands over what the person did during the look.
    if typing() {
        return BusDone::Paused;
    }
    let index = |verb: u32| action_index(&now, verb).and_then(|i| i32::try_from(i).ok());
    let answer = match &job.call {
        Call::Press | Call::Expand | Call::Collapse => {
            let verb = match job.call {
                Call::Press => VERB_PRESS,
                Call::Expand => VERB_EXPAND,
                _ => VERB_COLLAPSE,
            };
            match index(verb) {
                Some(i) => r.do_action(&job.node, i, left()),
                None if now.actions.is_empty() && job.call == Call::Press => {
                    return BusDone::NoAction;
                }
                // The action it had is something else now (or a field's
                // Enter key).
                None => return BusDone::Changed,
            }
        }
        Call::Focus => match index(VERB_FOCUS) {
            Some(i) => r.do_action(&job.node, i, left()),
            None if now.editable_text || now.current_value.is_some() => {
                r.grab_focus(&job.node, left())
            }
            None => return BusDone::Changed,
        },
        Call::SetText(text) => {
            if is_secure(&now.role, &now.states) {
                return BusDone::Secure;
            }
            if now.editable_text && has("editable") {
                if job.page.is_some() {
                    set_page_text(r, job, text, &left)
                } else {
                    r.set_text(&job.node, text, left())
                }
            } else if settable_value_role(&now.role) && now.current_value.is_some() {
                match text.trim().parse::<f64>() {
                    Ok(v) if v.is_finite() => r.set_number(&job.node, v, left()),
                    _ => return BusDone::BadValue,
                }
            } else {
                return BusDone::Changed;
            }
        }
    };
    match answer {
        Ok(true) => BusDone::Done,
        Ok(false) | Err(CallMiss::Error) => BusDone::NotDone,
        Err(CallMiss::Timeout) => BusDone::Late,
    }
}

/// How often, and how far apart, a page's field is read back after its
/// text was set.
const READ_BACK_TRIES: u32 = 6;
const READ_BACK_GAP: Duration = Duration::from_millis(40);

/// Sets a page's field to `text`: the focus first (as a person's typing
/// would put it there), then the whole text, then the field read back until
/// it holds it. A browser may say yes to a whole new text and never pass it
/// on to its page (Firefox does): then what the field holds is taken out and
/// the text typed in at its start, as typing at the caret does, and read
/// back again. Only a field that holds the text is done.
fn set_page_text<R: AtspiRead>(
    r: &mut R,
    job: &BridgeJob,
    text: &str,
    left: &dyn Fn() -> Duration,
) -> Result<bool, CallMiss> {
    // Not every field takes the focus this way; the text may still go.
    let _ = r.grab_focus(&job.node, left());
    if !r.set_text(&job.node, text, left())? {
        return Ok(false);
    }
    let Some(held) = holds(r, job, text, left)? else {
        return Ok(false);
    };
    if held.as_deref() == Some(text) {
        return Ok(true);
    }
    let had = held.unwrap_or_default().chars().count();
    if had > 0 {
        let end = i32::try_from(had).map_err(|_| CallMiss::Error)?;
        if !r.delete_text(&job.node, 0, end, left())? {
            return Ok(false);
        }
    }
    if !r.insert_at(&job.node, 0, text, left())? {
        return Ok(false);
    }
    Ok(holds(r, job, text, left)?.is_some_and(|h| h.as_deref() == Some(text)))
}

/// Reads a page's field back until it holds `text` or the tries run out:
/// what it holds last (None inside: no text), or None when it may no longer
/// be read (it is secure now).
fn holds<R: AtspiRead>(
    r: &mut R,
    job: &BridgeJob,
    text: &str,
    left: &dyn Fn() -> Duration,
) -> Result<Option<Option<String>>, CallMiss> {
    let mut last = None;
    for i in 0..READ_BACK_TRIES {
        if i > 0 {
            if left() < READ_BACK_GAP {
                break;
            }
            std::thread::sleep(READ_BACK_GAP);
        }
        let now = r.now(&job.node, left())?;
        if !may_read_text(&now.role, &now.states) {
            return Ok(None);
        }
        last = r.text_now(&job.node, left())?;
        if last.as_deref() == Some(text) {
            break;
        }
    }
    Ok(Some(last))
}

/// Whether `node` is what a hit test inside page `doc` finds at its middle
/// (it, or something inside it: its text, its icon). Err when it can't be
/// told: no extents, or the hit test failed or wasn't answered.
fn on_top<R: AtspiRead>(
    r: &mut R,
    node: &NodeRef,
    doc: &NodeRef,
    left: &dyn Fn() -> Duration,
) -> Result<bool, CallMiss> {
    let b = r.extents(node, left())?.ok_or(CallMiss::Error)?;
    let x = (b.x + b.width / 2.0).floor() as i32;
    let y = (b.y + b.height / 2.0).floor() as i32;
    // Firefox answers with the document alone until it has the page's
    // boxes to hand, which the first ask of them starts (seen on 153 ESR):
    // asked again a few times, then it is a hit test that failed.
    for tries in (0..HIT_TRIES).rev() {
        let mut at = doc.clone();
        for _ in 0..64 {
            match r.at_point(&at, x, y, left())? {
                Some(next) if next != at => at = next,
                _ => break,
            }
        }
        if at == *node {
            return Ok(true);
        }
        if at != *doc {
            return Ok(r.ancestors(&at, left())?.contains(node));
        }
        if tries == 0 || left() <= HIT_PAUSE {
            break;
        }
        std::thread::sleep(HIT_PAUSE);
    }
    Err(CallMiss::Error)
}

/// How often a hit test that lands on the page itself is asked (Task 44f),
/// and the pause between.
const HIT_TRIES: u32 = 6;
const HIT_PAUSE: Duration = Duration::from_millis(100);

/// Whether page `doc` is still on `site` and still the tab shown (Task
/// 44a): its address and its states are read again, within `wait`. A page
/// gone, with no site now, or in a background tab is not. Err: it didn't
/// answer in time.
pub fn page_is_still<R: AtspiRead>(
    r: &mut R,
    doc: &NodeRef,
    site: &str,
    wait: Duration,
) -> Result<bool, CallMiss> {
    let began = std::time::Instant::now();
    let same = match r.doc_url(doc, wait) {
        Ok(url) => url
            .as_deref()
            .and_then(Site::from_url)
            .is_some_and(|s| s.as_str() == site),
        Err(CallMiss::Error) => false,
        Err(CallMiss::Timeout) => return Err(CallMiss::Timeout),
    };
    if !same {
        return Ok(false);
    }
    // Still the tab shown: a page left behind by a tab switch keeps its
    // address, but no longer shows.
    match r.now(doc, wait.saturating_sub(began.elapsed())) {
        Ok(now) => Ok(now.states.iter().any(|s| s == "showing")),
        Err(CallMiss::Error) => Ok(false),
        Err(CallMiss::Timeout) => Err(CallMiss::Timeout),
    }
}

/// Whether page `doc` is still at exactly `url` and still the tab shown
/// (Task 44c): as [`page_is_still`], by the whole address the browser's
/// document was placed by, not its site alone.
pub fn page_is_at<R: AtspiRead>(
    r: &mut R,
    doc: &NodeRef,
    url: &str,
    wait: Duration,
) -> Result<bool, CallMiss> {
    let began = std::time::Instant::now();
    match r.doc_url(doc, wait) {
        Ok(now) if now.as_deref() == Some(url) => {}
        Ok(_) | Err(CallMiss::Error) => return Ok(false),
        Err(CallMiss::Timeout) => return Err(CallMiss::Timeout),
    }
    match r.now(doc, wait.saturating_sub(began.elapsed())) {
        Ok(now) => Ok(now.states.iter().any(|s| s == "showing")),
        Err(CallMiss::Error) => Ok(false),
        Err(CallMiss::Timeout) => Err(CallMiss::Timeout),
    }
}

/// What a named action on a bridge node comes to before anything is done.
#[derive(Debug)]
pub struct BridgePlan {
    /// The node is on a browser's page: a press there is hit-tested first.
    pub on_page: bool,
    /// Plutos's reading of the verb's words on the node, and of what it
    /// marked on a page's node (`node_risk`).
    pub risk: Risk,
    /// A press: input may stand in for it when the app can't do it.
    pub press: bool,
    /// The node's name in the tree that was judged.
    pub name: String,
    /// The call, when the helper knows the node's object and window.
    pub job: Option<BridgeJob>,
}

fn refused(w: &str) -> PapInvokeOutcome {
    PapInvokeOutcome::Refused(w.into())
}

/// A planned action's answer when nothing is to be done.
type Answer = Box<PapInvokeOutcome>;

fn no(w: &str) -> Answer {
    Box::new(refused(w))
}

/// `params` of standard verb `verb`: none, or for `set_value` one `value`,
/// text or a number (sent as text).
fn text_param(verb: &str, params: &Value) -> Result<Option<String>, Answer> {
    let map = match params {
        Value::Null => return Ok(None),
        Value::Object(m) => m,
        _ => return Err(no(BAD_PARAMS)),
    };
    if verb != "set_value" {
        return if map.is_empty() {
            Ok(None)
        } else {
            Err(no(BAD_PARAMS))
        };
    }
    match (map.len(), map.get("value")) {
        (1, Some(Value::String(t))) => Ok(Some(t.clone())),
        (1, Some(Value::Number(n))) => Ok(Some(n.to_string())),
        _ => Err(no(BAD_PARAMS)),
    }
}

/// Plans `inv` on bridge node `id`, judged as `was` in `seen`.
pub fn plan(
    desktop: &Desktop,
    seen: &Mirror,
    id: u64,
    was: &Node,
    inv: &PapInvoke,
) -> Result<BridgePlan, Answer> {
    let verb = inv.action.as_str();
    // The bridge's nodes have no app verbs.
    let Some(index) = standard_verb(verb) else {
        return Err(no(CANT_DO_THAT));
    };
    // A password field is the student's, whatever it offers.
    if index == VERB_SET_VALUE && was.is_secure() {
        return Err(Box::new(PapInvokeOutcome::HandOver(PASSWORD.into())));
    }
    if !was.actions.contains(&index) {
        return Err(no(CANT_DO_THAT));
    }
    let path = path_to(seen, id);
    if window_app(&path) == Some(SETTINGS_APP) {
        return Err(no(SETTINGS_WORDS));
    }
    if path
        .iter()
        .any(|n| n.states.contains(pap_tree::States::SEE_ONLY))
    {
        return Err(no(SEE_ONLY_WORDS));
    }
    let text = text_param(verb, &inv.params)?;
    let call = match (index, text) {
        (VERB_PRESS, None) => Call::Press,
        (VERB_FOCUS, None) => Call::Focus,
        (VERB_EXPAND, None) => Call::Expand,
        (VERB_COLLAPSE, None) => Call::Collapse,
        (VERB_SET_VALUE, Some(t)) => Call::SetText(t),
        (VERB_SET_VALUE, None) => return Err(no(BAD_PARAMS)),
        _ => return Err(no(CANT_DO_THAT)),
    };
    let window = path.get(1).and_then(|w| desktop.window_of_node(w.id));
    let root = window.and_then(|w| desktop.bridge_root(w)).cloned();
    // The page it is on (Task 44a): the nearest node with a site. A page
    // whose object isn't known gives no job (input stands in, by its rules).
    let page = path.iter().rev().find(|n| n.site.is_some());
    let page_job = match page {
        Some(p) => desktop
            .atspi_object(p.id)
            .map(|doc| Some((doc, p.site.clone().unwrap_or_default()))),
        None => Some(None),
    };
    let job = desktop
        .atspi_object(id)
        .zip(window.zip(root))
        .zip(page_job)
        .map(|((node, (window, window_root)), page)| BridgeJob {
            node,
            window,
            role: was.role,
            name: was.name.clone(),
            checked: was.states.contains(pap_tree::States::CHECKED),
            window_root,
            page,
            call,
            wait: Duration::from_millis(u64::from(inv.timeout_ms)),
            unchecked_ok: inv.press_unchecked,
        });
    Ok(BridgePlan {
        on_page: page.is_some(),
        risk: pap_tree::node_risk(verb, "", &path),
        press: index == VERB_PRESS,
        name: was.name.clone(),
        job,
    })
}

/// Whether the helper's gate lets anything be done in a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// Yes, for this app (its identity, for the rate).
    Go(String),
    /// No, in these words.
    No(String),
    /// The window has gone.
    Gone,
}

/// The helper's own gate for an accessibility action in `window` (one of
/// `windows`, as the compositor lists them now), the only one these
/// actions pass, checked on the window itself (no hit test):
/// - the window must still be there, and not be Settings;
/// - the session must have decided rights (`decided`, Task 24), and they
///   must give the window's app `act`. The app is the one its unit (cgroup,
///   from the window's process) names; a window that calls itself something
///   else, or whose process is in no unit, is unproven and gets nothing
///   ([`app_refusal`]). No decision is no;
/// - any scene the compositor sent for the window (read or not) must have
///   `act` too;
/// - then the rules on the window's own tree (see-only parts,
///   [`input_refusal`]) for this window alone.
pub fn window_gate(
    windows: &[CompWindow],
    sources: &Sources,
    window: u32,
    decided: Option<&Decided>,
    scope_of: &dyn Fn(i32) -> Option<String>,
) -> Gate {
    let Some(w) = windows.iter().find(|w| w.id == window) else {
        return Gate::Gone;
    };
    if w.app_id == SETTINGS_APP {
        return Gate::No(SETTINGS_WORDS.into());
    }
    let Some(decided) = decided else {
        return Gate::No(NO_ACT_WORDS.into());
    };
    // The app itself, whatever is drawn where.
    if let Some(words) = app_refusal(w, Some(decided), scope_of) {
        return Gate::No(words.into());
    }
    let no_act = sources
        .iter()
        .any(|(_, s)| s.window_id == Some(u64::from(window)) && s.rights & ACT == 0);
    if no_act {
        return Gate::No(NO_ACT_WORDS.into());
    }
    // The rules that look at the window's own tree (see-only parts), for
    // this window alone.
    let centre = pikko_agent::computer::Point {
        x: w.rect.x + w.rect.width / 2.0,
        y: w.rect.y + w.rect.height / 2.0,
    };
    let on_screen = CompWindow {
        state: w.state & !crate::pikko::windows::STATE_MINIMISED,
        ..w.clone()
    };
    if let Some(words) = input_refusal(std::slice::from_ref(&on_screen), sources, Some(centre)) {
        return Gate::No(words.into());
    }
    Gate::Go(identity(w, scope_of).0)
}

/// The live side of a bridge action (a stand-in in the tests).
#[async_trait]
pub trait BridgeBus: Send + Sync {
    /// Why nothing may be done now: the screen is locked or shared, or a
    /// system prompt is open (the shell is asked again, now). None when it
    /// may.
    async fn locked(&self) -> Result<Option<String>, HelperError>;
    /// The helper's gate for `window` ([`window_gate`] on the windows,
    /// sources and decided rights now).
    async fn gate(&self, window: u32) -> Result<Gate, HelperError>;
    /// The helper's rate limit for the apps' accessibility actions.
    fn rate(&self) -> &BridgeRate;
    /// Whether the session decided `act` for `site` (Task 44a). None
    /// decided is no.
    fn site_acts(&self, site: &str) -> bool {
        let _ = site;
        false
    }
    /// Does `job` on the accessibility bus ([`act`]); the action began at
    /// `began` (for the person's input).
    async fn run(&self, job: BridgeJob, began: Instant) -> Result<BusDone, HelperError>;
    /// Whether the page the bridge read as `page` is still at exactly
    /// `url` and the tab shown ([`page_is_at`], read again now), before an
    /// invoke goes to the browser's document placed there (Task 44c). A bus
    /// that can't tell says no.
    async fn page_still(&self, page: &NodeRef, url: &str) -> Result<bool, HelperError> {
        let _ = (page, url);
        Ok(false)
    }
}

/// At most this many accessibility actions a second for one app (its
/// identity), the compositor's limit for invokes.
pub const BRIDGE_RATE: usize = 64;
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// The rate limit: each app's actions in the last second.
#[derive(Debug, Default)]
pub struct BridgeRate(Mutex<HashMap<String, VecDeque<Instant>>>);

impl BridgeRate {
    /// Takes one action for `app` at `now`: false when it has had
    /// [`BRIDGE_RATE`] in the second before.
    pub fn take(&self, app: &str, now: Instant) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, q| {
            while q
                .front()
                .is_some_and(|t| now.saturating_duration_since(*t) >= RATE_WINDOW)
            {
                q.pop_front();
            }
            !q.is_empty()
        });
        let q = all.entry(app.to_string()).or_default();
        if q.len() >= BRIDGE_RATE {
            return false;
        }
        q.push_back(now);
        true
    }
}

/// Runs a planned job through every gate (see the module docs). `risk` is
/// the higher of the helper's and what agentd judged. None: nothing
/// happened, and input may stand in as before.
pub async fn run(
    bus: &dyn BridgeBus,
    job: BridgeJob,
    risk: Risk,
    began: Instant,
) -> Result<Option<PapInvokeOutcome>, HelperError> {
    if let Some(w) = bus.locked().await? {
        return Ok(Some(PapInvokeOutcome::Refused(w)));
    }
    let app = match bus.gate(job.window).await? {
        Gate::Go(app) => app,
        Gate::No(w) => return Ok(Some(PapInvokeOutcome::Refused(w))),
        Gate::Gone => return Ok(Some(PapInvokeOutcome::Gone)),
    };
    // A page's site needs `act` too: never more than its browser, and
    // never without its own.
    if let Some((_, site)) = &job.page
        && !bus.site_acts(site)
    {
        return Ok(Some(refused(NO_ACT_SITE_WORDS)));
    }
    if !bus.rate().take(&app, Instant::now()) {
        return Ok(Some(refused(BUSY)));
    }
    Ok(match bus.run(job, began).await? {
        BusDone::Done => Some(PapInvokeOutcome::Done {
            result_seq: 0,
            undo_token: None,
        }),
        BusDone::Changed => Some(refused(CHANGED)),
        BusDone::Gone => Some(PapInvokeOutcome::Gone),
        BusDone::Secure => Some(PapInvokeOutcome::HandOver(PASSWORD.into())),
        BusDone::BadValue => Some(refused(BAD_PARAMS)),
        // Nothing was asked, and an app that doesn't answer isn't clicked.
        BusDone::Unanswered => Some(refused(UNANSWERED)),
        BusDone::Paused => Some(PapInvokeOutcome::Paused),
        // Never pressed through, nor by the mouse in its place.
        BusDone::Covered => Some(refused(COVERED)),
        BusDone::TopUnchecked => Some(refused(CANT_CHECK_TOP)),
        BusDone::Late if risk >= Risk::Send => {
            Some(PapInvokeOutcome::HandOver(LATE_HAND_OVER.into()))
        }
        // It may still happen: never again by input.
        BusDone::Late => Some(PapInvokeOutcome::Failed(TIMED_OUT.into())),
        BusDone::NotDone | BusDone::NoAction => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_allows_64_a_second_for_each_app() {
        let rate = BridgeRate::default();
        let t0 = Instant::now();
        for _ in 0..BRIDGE_RATE {
            assert!(rate.take(":1.5", t0));
        }
        assert!(!rate.take(":1.5", t0), "the 65th in a second waits");
        assert!(rate.take(":1.6", t0), "another app has its own");
        assert!(rate.take(":1.5", t0 + RATE_WINDOW), "a second later");
    }

    #[test]
    fn set_text_is_never_shown_in_debug() {
        let s = format!("{:?}", Call::SetText("hunter2".into()));
        assert!(!s.contains("hunter2"), "{s}");
    }
}
