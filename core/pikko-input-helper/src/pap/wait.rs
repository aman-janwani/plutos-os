//! Wait-for in the helper (Task 28): agentd asks once ("node save
//! enabled", "settled 150") and the helper checks the apps' own trees on
//! every frame it applies, then answers once, when the condition is true or
//! its time is up. This takes the place of agentd looking again and again.
//!
//! - What is checked is what agentd could read: the trees the apps send
//!   (`sources`), named as the desktop tree names them. A `#<id>` is a
//!   desktop id from a tree the helper sent; a key is a provider's key as
//!   the desktop shows it (one only one node has, anywhere), or a window's
//!   `window.<app id>`, or a shell surface's `shell.<surface>`.
//! - It reads no more than a read would send: no node under a secure one,
//!   no value of a secure node, of a field around one, or of an app whose
//!   text may not be read, and nothing of a ring that isn't read.
//! - A node the accessibility bridge read sends no frames, so there is
//!   nothing to watch: a `#<id>` naming one (or a window the helper read
//!   whole) is refused before anything is done ([`prepare`]). A `settled`
//!   counts the apps' frames and busy signals only.
//! - `pressed` counts presses by a real input event (`Activated` with
//!   `by_user`, an app's trusted click), never an invoke's, from when the
//!   wait began. A real input event isn't proof it was the person: the
//!   helper's own injected pointer and keys are real events to the app too.
//!   So a session that can act must never take a `pressed` after its own
//!   input (a fallback) as the student's. A lesson (Task 33) never acts, so
//!   there every real event is the person's. It counts only when:
//!   - the pressed node is the one the ref names: the same app's same node
//!     (for a key, the one node with it when the press is heard, or, if it
//!     went with the press, the one node that had it at the last look), so
//!     another app can't end the wait by giving its node the same key;
//!   - the helper's input monitor heard the student's own mouse or
//!     keyboard within `WaitLimits::press_input_within` of it, or can't
//!     tell. A press it hasn't heard input for yet is held and checked
//!     again until that span is over (the key's event is often heard after
//!     the app's frame); input after the span never counts for it.
//! - What the helper knows besides the trees ends a wait early
//!   ([`WaitWatch`], looked at every `WaitLimits::watch_every` and again
//!   before any answer): Stop answers `Stopped`; Pause, or the student's
//!   mouse or keyboard during a wait that isn't for them, `Interrupted`; a
//!   locked or shared screen or a system prompt, the refusal a read gets,
//!   so no answer says anything about trees under them. Each look at it is
//!   bounded by the wait's own timeout: a shell that doesn't answer can't
//!   hold a wait open (it then times out).
//! - Apps the accessibility bridge reads send no frames: while a wait needs
//!   the whole screen settled, the helper looks at them every `settle_ms`
//!   ([`WaitWatch::glance`], the guess in `bridge::SettleGuess`, Task 29).
//! - Every applied frame, and every source that comes or goes, bumps one
//!   counter ([`applied`]); a waiter checks on each bump, and at the times
//!   its waiter names. A key is looked for again only in a source whose
//!   tree changed since the last check.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use pap_tree::{Applied, Cond, Found, Mirror, Node, States, WaitOutcome, WaitView, Waiter};
pub use pap_tree::{CANT_WAIT, ref_id};
use pikko_agent::computer::HelperError;
use pikko_agent::computer::rules::path_to;
use tokio::sync::watch;

use super::bridge::{Glance, SettleGuess, WRAP_DEPTH};
use super::desktop::{Desktop, NodeOrigin, SourceRef, WINDOW_KEY, helpers_key, wraps_secure};
use super::invoke::{Decided, lock};
use super::sources::{NativeSource, SEE, SEE_TEXT, SHELL_KEY, SharedSources, Sources};
pub use crate::pikko::config::WaitLimits;

/// How many of the student's presses a source keeps for waits.
const KEEP_PRESSES: usize = 32;

/// Bumped on every applied frame and every source that comes or goes.
static APPLIED: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::Sender::new(0));
/// Numbers the student's presses across every source, so a waiter takes
/// only those after it began.
static PRESS_MARK: AtomicU64 = AtomicU64::new(0);

/// A frame was applied, or a source came or went: waiters check again.
pub fn applied() {
    APPLIED.send_modify(|n| *n = n.wrapping_add(1));
}

/// Wakes on each [`applied`] (teaching marks follow their nodes, Task 32).
pub fn watch_applied() -> watch::Receiver<u64> {
    APPLIED.subscribe()
}

/// The clock tokio keeps (paused in tests), as a std instant.
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// What a wait knows besides the trees (the live helper's guard, bar and
/// input monitor; a stand-in in tests).
#[async_trait]
pub trait WaitWatch: Send + Sync {
    /// Why the wait that began at `since` ends now, if it does: `Stopped`
    /// or `Interrupted`, or the refusal a read gets now (a locked or
    /// shared screen, a system prompt). With `input_expected` (it waits for
    /// the student's own press) their mouse and keyboard don't end it.
    async fn ended(
        &self,
        since: Instant,
        input_expected: bool,
    ) -> Result<Option<WaitOutcome>, HelperError>;
    /// Whether the student used the mouse or keyboard from `from` to `to`;
    /// None when the monitor can't tell.
    fn input_between(&self, from: Instant, to: Instant) -> Option<bool>;
    /// A look at what the accessibility bridge reads, for its settle guess
    /// (Task 29); None when nothing on screen is read that way, or this
    /// watch can't look.
    async fn glance(&self) -> Option<Glance> {
        None
    }
    /// How far apart those looks are: `PapConfig::settle_ms` (F28).
    fn settle_ms(&self) -> u32 {
        pikko_agent::computer::pap::PapConfig::default().settle_ms
    }
    /// A wait for the student's own press begins (Task 29 fix round 1):
    /// from now only a key into the window of the node to press is
    /// expected, and only while [`WaitWatch::keys_expected`] says so.
    fn expect_press(&self) {}
    /// Whether keys go to compositor window `window` now (it has the
    /// focus); None when that can't be told.
    async fn keys_go_to(&self, window: u64) -> Option<bool> {
        let _ = window;
        None
    }
    /// Keys are expected now, or not.
    fn keys_expected(&self, on: bool) {
        let _ = on;
    }
    /// The wait for the press is over: only the keys within `within` of a
    /// press it believed (at `press`) stand as that press.
    fn press_over(&self, press: Option<Instant>, within: Duration) {
        let _ = (press, within);
    }
    /// This session is a lesson (ADR-0040): the person's mouse works for
    /// a press too, so the bar doesn't ask for the keyboard.
    fn lesson(&self) -> bool {
        false
    }
    /// Shows the student it is their turn: the bar's NeedsYou with
    /// `words` ([`your_turn_words`]).
    async fn your_turn(&self, words: &str) {
        let _ = words;
    }
    /// The rights a text-loop session decided (Task 24), by each app's real
    /// identity; None outside one (today's loop: every readable source).
    /// A wait reads and reports on only the apps decided with `see` and
    /// `see text`, and Plutos's own surfaces.
    fn decided(&self) -> Option<Decided> {
        None
    }
}

/// Watches nothing: nothing ends a wait early, and no press is doubted.
pub struct NoWatch;

#[async_trait]
impl WaitWatch for NoWatch {
    async fn ended(&self, _: Instant, _: bool) -> Result<Option<WaitOutcome>, HelperError> {
        Ok(None)
    }
    fn input_between(&self, _: Instant, _: Instant) -> Option<bool> {
        None
    }
}

/// One press by the student.
#[derive(Debug, Clone)]
struct Press {
    mark: u64,
    /// The provider's id of the node.
    own: u64,
    /// When it was heard.
    at: Instant,
}

/// A source's last presses by the student.
#[derive(Debug, Clone, Default)]
pub struct Presses(VecDeque<Press>);

impl Presses {
    /// The frame `a` was just applied: its presses by the student are kept
    /// (the newest [`KEEP_PRESSES`]).
    pub fn heard(&mut self, a: &Applied) {
        for &(own, by_user) in &a.activations {
            if !by_user {
                continue;
            }
            self.0.push_back(Press {
                mark: PRESS_MARK.fetch_add(1, Ordering::Relaxed) + 1,
                own,
                at: now(),
            });
            while self.0.len() > KEEP_PRESSES {
                self.0.pop_front();
            }
        }
    }
}

/// A provider's key as the desktop tree shows it; None where it shows none.
fn shown_key(k: &str) -> Option<&str> {
    let k = pap_tree::wire_text(k);
    (!helpers_key(k)).then_some(k)
}

/// `s` read as a condition the helper can watch: its grammar
/// (`pap_tree::parse`), and every `#<id>` an app's own node (or one gone).
/// Else refused in words, before anything is done.
pub fn prepare(desktop: &Desktop, s: &str) -> Result<Cond, HelperError> {
    let cond = pap_tree::parse(s).map_err(HelperError::Failed)?;
    let watched = cond.refs().into_iter().filter_map(ref_id).all(|id| {
        matches!(
            desktop.node_origin(id),
            NodeOrigin::Native(..) | NodeOrigin::Gone
        )
    });
    if !watched {
        return Err(HelperError::Failed(CANT_WAIT.into()));
    }
    Ok(cond)
}

/// A node of one source: its tag, its serial and the provider's id.
type Target = (u32, u64, u64);

/// Waits for `cond` (from [`prepare`]) for at most `timeout`, on the
/// sources as they change, watched by `watch`. Its outcome comes once.
pub async fn wait(
    desktop: &Mutex<Desktop>,
    native: &SharedSources,
    cond: Cond,
    timeout: Duration,
    watch: &dyn WaitWatch,
    limits: &WaitLimits,
) -> Result<WaitOutcome, HelperError> {
    let mut bumps = APPLIED.subscribe();
    let began = now();
    let mut mark = PRESS_MARK.load(Ordering::Relaxed);
    let deadline = tokio::time::Instant::from_std(began) + timeout;
    let input_expected = cond.waits_for_the_student();
    let pressed_keys: Vec<String> = cond
        .pressed_refs()
        .into_iter()
        .filter(|r| ref_id(r).is_none())
        .map(str::to_string)
        .collect();
    // Each node to press must be there now, one node of an app's own tree;
    // its window is where the student's keys are expected.
    let mut press_windows: Vec<u64> = Vec::new();
    let mut press_name: Option<String> = None;
    let mut decided = watch.decided();
    {
        let d = lock(desktop);
        let s = lock(native);
        let cache = RefCell::new(KeyCache::default());
        let view = LiveView {
            desktop: &d,
            sources: &s,
            cache: &cache,
            bridge: None,
            decided: decided.as_ref(),
        };
        for r in cond.pressed_refs() {
            let Located::One(_, src, own) = view.locate(r) else {
                return Err(HelperError::Failed(CANT_WAIT.into()));
            };
            match src.window_id {
                Some(w) => press_windows.push(w),
                // A shell surface, say: no window to send keys to.
                None => press_windows.push(u64::MAX),
            }
            if press_name.is_none() {
                press_name = src
                    .mirror
                    .node(own)
                    .map(|n| n.name.trim().to_string())
                    .filter(|n| !n.is_empty());
            }
        }
    }
    trace(began, "wait begins");
    // The student's press: expected from now (marks are read), then the
    // bar says it is their turn, so a press as soon as it shows counts.
    // Whether keys are expected: decided at the wait's start, and off for
    // good once the node's window loses the focus.
    let mut keys_on: Option<bool> = None;
    let mut press_wait = input_expected.then(|| PressWait {
        watch,
        within: limits.press_input_within,
        believed: None,
        done: false,
    });
    if let Some(pw) = &press_wait {
        pw.watch.expect_press();
        let words = your_turn_words(press_name.as_deref(), watch.lesson());
        let _ = bounded(deadline, limits.watch_every, watch.your_turn(&words)).await;
        keys_follow_focus(
            watch,
            &press_windows,
            &mut keys_on,
            deadline,
            limits.watch_every,
        )
        .await;
    }
    // The bridge's settle guess, for a wait on the whole screen settling.
    let mut guess = settles_anywhere(&cond).then(|| SettleGuess::new(watch.settle_ms()));
    let mut waiter = Waiter::new(cond, timeout, began);
    let mut held: Vec<Held> = Vec::new();
    let cache = RefCell::new(KeyCache::default());
    // Each pressed key's one node at the last look.
    let mut targets: HashMap<String, Target> = HashMap::new();
    let mut next_look = tokio::time::Instant::now() + limits.watch_every;
    let every = limits.watch_every;
    loop {
        if let Some(g) = guess.as_mut()
            && g.due(now())
        {
            // A look may be slow (the accessibility bus): the watch is
            // still looked at meanwhile, so Stop, Pause and input end the
            // wait at once.
            trace(began, "look begins");
            let glance = watch.glance();
            tokio::pin!(glance);
            let glance = loop {
                tokio::select! {
                    got = &mut glance => break Some(got),
                    () = tokio::time::sleep_until(deadline.min(next_look)) => {
                        if tokio::time::Instant::now() >= deadline {
                            break None;
                        }
                        if let Some(end) = look_at(watch, began, input_expected, deadline, every).await? {
                            return Ok(end);
                        }
                        next_look = tokio::time::Instant::now() + every;
                    }
                }
            };
            trace(began, "look ends");
            let Some(glance) = glance else {
                return Ok(WaitOutcome::TimedOut);
            };
            g.look(glance, now());
        }
        // Seen: a bump from now on wakes it.
        let _ = bumps.borrow_and_update();
        // The session's rights as they are now (an answer may come meanwhile).
        decided = watch.decided();
        let (out, at) = {
            // The desktop first, then the sources (the order every reader
            // takes).
            let d = lock(desktop);
            let s = lock(native);
            let view = LiveView {
                desktop: &d,
                sources: &s,
                cache: &cache,
                bridge: guess.as_ref(),
                decided: decided.as_ref(),
            };
            let doubt = Doubt {
                watch,
                began,
                within: limits.press_input_within,
            };
            let t = now();
            let believed =
                view.feed_presses(&mut waiter, &mut mark, &mut held, &targets, &doubt, t);
            if let (Some(at), Some(pw)) = (believed, press_wait.as_mut()) {
                pw.believed.get_or_insert(at);
            }
            for r in &pressed_keys {
                match view.locate(r) {
                    Located::One(tag, s, own) => {
                        targets.insert(r.clone(), (tag, s.serial, own));
                    }
                    Located::Many => {
                        targets.remove(r);
                    }
                    // Gone, maybe with the press: the last one stands.
                    Located::None => {}
                }
            }
            match waiter.check_view(&view, t) {
                Some(out) => (Some(out), t),
                None => (None, waiter.wake_at(t)),
            }
        };
        if let Some(out) = out {
            // The press's keys stand as the press; any other input heard
            // meanwhile (all of it, with no press) counts again, and ends
            // this wait as Interrupted below.
            if let Some(pw) = press_wait.as_mut() {
                pw.finish();
            }
            // Asked again first: a lock, a prompt or a Stop since the last
            // look comes before anything about the trees.
            let end = look_at(watch, began, input_expected, deadline, every).await?;
            trace(began, "wait answers");
            return Ok(end.unwrap_or(out));
        }
        let mut at = tokio::time::Instant::from_std(at).min(next_look);
        if let Some(n) = guess.as_ref().and_then(SettleGuess::next_at) {
            at = at.min(tokio::time::Instant::from_std(n));
        }
        tokio::select! {
            changed = bumps.changed() => {
                // The counter lives as long as the helper: never closed.
                if changed.is_err() {
                    tokio::time::sleep_until(at).await;
                }
            }
            () = tokio::time::sleep_until(at) => {}
        }
        if tokio::time::Instant::now() >= next_look {
            if let Some(end) = look_at(watch, began, input_expected, deadline, every).await? {
                return Ok(end);
            }
            if press_wait.is_some() {
                keys_follow_focus(watch, &press_windows, &mut keys_on, deadline, every).await;
            }
            next_look = tokio::time::Instant::now() + limits.watch_every;
        }
    }
}

/// What a look (`u`, a `PapScope::Settle` read) shows of the apps the
/// accessibility bridge reads, for the settle guess: None when none of its
/// nodes came from the bridge.
pub fn glance(
    desktop: &Desktop,
    u: &pikko_agent::computer::pap::PapUpdate,
    decided: Option<&Decided>,
) -> Option<Glance> {
    let mut m = Mirror::new();
    if !u.apply_to(&mut m) {
        return None;
    }
    // A session sees only the apps its rights let it (Task 24).
    if let Some(d) = decided {
        m = only_allowed(&m, d);
    }
    let mut any = false;
    let mut busy = false;
    for n in m.iter() {
        if matches!(desktop.node_origin(n.id), NodeOrigin::Bridge) {
            any = true;
            busy |= n.states.contains(States::BUSY);
        }
    }
    any.then(|| Glance {
        view: pikko_agent::computer::pap::SettleView::of(&m),
        busy,
    })
}

/// `f`, a look at the watch, never past the wait's `deadline` (one that
/// comes after it, as the answer at the deadline is checked, gets `every`):
/// None when it didn't answer by then, and the wait then times out.
async fn bounded<T>(
    deadline: tokio::time::Instant,
    every: Duration,
    f: impl Future<Output = T>,
) -> Option<T> {
    let now = tokio::time::Instant::now();
    let until = if deadline > now {
        deadline
    } else {
        now + every
    };
    tokio::time::timeout_at(until, f).await.ok()
}

/// One look at the watch, bounded by the wait's deadline: why the wait
/// ends now, if it does (a watch that doesn't answer in time: TimedOut).
async fn look_at(
    watch: &dyn WaitWatch,
    began: Instant,
    input_expected: bool,
    deadline: tokio::time::Instant,
    every: Duration,
) -> Result<Option<WaitOutcome>, HelperError> {
    let end = match bounded(deadline, every, watch.ended(began, input_expected)).await {
        Some(end) => end?,
        None => Some(WaitOutcome::TimedOut),
    };
    trace(began, &format!("ended() says {end:?}"));
    Ok(end)
}

/// Keys are expected only if a window of the nodes to press had the focus
/// when the wait began (`keys_on` None), and only until the focus is first
/// seen elsewhere: then never again in this wait, so an app that takes the
/// focus mid-wait gets no expected keys. When it can't be told, not.
async fn keys_follow_focus(
    watch: &dyn WaitWatch,
    windows: &[u64],
    keys_on: &mut Option<bool>,
    deadline: tokio::time::Instant,
    every: Duration,
) {
    if *keys_on == Some(false) {
        return;
    }
    let mut on = false;
    for w in windows.iter().filter(|w| **w != u64::MAX) {
        if bounded(deadline, every, watch.keys_go_to(*w))
            .await
            .flatten()
            == Some(true)
        {
            on = true;
            break;
        }
    }
    *keys_on = Some(on);
    watch.keys_expected(on);
}

/// The longest node name the bar shows (it is the app's text in the
/// shell's own bar).
const BAR_NAME_CHARS: usize = 60;

/// The bar's words while the student's press is waited for. The node's
/// name is the app's own text: it is shown quoted, with no quotes, control
/// or format characters, spaces run together, and at most
/// [`BAR_NAME_CHARS`] characters. The keyboard is said, as pointer input
/// pauses the session (its window can't be told).
pub fn your_turn_words(name: Option<&str>, lesson: bool) -> String {
    // In a lesson the mouse works too (ADR-0040); elsewhere only a key
    // into the press's window is excused.
    let how = if lesson { "" } else { " with the keyboard" };
    match name.map(bar_name).filter(|n| !n.is_empty()) {
        Some(n) => format!("Your turn: press \"{n}\"{how}."),
        None => format!("Your turn: press it{how}."),
    }
}

fn bar_name(name: &str) -> String {
    let quote = |c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '\u{2018}'
                ..='\u{201F}' | '\u{00AB}' | '\u{00BB}' | '\u{2039}' | '\u{203A}'
        )
    };
    // Unicode's format characters (Cf) that hide or reorder text.
    let format = |c: char| {
        matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
        )
    };
    let plain: String = name
        .chars()
        .filter(|c| !quote(*c) && !format(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= BAR_NAME_CHARS {
        return words;
    }
    let mut cut: String = words.chars().take(BAR_NAME_CHARS - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('\u{2026}');
    cut
}

/// A wait for the student's press under way: over once, with the press it
/// believed, when the wait ends however it ends.
struct PressWait<'a> {
    watch: &'a dyn WaitWatch,
    within: Duration,
    believed: Option<Instant>,
    done: bool,
}

impl PressWait<'_> {
    fn finish(&mut self) {
        if !std::mem::replace(&mut self.done, true) {
            self.watch.press_over(self.believed, self.within);
        }
    }
}

impl Drop for PressWait<'_> {
    fn drop(&mut self) {
        self.finish();
    }
}

/// In test-hooks builds, a line on stderr for the rig: `wait-trace`, the
/// wall clock in ms (shared with the latch's lines) and the ms since the
/// wait began.
fn trace(began: Instant, what: &str) {
    #[cfg(feature = "test-hooks")]
    eprintln!(
        "wait-trace {} (+{} ms): {what}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
        now().saturating_duration_since(began).as_millis()
    );
    #[cfg(not(feature = "test-hooks"))]
    let _ = (began, what);
}

/// Whether `c` waits for the whole screen to settle somewhere (a `settled`
/// with no window): then the bridge's apps count too.
fn settles_anywhere(c: &Cond) -> bool {
    match c {
        Cond::Settled { window: None, .. } => true,
        Cond::All(cs) | Cond::Any(cs) => cs.iter().any(settles_anywhere),
        _ => false,
    }
}

/// A press heard, not yet counted or dropped.
struct Held {
    target: Target,
    at: Instant,
}

/// What the input monitor says of a press.
enum Belief {
    Believed,
    Doubted,
    /// No input heard yet, and some may still be.
    Undecided,
}

/// Whether a press the app reports goes with the student's own input.
struct Doubt<'a> {
    watch: &'a dyn WaitWatch,
    began: Instant,
    within: Duration,
}

impl Doubt<'_> {
    /// Believed when the input monitor heard input within `within` of the
    /// press (from when the wait began at the earliest), or can't tell;
    /// doubted once that span is over with none.
    fn belief(&self, at: Instant, now: Instant) -> Belief {
        let from = at.checked_sub(self.within).unwrap_or(at).max(self.began);
        let to = at + self.within;
        match self.watch.input_between(from, to) {
            None | Some(true) => Belief::Believed,
            Some(false) if now >= to => Belief::Doubted,
            Some(false) => Belief::Undecided,
        }
    }
}

/// What a source's tree is: a key's nodes in it are looked for again only
/// when this changes.
type TreeStamp = (u64, u64, usize, u64);

fn stamp(s: &NativeSource) -> TreeStamp {
    (s.serial, s.mirror.seq(), s.mirror.len(), s.mirror.root_id())
}

/// Each key's nodes in each source, and whether a node is shown, as of
/// each source's tree when they were looked for.
#[derive(Default)]
struct KeyCache {
    keyed: HashMap<(String, u32), (TreeStamp, Vec<u64>)>,
    shown: HashMap<(u32, u64), (TreeStamp, bool)>,
}

/// The sources as a desktop read would show them, for a [`Waiter`].
struct LiveView<'a> {
    desktop: &'a Desktop,
    sources: &'a Sources,
    cache: &'a RefCell<KeyCache>,
    /// The bridge's settle guess, for the whole screen only.
    bridge: Option<&'a SettleGuess>,
    /// A text-loop session's decided rights (Task 24): only the sources
    /// they let it see are read.
    decided: Option<&'a Decided>,
}

/// A source whose tree may be read.
fn readable(s: &NativeSource) -> bool {
    !s.unread && s.rights & SEE != 0
}

/// Whether a session's decided rights (`decided`; None: no session) let a
/// wait read source `s`: Plutos's own surfaces always, an app's window
/// only when its app (the compositor's identity) was decided with `see`
/// and `see text`, as the session's reads show it.
pub fn allowed(decided: Option<&Decided>, s: &NativeSource) -> bool {
    let Some(d) = decided else {
        return true;
    };
    if s.shell_surface.is_some() {
        return true;
    }
    d.get(&s.app_id)
        .is_some_and(|r| u32::from(*r) & (SEE | SEE_TEXT) == SEE | SEE_TEXT)
}

/// `m` (a look) without the windows a session's decided rights don't let it
/// see: a window whose app isn't decided with `see` and `see text`, or is
/// unproven (Task 24), goes with everything under it.
fn only_allowed(m: &Mirror, decided: &Decided) -> Mirror {
    let root = m.root_id();
    let mut gone: HashSet<u64> = HashSet::new();
    if let Some(r) = m.root() {
        for w in r.children.iter().filter_map(|c| m.node(*c)) {
            if w.role != pap_tree::Role::Window {
                continue;
            }
            let app = w
                .key
                .as_deref()
                .and_then(|k| k.strip_prefix(WINDOW_KEY))
                .unwrap_or("");
            let ok = !w.states.contains(States::UNPROVEN)
                && decided
                    .get(app)
                    .is_some_and(|r| u32::from(*r) & (SEE | SEE_TEXT) == SEE | SEE_TEXT);
            if !ok {
                gone.insert(w.id);
            }
        }
    }
    let mut nodes: Vec<Node> = Vec::new();
    for n in m.iter() {
        if gone.contains(&n.id) {
            gone.extend(n.children.iter().copied());
            continue;
        }
        let mut n = n.clone();
        if n.id == root {
            n.children.retain(|c| !gone.contains(c));
        }
        nodes.push(n);
    }
    let focus = m.focus().filter(|f| !gone.contains(f));
    Mirror::from_tree(m.seq(), root, nodes, focus)
}

impl LiveView<'_> {
    /// A source this wait may read: readable, and allowed by the session's
    /// decided rights.
    fn readable(&self, s: &NativeSource) -> bool {
        readable(s) && allowed(self.decided, s)
    }

    /// The student's presses since `mark` join `held`; each one the input
    /// monitor believes is given to `w`, and each it doubts is dropped.
    /// Returns the newest mark. `targets` are the pressed keys' nodes at
    /// the last look.
    fn feed_presses(
        &self,
        w: &mut Waiter,
        mark: &mut u64,
        held: &mut Vec<Held>,
        targets: &HashMap<String, Target>,
        doubt: &Doubt,
        now: Instant,
    ) -> Option<Instant> {
        let from = *mark;
        for (&tag, s) in self.sources.iter().filter(|(_, s)| self.readable(s)) {
            for p in s.presses.0.iter().filter(|p| p.mark > from) {
                *mark = (*mark).max(p.mark);
                held.push(Held {
                    target: (tag, s.serial, p.own),
                    at: p.at,
                });
            }
        }
        let mut believed = None;
        held.retain(|p| match doubt.belief(p.at, now) {
            Belief::Believed => {
                if self.press(w, p.target, targets) {
                    believed.get_or_insert(p.at);
                }
                false
            }
            Belief::Doubted => false,
            Belief::Undecided => true,
        });
        believed
    }

    /// The press of `pressed` counts for each ref that names that node;
    /// whether one did.
    fn press(&self, w: &mut Waiter, pressed: Target, targets: &HashMap<String, Target>) -> bool {
        let (tag, serial, own) = pressed;
        let src = SourceRef { tag, serial };
        let hit = std::cell::Cell::new(false);
        w.pressed_where(|r| {
            let yes = match ref_id(r) {
                Some(id) => self.desktop.node_source(id) == Some((src.clone(), own)),
                None => match self.locate(r) {
                    Located::One(t, n, o) => (t, n.serial, o) == pressed,
                    Located::None => targets.get(r) == Some(&pressed),
                    Located::Many => false,
                },
            };
            hit.set(hit.get() || yes);
            yes
        });
        hit.get()
    }

    /// The readable sources a ref's window covers: every one for none, the
    /// windows of an app for `window.<app id>`, a shell surface for
    /// `shell.<surface>`, else the one holding the node it names.
    fn scope(&self, window: Option<&str>) -> Vec<(u32, &NativeSource)> {
        let all = self
            .sources
            .iter()
            .filter(|(_, s)| self.readable(s))
            .map(|(&t, s)| (t, s));
        let Some(r) = window else {
            return all.collect();
        };
        if let Some(app) = r.strip_prefix(WINDOW_KEY) {
            return all
                .filter(|(_, s)| s.window_id.is_some() && s.app_id == app)
                .collect();
        }
        if let Some(surface) = r.strip_prefix(SHELL_KEY) {
            return all
                .filter(|(_, s)| s.shell_surface.as_deref() == Some(surface))
                .collect();
        }
        match self.locate(r) {
            Located::One(tag, _, _) => all.filter(|(t, _)| *t == tag).collect(),
            _ => Vec::new(),
        }
    }

    /// Where the node `r` names is: its source and the provider's id.
    fn locate(&self, r: &str) -> Located<'_> {
        if let Some(id) = ref_id(r) {
            let NodeOrigin::Native(src, own) = self.desktop.node_origin(id) else {
                return Located::None;
            };
            return match self.sources.by_ref(&src).filter(|s| self.readable(s)) {
                Some(s) if self.shown(src.tag, s, own) => Located::One(src.tag, s, own),
                _ => Located::None,
            };
        }
        // A window or shell surface: its tree's root.
        if r.starts_with(WINDOW_KEY) || r.starts_with(SHELL_KEY) {
            let mut found = Located::None;
            for (tag, s) in self.scope(Some(r)) {
                let Some(root) = s.mirror.root() else {
                    continue;
                };
                if matches!(found, Located::One(..)) {
                    return Located::Many;
                }
                found = Located::One(tag, s, root.id);
            }
            return found;
        }
        let mut found = Located::None;
        for (&tag, s) in self.sources.iter().filter(|(_, s)| self.readable(s)) {
            for own in self.keyed(tag, s, r) {
                if matches!(found, Located::One(..)) {
                    return Located::Many;
                }
                found = Located::One(tag, s, own);
            }
        }
        found
    }

    /// The nodes of `s` whose key the desktop shows as `key`, never under a
    /// secure node; looked for again only when its tree changed.
    fn keyed(&self, tag: u32, s: &NativeSource, key: &str) -> Vec<u64> {
        let now = stamp(s);
        let k = (key.to_string(), tag);
        let mut cache = self.cache.borrow_mut();
        if let Some((was, ids)) = cache.keyed.get(&k)
            && *was == now
        {
            return ids.clone();
        }
        let ids = keyed(&s.mirror, key);
        cache.keyed.insert(k, (now, ids.clone()));
        ids
    }

    /// Whether node `own` of `s` is shown (see [`shown`]); looked at again
    /// only when its tree changed.
    fn shown(&self, tag: u32, s: &NativeSource, own: u64) -> bool {
        let now = stamp(s);
        let mut cache = self.cache.borrow_mut();
        if let Some((was, yes)) = cache.shown.get(&(tag, own))
            && *was == now
        {
            return *yes;
        }
        let yes = shown(&s.mirror, own);
        cache.shown.insert((tag, own), (now, yes));
        yes
    }
}

enum Located<'a> {
    None,
    One(u32, &'a NativeSource, u64),
    Many,
}

/// True when node `own` is in `m` and no node above it is secure (the
/// desktop sends nothing under a secure node).
fn shown(m: &Mirror, own: u64) -> bool {
    let path = path_to(m, own);
    match path.split_last() {
        Some((n, above)) => n.id == own && !above.iter().any(|a| a.is_secure()),
        None => false,
    }
}

/// The nodes of `m` whose key the desktop shows as `key`, never under a
/// secure node.
fn keyed(m: &Mirror, key: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![m.root_id()];
    while let Some(id) = stack.pop() {
        // A node reached twice (the tree has a cycle) is walked once.
        if !seen.insert(id) {
            continue;
        }
        let Some(n) = m.node(id) else { continue };
        if n.key.as_deref().and_then(shown_key) == Some(key) {
            out.push(id);
        }
        if !n.is_secure() {
            stack.extend(n.children.iter().copied());
        }
    }
    out
}

impl WaitView for LiveView<'_> {
    fn find(&self, r: &str) -> Found<'_> {
        match self.locate(r) {
            Located::None => Found::None,
            Located::Many => Found::Many,
            Located::One(_, s, own) => match s.mirror.node(own) {
                Some(node) => Found::One {
                    node,
                    text: s.rights & SEE_TEXT != 0
                        && self.desktop.sees_text(&s.app_id)
                        && !node.is_secure()
                        && !wraps_secure(&s.mirror, node, WRAP_DEPTH),
                },
                None => Found::None,
            },
        }
    }

    fn busy(&self, window: Option<&str>) -> bool {
        if window.is_none() && self.bridge.is_some_and(SettleGuess::busy) {
            return true;
        }
        self.scope(window).iter().any(|(_, s)| {
            s.mirror.busy()
                || s.mirror
                    .root()
                    .is_some_and(|n: &Node| n.states.contains(States::BUSY))
        })
    }

    fn frames(&self, window: Option<&str>) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (tag, s) in self.scope(window) {
            (tag, s.serial, s.mirror.seq()).hash(&mut h);
        }
        if window.is_none()
            && let Some(g) = self.bridge
        {
            g.changes().hash(&mut h);
        }
        h.finish()
    }

    /// The newest test-stamped idle frame of the apps this wait reads (the
    /// stage 4 benchmark). A helper built without test hooks ignores the
    /// stamp, whoever sent it (ADR-0038).
    fn idle_stamp(&self) -> Option<u64> {
        if !cfg!(feature = "test-hooks") {
            return None;
        }
        self.scope(None)
            .iter()
            .filter_map(|(_, s)| s.mirror.idle_stamp())
            .max()
    }
}
