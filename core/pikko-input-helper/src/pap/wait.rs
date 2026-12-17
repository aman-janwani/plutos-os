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
//!   `by_user`), never an invoke's, from when the wait began.
//! - Every applied frame, and every source that comes or goes, bumps one
//!   counter ([`applied`]); a waiter checks on each bump, and at the times
//!   its waiter names, and nowhere else.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use pap_tree::{Applied, Cond, Found, Mirror, Node, States, WaitOutcome, WaitView, Waiter};
pub use pap_tree::{CANT_WAIT, ref_id};
use pikko_agent::computer::HelperError;
use pikko_agent::computer::rules::path_to;
use tokio::sync::watch;

use super::bridge::WRAP_DEPTH;
use super::desktop::{Desktop, NodeOrigin, SourceRef, helpers_key, wraps_secure};
use super::sources::{NativeSource, SEE, SEE_TEXT, SHELL_KEY, SharedSources, Sources};

/// A window's key in the desktop tree: `window.<app id>`.
const WINDOW_KEY: &str = "window.";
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

/// One press by the student.
#[derive(Debug, Clone)]
struct Press {
    mark: u64,
    /// The provider's id of the node.
    own: u64,
    /// Its key as the desktop shows it, as it was then: the node may go
    /// with the press (a menu item).
    key: Option<String>,
}

/// A source's last presses by the student.
#[derive(Debug, Clone, Default)]
pub struct Presses(VecDeque<Press>);

impl Presses {
    /// The frame `a` was just applied to `m`: its presses by the student
    /// are kept (the newest [`KEEP_PRESSES`]).
    pub fn heard(&mut self, m: &Mirror, a: &Applied) {
        for &(own, by_user) in &a.activations {
            if !by_user {
                continue;
            }
            let key = m.node(own).and_then(|n| n.key.as_deref()).map(shown_key);
            self.0.push_back(Press {
                mark: PRESS_MARK.fetch_add(1, Ordering::Relaxed) + 1,
                own,
                key: key.flatten(),
            });
            while self.0.len() > KEEP_PRESSES {
                self.0.pop_front();
            }
        }
    }
}

/// A provider's key as the desktop tree shows it; None where it shows none.
fn shown_key(k: &str) -> Option<String> {
    let k = pap_tree::wire_text(k);
    (!helpers_key(&k)).then(|| k.to_string())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

/// Waits for `cond` (from [`prepare`]) for at most `timeout`, on the
/// sources as they change. Its outcome comes once.
pub async fn wait(
    desktop: &Mutex<Desktop>,
    native: &SharedSources,
    cond: Cond,
    timeout: Duration,
) -> WaitOutcome {
    let mut bumps = APPLIED.subscribe();
    // The clock tokio keeps (paused in tests), as std instants.
    let now = || tokio::time::Instant::now().into_std();
    let mut waiter = Waiter::new(cond, timeout, now());
    let mut mark = PRESS_MARK.load(Ordering::Relaxed);
    loop {
        // Seen: a bump from now on wakes it.
        let _ = bumps.borrow_and_update();
        let at = {
            // The desktop first, then the sources (the order every reader
            // takes).
            let d = lock(desktop);
            let s = lock(native);
            let view = LiveView {
                desktop: &d,
                sources: &s,
            };
            mark = view.feed_presses(&mut waiter, mark);
            let t = now();
            if let Some(out) = waiter.check_view(&view, t) {
                return out;
            }
            waiter.wake_at(t)
        };
        let at = tokio::time::Instant::from_std(at);
        tokio::select! {
            changed = bumps.changed() => {
                // The counter lives as long as the helper: never closed.
                if changed.is_err() {
                    tokio::time::sleep_until(at).await;
                }
            }
            () = tokio::time::sleep_until(at) => {}
        }
    }
}

/// The sources as a desktop read would show them, for a [`Waiter`].
pub struct LiveView<'a> {
    pub desktop: &'a Desktop,
    pub sources: &'a Sources,
}

/// A source whose tree may be read.
fn readable(s: &NativeSource) -> bool {
    !s.unread && s.rights & SEE != 0
}

impl LiveView<'_> {
    /// The student's presses since `mark`, given to `w`; the newest mark.
    fn feed_presses(&self, w: &mut Waiter, mark: u64) -> u64 {
        let mut newest = mark;
        for (&tag, s) in self.sources.iter().filter(|(_, s)| readable(s)) {
            let src = SourceRef {
                tag,
                serial: s.serial,
            };
            for p in s.presses.0.iter().filter(|p| p.mark > mark) {
                newest = newest.max(p.mark);
                w.pressed_where(|r| match ref_id(r) {
                    Some(id) => self.desktop.node_source(id) == Some((src.clone(), p.own)),
                    None => p.key.as_deref() == Some(r),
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
                Some(s) if shown(&s.mirror, own) => Located::One(src.tag, s, own),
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
            for own in keyed(&s.mirror, r) {
                if matches!(found, Located::One(..)) {
                    return Located::Many;
                }
                found = Located::One(tag, s, own);
            }
        }
        found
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
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![m.root_id()];
    while let Some(id) = stack.pop() {
        // A node reached twice (the tree has a cycle) is walked once.
        if !seen.insert(id) {
            continue;
        }
        let Some(n) = m.node(id) else { continue };
        if n.key.as_deref().and_then(shown_key).as_deref() == Some(key) {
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
