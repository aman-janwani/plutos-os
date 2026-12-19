//! Teaching marks pinned to nodes (Task 32), the pure part: where each mark
//! agentd sent (`PapTeach`) is to be drawn now, in the JSON the shell's
//! `TeachMarks` takes, and whether that changed since the last push.
//!
//! - A mark names desktop node ids from a tree the helper sent. Each node
//!   is found where it is now:
//!   - a node of an app's own tree: its bounds in its source now, placed in
//!     its window as the compositor has the window now, so a mark follows a
//!     move, a scroll or a resize;
//!   - a window node, or a window's canvas (Task 34): the window now;
//!   - a node the accessibility bridge read: where the newest tree the
//!     helper sent put it, moved with its window since (the bridge sends no
//!     frames, so the node itself moves with the next read).
//! - A mark isn't drawn while its node is gone (its id names nothing, or
//!   its source went), offscreen (wholly outside its window, or said so by
//!   its app), under a secure or hidden node, covered at its middle by
//!   another window, or over one of Plutos's protected rectangles; nor on
//!   the shell's own surfaces or the helper's own nodes (the root, a system
//!   prompt's stand-in, a protected pane). It is drawn again if its node
//!   comes back (an id is never reused, so it is the same node).
//! - Rights (Task 24): a mark is drawn only over an app the student lets
//!   agents see and teach. An app's own tree: its scene's rights, as the
//!   compositor says (`see` and `teach`). In a text-loop session, also the
//!   rights the session decided, by the app's real identity (`see` and
//!   `teach`), never over an unproven window. A window with no scene is
//!   marked only in a session that decided its app.
//! - Kinds: `arrow`, `highlight` and `note` at the node; `steps` one
//!   numbered mark per node (its place in the list, from 1); a canvas
//!   point an `arrow` at a 1 x 1 rectangle at that point of a canvas node
//!   (points from its top-left corner), and a `note` there too when it has
//!   words. A point outside the canvas, or on a node that isn't a canvas,
//!   isn't drawn.
//! - [`Pinned`] keeps the marks and what the shell was last sent: a frame
//!   gives a push only when what is to be drawn changed, so there is at
//!   most one push per frame, and none while nothing moved.
//! - `teach_anchor` (asking an app to put a node it left out back in its
//!   tree) needs a consumer request the compositor doesn't have yet, so a
//!   node that isn't in the tree is simply not drawn.

use std::sync::LazyLock;

use pap_tree::{RectI, Role, States};
use pikko_agent::computer::pap::Mark;
use pikko_agent::computer::pap::wire::{MAX_MARKS, has_words};
use pikko_agent::computer::rules::path_to;
use pikko_agent::computer::{Point, Rect};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::bridge::rect_i;
use super::desktop::{Desktop, NodeOrigin, identity};
use super::invoke::Decided;
use super::sources::{NativeSource, SEE, Sources, TEACH};
use crate::pikko::windows::CompWindow;

/// Bumped when something marks follow changed besides the apps' frames:
/// the compositor's window list (a window moved, came or went), or a tree
/// the helper sent (what the bridge read).
static MOVED: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::Sender::new(0));

/// Windows moved, or a new tree was sent: marks are placed again.
pub fn moved() {
    MOVED.send_modify(|n| *n = n.wrapping_add(1));
}

/// Wakes on each [`moved`].
pub fn watch_moved() -> watch::Receiver<u64> {
    MOVED.subscribe()
}

/// One mark as the shell draws it: an entry of `TeachMarks`, in screen
/// points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawn {
    /// `arrow`, `highlight`, `note` or `steps`.
    pub kind: &'static str,
    pub rect: RectI,
    /// A note's words; empty for the other kinds.
    pub text: String,
    /// A step's number (1 and up); 0 for the other kinds.
    pub n: u32,
}

impl Drawn {
    fn new(kind: &'static str, rect: RectI) -> Drawn {
        Drawn {
            kind,
            rect,
            text: String::new(),
            n: 0,
        }
    }
}

/// `TeachMarks`'s JSON for `drawn`: `{"marks":[{"kind","rect":{x,y,w,h},
/// "text","n"}]}` (desktop/shell-core's `teach::parse`). No marks clears.
pub fn marks_json(drawn: &[Drawn]) -> String {
    let marks: Vec<Value> = drawn
        .iter()
        .map(|d| {
            json!({
                "kind": d.kind,
                "rect": {"x": d.rect.x, "y": d.rect.y, "w": d.rect.w, "h": d.rect.h},
                "text": d.text,
                "n": d.n,
            })
        })
        .collect();
    json!({ "marks": marks }).to_string()
}

/// What marks are placed over: the helper's desktop (which node each id
/// is, and the trees it sent), the apps' own trees now, the compositor's
/// windows now, the rights a text-loop session decided (None outside one),
/// and the shell's protected rectangles.
pub struct Scene<'a> {
    pub desktop: &'a Desktop,
    pub sources: &'a Sources,
    pub windows: &'a [CompWindow],
    pub decided: Option<&'a Decided>,
    /// The app id a process's systemd or Snap scope names.
    pub scope_of: &'a dyn Fn(i32) -> Option<String>,
    pub protected: &'a [Rect],
}

/// Where one node is now.
struct Spot {
    /// What of it is inside its window.
    rect: RectI,
    /// Its own top-left corner, before it was cut to its window.
    origin: (i32, i32),
    /// The compositor window it is in.
    window: u32,
    canvas: bool,
}

/// The rights a session decided let `app` be seen and taught.
fn decided_allows(d: &Decided, app: &str) -> bool {
    d.get(app)
        .is_some_and(|r| u32::from(*r) & (SEE | TEACH) == SEE | TEACH)
}

/// A scene's rights let its tree be read and marks be drawn over it.
fn scene_allows(s: &NativeSource) -> bool {
    !s.unread && s.rights & SEE != 0 && s.may_teach()
}

/// `r` cut to `clip`; None when nothing of it is inside.
fn cut(r: RectI, clip: RectI) -> Option<RectI> {
    let (l, t) = (
        i64::from(r.x).max(i64::from(clip.x)),
        i64::from(r.y).max(i64::from(clip.y)),
    );
    let right = (i64::from(r.x) + i64::from(r.w)).min(i64::from(clip.x) + i64::from(clip.w));
    let bottom = (i64::from(r.y) + i64::from(r.h)).min(i64::from(clip.y) + i64::from(clip.h));
    if right <= l || bottom <= t {
        return None;
    }
    Some(RectI {
        x: i32::try_from(l).ok()?,
        y: i32::try_from(t).ok()?,
        w: i32::try_from(right - l).ok()?,
        h: i32::try_from(bottom - t).ok()?,
    })
}

/// `r` placed at `origin`'s offset.
fn moved_by(r: RectI, dx: i32, dy: i32) -> RectI {
    RectI {
        x: r.x.saturating_add(dx),
        y: r.y.saturating_add(dy),
        ..r
    }
}

fn middle(r: RectI) -> (f64, f64) {
    (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    )
}

/// Whether `r` and the protected rectangle `p` share any area.
fn touches(r: RectI, p: &Rect) -> bool {
    let (l, t) = (f64::from(r.x), f64::from(r.y));
    let (rr, b) = (l + f64::from(r.w), t + f64::from(r.h));
    l < p.x + p.width && p.x < rr && t < p.y + p.height && p.y < b
}

impl Scene<'_> {
    /// Compositor window `id`, if it is on screen (not minimised).
    fn window(&self, id: u32) -> Option<&CompWindow> {
        self.windows.iter().find(|w| w.id == id && !w.minimised())
    }

    /// The front window at `(x, y)`.
    fn front_at(&self, (x, y): (f64, f64)) -> Option<&CompWindow> {
        let mut list: Vec<&CompWindow> = self.windows.iter().filter(|w| !w.minimised()).collect();
        list.sort_by_key(|w| w.stacking);
        list.into_iter().find(|w| w.rect.contains(Point { x, y }))
    }

    /// Whether marks may be drawn over window `w` (see the module docs):
    /// its scenes' rights if it has any, and a session's decided rights by
    /// its app's real identity.
    fn window_allows(&self, w: &CompWindow) -> bool {
        let scenes: Vec<&NativeSource> = self
            .sources
            .iter()
            .map(|(_, s)| s)
            .filter(|s| s.window_id == Some(u64::from(w.id)))
            .collect();
        if !scenes.iter().all(|s| scene_allows(s)) {
            return false;
        }
        match self.decided {
            Some(d) => {
                let (app, unproven) = identity(w, self.scope_of);
                !unproven && decided_allows(d, &app)
            }
            // Outside a session only a scene's rights say so.
            None => !scenes.is_empty(),
        }
    }

    /// Whether what is drawn at `r` in window `window` is seen: that window
    /// is the front one at its middle, and it touches no protected
    /// rectangle.
    fn visible(&self, r: RectI, window: u32) -> bool {
        self.front_at(middle(r)).is_none_or(|w| w.id == window)
            && !self.protected.iter().any(|p| touches(r, p))
    }

    /// Where node `id` is now, if a mark may be drawn there.
    fn spot(&self, id: u64) -> Option<Spot> {
        let spot = match self.desktop.node_origin(id) {
            NodeOrigin::Native(src, own) => self.native(self.sources.by_ref(&src)?, own)?,
            NodeOrigin::Bridge => self.bridged(id)?,
            NodeOrigin::Helper => self.whole_window(id)?,
            NodeOrigin::Gone => return None,
        };
        self.visible(spot.rect, spot.window).then_some(spot)
    }

    /// Node `own` of an app's own tree `s`, placed in its window now.
    fn native(&self, s: &NativeSource, own: u64) -> Option<Spot> {
        if !scene_allows(s) {
            return None;
        }
        let w = self.window(u32::try_from(s.window_id?).ok()?)?;
        if let Some(d) = self.decided {
            let (_, unproven) = identity(w, self.scope_of);
            if unproven || !decided_allows(d, &s.app_id) {
                return None;
            }
        }
        let win = rect_i(w.rect)?;
        let path = path_to(&s.mirror, own);
        let (node, above) = path.split_last()?;
        // Nothing under a secure node is ever sent, so nothing there is
        // pointed at.
        if above.iter().any(|n| n.is_secure()) {
            return None;
        }
        if own == s.mirror.root_id() {
            return Some(Spot {
                rect: win,
                origin: (win.x, win.y),
                window: w.id,
                canvas: false,
            });
        }
        if node.states.contains(States::OFFSCREEN) {
            return None;
        }
        let at = moved_by(node.bounds?, win.x, win.y);
        Some(Spot {
            rect: cut(at, win)?,
            origin: (at.x, at.y),
            window: w.id,
            canvas: node.role == Role::Canvas,
        })
    }

    /// A node the bridge read: where the newest tree sent had it, moved
    /// with its window since.
    fn bridged(&self, id: u64) -> Option<Spot> {
        let m = self.desktop.sent_tree(id)?;
        let path = path_to(m, id);
        // The root, its window, then the node (at least).
        if path.len() < 3 || path.iter().any(|n| n.states.contains(States::HIDDEN)) {
            return None;
        }
        let (node, above) = path.split_last()?;
        if above.iter().any(|n| n.is_secure()) || node.states.contains(States::OFFSCREEN) {
            return None;
        }
        let (wid, canvas) = self.desktop.window_node(path[1].id)?;
        if canvas {
            return None;
        }
        let w = self.window(wid)?;
        if !self.window_allows(w) {
            return None;
        }
        let (then, now) = (path[1].bounds?, rect_i(w.rect)?);
        let at = moved_by(
            node.bounds?,
            now.x.saturating_sub(then.x),
            now.y.saturating_sub(then.y),
        );
        Some(Spot {
            rect: cut(at, now)?,
            origin: (at.x, at.y),
            window: wid,
            canvas: node.role == Role::Canvas,
        })
    }

    /// A window node, or a window's canvas: the window now.
    fn whole_window(&self, id: u64) -> Option<Spot> {
        let (wid, canvas) = self.desktop.window_node(id)?;
        // A window hidden whole is never pointed at.
        if self.desktop.sent_node(id)?.states.contains(States::HIDDEN) {
            return None;
        }
        let w = self.window(wid)?;
        if !self.window_allows(w) {
            return None;
        }
        let rect = rect_i(w.rect)?;
        Some(Spot {
            rect,
            origin: (rect.x, rect.y),
            window: wid,
            canvas,
        })
    }
}

/// `marks` as the shell is to draw them now (see the module docs), at most
/// [`MAX_MARKS`].
pub fn resolve(marks: &[Mark], scene: &Scene) -> Vec<Drawn> {
    let mut out = Vec::new();
    for m in marks {
        match m {
            Mark::Arrow { node } => {
                out.extend(scene.spot(*node).map(|s| Drawn::new("arrow", s.rect)));
            }
            Mark::Highlight { node } => {
                out.extend(scene.spot(*node).map(|s| Drawn::new("highlight", s.rect)));
            }
            Mark::Note { node, text } if has_words(text) => {
                out.extend(scene.spot(*node).map(|s| Drawn {
                    text: text.clone(),
                    ..Drawn::new("note", s.rect)
                }));
            }
            Mark::Note { .. } => {}
            Mark::Steps { nodes } => {
                for (i, node) in nodes.iter().enumerate() {
                    if let Some(s) = scene.spot(*node) {
                        out.push(Drawn {
                            n: u32::try_from(i + 1).unwrap_or(u32::MAX),
                            ..Drawn::new("steps", s.rect)
                        });
                    }
                }
            }
            Mark::CanvasPoint { node, x, y, text } => {
                let Some(s) = scene.spot(*node).filter(|s| s.canvas) else {
                    continue;
                };
                let at = RectI {
                    x: s.origin.0.saturating_add(*x),
                    y: s.origin.1.saturating_add(*y),
                    w: 1,
                    h: 1,
                };
                // Inside what is seen of the canvas, and seen itself.
                if cut(at, s.rect) != Some(at) || !scene.visible(at, s.window) {
                    continue;
                }
                out.push(Drawn::new("arrow", at));
                if let Some(t) = text.as_ref().filter(|t| has_words(t)) {
                    out.push(Drawn {
                        text: t.clone(),
                        ..Drawn::new("note", at)
                    });
                }
            }
        }
    }
    out.truncate(MAX_MARKS);
    out
}

/// The marks agentd sent and what the shell was last sent for them.
#[derive(Debug, Default)]
pub struct Pinned {
    marks: Vec<Mark>,
    /// None: nothing sent since the marks were set (the next frame sends).
    pushed: Option<Vec<Drawn>>,
}

impl Pinned {
    /// New marks from agentd: they replace the old ones, and the next frame
    /// sends whatever it finds (an empty list clears).
    pub fn set(&mut self, marks: Vec<Mark>) {
        self.marks = marks;
        self.pushed = None;
    }

    /// The marks go without a word to the shell, which took them away
    /// itself (its bar went).
    pub fn forget(&mut self) {
        self.marks.clear();
        self.pushed = Some(Vec::new());
    }

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// No marks, and the shell has been told: nothing to follow.
    pub fn idle(&self) -> bool {
        self.marks.is_empty() && self.pushed.as_ref().is_some_and(Vec::is_empty)
    }

    /// Whether `now` is other than what the shell was last sent.
    pub fn differs(&self, now: &[Drawn]) -> bool {
        self.pushed.as_deref() != Some(now)
    }

    /// What to send the shell for `now`, if it differs from the last push;
    /// it then counts as sent.
    pub fn next(&mut self, now: Vec<Drawn>) -> Option<Vec<Drawn>> {
        if !self.differs(&now) {
            return None;
        }
        self.pushed = Some(now.clone());
        Some(now)
    }

    /// The last push didn't reach the shell: the next frame sends again.
    pub fn unsent(&mut self) {
        self.pushed = None;
    }

    /// One frame: what to send the shell, if anything moved.
    pub fn frame(&mut self, scene: &Scene) -> Option<Vec<Drawn>> {
        let now = resolve(&self.marks, scene);
        self.next(now)
    }
}
