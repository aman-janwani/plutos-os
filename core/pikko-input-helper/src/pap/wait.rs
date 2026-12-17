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
//! - `pressed` counts the student's own presses (`Activated` with
//!   `by_user`), never an invoke's, from when the wait began, and only
//!   when:
//!   - the pressed node is the one the ref names: the same app's same node
//!     (for a key, the one node with it when the press is heard, or, if it
//!     went with the press, the one node that had it at the last look), so
//!     another app can't end the wait by giving its node the same key;
//!   - the helper's input monitor saw the student's own mouse or keyboard
//!     shortly before it (`WaitLimits::press_input_within`), or can't tell.
//! - What the helper knows besides the trees ends a wait early
//!   ([`WaitWatch`], looked at every `WaitLimits::watch_every` and again
//!   before any answer): Stop answers `Stopped`; Pause, or the student's
//!   mouse or keyboard during a wait that isn't for them, `Interrupted`; a
//!   locked or shared screen or a system prompt, the refusal a read gets,
//!   so no answer says anything about trees under them.
//! - Every applied frame, and every source that comes or goes, bumps one
//!   counter ([`applied`]); a waiter checks on each bump, and at the times
//!   its waiter names. A key is looked for again only in a source whose
//!   tree changed since the last check.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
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

use super::bridge::WRAP_DEPTH;
use super::desktop::{Desktop, NodeOrigin, SourceRef, WINDOW_KEY, helpers_key, wraps_secure};
use super::invoke::lock;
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
    /// Whether the student used the mouse or keyboard since `t`; None when
    /// the monitor can't tell.
    fn input_since(&self, t: Instant) -> Option<bool>;
}

/// Watches nothing: nothing ends a wait early, and no press is doubted.
pub struct NoWatch;

#[async_trait]
impl WaitWatch for NoWatch {
    async fn ended(&self, _: Instant, _: bool) -> Result<Option<WaitOutcome>, HelperError> {
        Ok(None)
    }
    fn input_since(&self, _: Instant) -> Option<bool> {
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
    let input_expected = cond.waits_for_the_student();
    let pressed_keys: Vec<String> = cond
        .pressed_refs()
        .into_iter()
        .filter(|r| ref_id(r).is_none())
        .map(str::to_string)
        .collect();
    let mut waiter = Waiter::new(cond, timeout, began);
    let mut mark = PRESS_MARK.load(Ordering::Relaxed);
    let cache = RefCell::new(KeyCache::default());
    // Each pressed key's one node at the last look.
    let mut targets: HashMap<String, Target> = HashMap::new();
    let mut next_look = tokio::time::Instant::now() + limits.watch_every;
    loop {
        // Seen: a bump from now on wakes it.
        let _ = bumps.borrow_and_update();
        let (out, at) = {
            // The desktop first, then the sources (the order every reader
            // takes).
            let d = lock(desktop);
            let s = lock(native);
            let view = LiveView {
                desktop: &d,
                sources: &s,
                cache: &cache,
            };
            let doubt = Doubt {
                watch,
                began,
                within: limits.press_input_within,
            };
            mark = view.feed_presses(&mut waiter, mark, &targets, &doubt);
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
            let t = now();
            match waiter.check_view(&view, t) {
                Some(out) => (Some(out), t),
                None => (None, waiter.wake_at(t)),
            }
        };
        if let Some(out) = out {
            // Asked again first: a lock, a prompt or a Stop since the last
            // look comes before anything about the trees.
            return Ok(watch.ended(began, input_expected).await?.unwrap_or(out));
        }
        let at = tokio::time::Instant::from_std(at).min(next_look);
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
            if let Some(end) = watch.ended(began, input_expected).await? {
                return Ok(end);
            }
            next_look = tokio::time::Instant::now() + limits.watch_every;
        }
    }
}

/// Whether a press the app reports goes with the student's own input.
struct Doubt<'a> {
    watch: &'a dyn WaitWatch,
    began: Instant,
    within: Duration,
}

impl Doubt<'_> {
    /// False only when the input monitor says there was no input shortly
    /// before the press (since the wait began at the earliest).
    fn believed(&self, at: Instant) -> bool {
        let from = at.checked_sub(self.within).unwrap_or(at).max(self.began);
        self.watch.input_since(from) != Some(false)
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
}

/// A source whose tree may be read.
fn readable(s: &NativeSource) -> bool {
    !s.unread && s.rights & SEE != 0
}

impl LiveView<'_> {
    /// The student's believed presses since `mark`, given to `w`; the newest
    /// mark. `targets` are the pressed keys' nodes at the last look.
    fn feed_presses(
        &self,
        w: &mut Waiter,
        mark: u64,
        targets: &HashMap<String, Target>,
        doubt: &Doubt,
    ) -> u64 {
        let mut newest = mark;
        for (&tag, s) in self.sources.iter().filter(|(_, s)| readable(s)) {
            for p in s.presses.0.iter().filter(|p| p.mark > mark) {
                newest = newest.max(p.mark);
                if !doubt.believed(p.at) {
                    continue;
                }
                let pressed: Target = (tag, s.serial, p.own);
                let src = SourceRef {
                    tag,
                    serial: s.serial,
                };
                w.pressed_where(|r| match ref_id(r) {
                    Some(id) => self.desktop.node_source(id) == Some((src.clone(), p.own)),
                    None => match self.locate(r) {
                        Located::One(t, n, own) => (t, n.serial, own) == pressed,
                        Located::None => targets.get(r) == Some(&pressed),
                        Located::Many => false,
                    },
                });
            }
        }
        newest
    }

    /// The readable sources a ref's window covers: every one for none, the
    /// windows of an app for `window.<app id>`, a shell surface for
    /// `shell.<surface>`, else the one holding the node it names.
    fn scope(&self, window: Option<&str>) -> Vec<(u32, &NativeSource)> {
        let all = self
            .sources
            .iter()
            .filter(|(_, s)| readable(s))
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
            return match self.sources.by_ref(&src).filter(|s| readable(s)) {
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
        for (&tag, s) in self.sources.iter().filter(|(_, s)| readable(s)) {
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
        h.finish()
    }
}
