//! What the text-first loop (Task 5) shows the model: a whole outline of
//! the desktop tree, then one turn per step with what the step did and the
//! outline lines that changed.
//!
//! - [`TextContext`] keeps the turns. A whole outline goes again every
//!   `fresh_outline_every` steps, and when focus moves to another window.
//! - [`turns_text`] is what a model reads: the goal, the steps before the
//!   last outline (as history), that outline, then each step after it.
//!   Screen text is fenced with `wrap_untrusted`.
//! - [`is_thin`] says when the tree can't show enough, so a picture goes
//!   too; [`hidden_elements`] are the parts of that picture to black out.
//! - [`node_to_element`] lets today's rules (`judge`) judge a node.

use std::collections::HashSet;

use pap_tree::{Mirror, Node, Refs, Role, Shape, States, outline_diff, role_name};

use crate::computer::action::{Element, ElementId, Rect};
use crate::guard::wrap_untrusted;

/// One turn of what the model is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// The whole tree, as `compact_outline` writes it.
    Outline(String),
    /// What one step did (the step log's words), and the outline lines
    /// that changed after it (empty: nothing the model sees changed).
    Step { did: String, diff: String },
}

/// The turns of one session.
#[derive(Debug, Clone)]
pub struct TextContext {
    turns: Vec<Turn>,
    /// Steps since the last whole outline.
    since_fresh: u32,
    every: u32,
}

impl TextContext {
    /// A context that sends a whole outline every `fresh_outline_every`
    /// steps (at least every step).
    pub fn new(fresh_outline_every: u32) -> TextContext {
        TextContext {
            turns: Vec::new(),
            since_fresh: 0,
            every: fresh_outline_every.max(1),
        }
    }

    /// Every turn so far, oldest first.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    /// A step's turn.
    pub fn push_step(&mut self, did: String, diff: String) {
        self.turns.push(Turn::Step { did, diff });
        self.since_fresh += 1;
    }

    /// True when the next turn must be a whole outline: none was sent yet,
    /// focus moved to another window, or this would be the
    /// `fresh_outline_every`th turn since the last one.
    pub fn needs_fresh(&self, focus_window_changed: bool) -> bool {
        self.turns.is_empty() || focus_window_changed || self.since_fresh + 1 >= self.every
    }

    /// A whole outline as the next turn. The turns before it stay: a model
    /// reads only what they did (see [`turns_text`]).
    pub fn reset(&mut self, outline: String) {
        self.turns.push(Turn::Outline(outline));
        self.since_fresh = 0;
    }
}

/// The text a model reads for `turns` (see the module docs):
///
/// ```text
/// Goal: …
///
/// Steps so far:
/// <the steps before the last outline, fenced>
///
/// Screen (outline):
/// <the last outline, fenced>
///
/// After step <n>:
/// <what the step did, and the lines that changed, fenced>
/// [Nothing changed.]
///
/// Choose the next action.
/// ```
///
/// Only Plutos's own words stand outside a fence (the headings, the step
/// number, "Nothing changed."). What a step did is the step log's text,
/// which holds node names and apps' own answers, so it is fenced with the
/// lines that changed.
pub fn turns_text(goal: &str, turns: &[Turn]) -> String {
    let last = turns
        .iter()
        .rposition(|t| matches!(t, Turn::Outline(_)))
        .unwrap_or(0);
    let history: Vec<String> = turns[..last]
        .iter()
        .filter_map(|t| match t {
            Turn::Step { did, .. } => Some(did.clone()),
            Turn::Outline(_) => None,
        })
        .enumerate()
        .map(|(i, d)| format!("{}. {}", i + 1, one_line(&d)))
        .collect();
    let steps = if history.is_empty() {
        "(none yet)".to_string()
    } else {
        // Step texts hold on-screen names, so they are data too.
        wrap_untrusted("step history", &history.join("\n"))
    };
    let mut out = format!("Goal: {goal}\n\nSteps so far:\n{steps}");
    let mut n = history.len();
    for t in &turns[last..] {
        match t {
            Turn::Outline(o) => {
                out.push_str("\n\nScreen (outline):\n");
                out.push_str(&wrap_untrusted("screen outline", o));
            }
            Turn::Step { did, diff } => {
                n += 1;
                out.push_str(&format!("\n\nAfter step {n}:\n"));
                let did = format!("Did: {}", one_line(did));
                if diff.trim().is_empty() {
                    out.push_str(&wrap_untrusted("step result", &did));
                    out.push_str("\nNothing changed.");
                } else {
                    let result = format!("{did}\nChanged:\n{diff}");
                    out.push_str(&wrap_untrusted("step result", &result));
                }
            }
        }
    }
    out.push_str("\n\nChoose the next action.");
    out
}

/// A step's words as one line of at most 200 characters.
fn one_line(s: &str) -> String {
    let line: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if line.chars().count() <= 200 {
        return line;
    }
    let cut: String = line.chars().take(199).collect();
    format!("{cut}…")
}

/// The window holding the focus (a child of the root); with no focus in a
/// window, the front window. None when the desktop has no window.
pub fn focused_window(m: &Mirror) -> Option<u64> {
    let root = m.root()?;
    let windows: HashSet<u64> = root.children.iter().copied().collect();
    if let Some(f) = m.focus() {
        let mut parent = std::collections::HashMap::with_capacity(m.len());
        for n in m.iter() {
            for c in &n.children {
                parent.insert(*c, n.id);
            }
        }
        let mut at = f;
        for _ in 0..=m.len() {
            if windows.contains(&at) {
                return Some(at);
            }
            match parent.get(&at) {
                Some(p) => at = *p,
                None => break,
            }
        }
    }
    root.children
        .iter()
        .copied()
        .find(|c| m.node(*c).is_some_and(|n| n.role == Role::Window))
}

/// What a settle compares between two reads (F28): the top-level windows
/// (ids, titles, whether hidden; a settle's look sends a window behind as
/// its id alone), where the focus is, and the focused window's own part of
/// the tree. A window opening, closing or retitled, and the focus moving,
/// are changes; a clock ticking in a window behind is not, and nor is
/// anything on the shell's own surfaces (the session-status bar, the
/// privacy indicator), which change because the session runs.
#[derive(Debug, Clone)]
pub struct SettleView {
    windows: Vec<(u64, String, bool)>,
    focus: Option<u64>,
    window: Option<u64>,
    part: Option<Mirror>,
}

impl SettleView {
    pub fn of(m: &Mirror) -> SettleView {
        let windows = m
            .root()
            .map(|r| {
                // Windows only: the shell's own surfaces and the protected
                // panes (role Pane) change because a session runs.
                r.children
                    .iter()
                    .filter_map(|c| m.node(*c))
                    .filter(|w| w.role == Role::Window)
                    .map(|w| (w.id, w.name.clone(), w.states.contains(States::HIDDEN)))
                    .collect()
            })
            .unwrap_or_default();
        let window = focused_window(m);
        let part = window.map(|w| {
            let nodes: Vec<Node> = subtree(m, w).into_iter().cloned().collect();
            let focus = m.focus().filter(|f| nodes.iter().any(|n| n.id == *f));
            let mut part = Mirror::from_tree(0, w, nodes, focus);
            part.set_actions(m.actions().to_vec());
            part
        });
        SettleView {
            windows,
            focus: m.focus(),
            window,
            part,
        }
    }

    /// True when the model would read `self` and `then` differently in
    /// the parts a settle watches.
    pub fn differs(&self, then: &SettleView) -> bool {
        if self.windows != then.windows || self.focus != then.focus || self.window != then.window {
            return true;
        }
        match (&self.part, &then.part) {
            (Some(a), Some(b)) => {
                let shape = Shape {
                    max_lines: Some(1),
                    max_children: None,
                    ..Shape::default()
                };
                !outline_diff(a, b, &Refs::new(b), &shape).is_empty()
            }
            (None, None) => false,
            _ => true,
        }
    }
}

/// The nodes under `top`, `top` first (each once, even in a bad tree).
fn subtree(m: &Mirror, top: u64) -> Vec<&Node> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![top];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(n) = m.node(id) {
            out.push(n);
            stack.extend(n.children.iter().rev());
        }
    }
    out
}

/// True when the tree can't show the focused window well enough, so a
/// picture goes too: the window isn't in the tree, it has fewer than
/// `min_nodes` nodes (itself aside) with a name or an action, it is hidden,
/// or its hidden and canvas nodes together cover more than half its area
/// (Task 34: a canvas is where pixels must still be read; overlapping ones
/// count once).
pub fn is_thin(m: &Mirror, focused_window: u64, min_nodes: u16) -> bool {
    thin(m, focused_window, min_nodes, true)
}

/// As [`is_thin`], with canvas nodes counted as tree: true when the window
/// is thin for any reason but its canvases. A step thin only because of
/// its canvases sends their pixels only with the pixels right (Task 34).
pub fn is_thin_without_canvas(m: &Mirror, focused_window: u64, min_nodes: u16) -> bool {
    thin(m, focused_window, min_nodes, false)
}

fn thin(m: &Mirror, focused_window: u64, min_nodes: u16, canvas: bool) -> bool {
    let Some(window) = m.node(focused_window) else {
        return true;
    };
    let nodes = subtree(m, focused_window);
    let named = nodes
        .iter()
        .skip(1)
        .filter(|n| !n.name.trim().is_empty() || !n.actions.is_empty())
        .count();
    if named < usize::from(min_nodes) {
        return true;
    }
    if window.states.contains(States::HIDDEN) {
        return true;
    }
    let Some(w) = window.bounds.filter(|b| b.w > 0 && b.h > 0) else {
        return false;
    };
    let area = i64::from(w.w) * i64::from(w.h);
    let (wx1, wy1) = (
        i64::from(w.x) + i64::from(w.w),
        i64::from(w.y) + i64::from(w.h),
    );
    let pixels: Vec<Area> = nodes
        .iter()
        .filter(|n| n.states.contains(States::HIDDEN) || (canvas && n.role == Role::Canvas))
        .filter_map(|n| {
            let b = n.bounds?;
            let a = Area {
                x0: i64::from(b.x.max(w.x)),
                y0: i64::from(b.y.max(w.y)),
                x1: (i64::from(b.x) + i64::from(b.w)).min(wx1),
                y1: (i64::from(b.y) + i64::from(b.h)).min(wy1),
            };
            (a.x1 > a.x0 && a.y1 > a.y0).then_some(a)
        })
        .collect();
    // So many that adding them up would take long: mostly pixels.
    if pixels.len() > MAX_PIXEL_AREAS {
        return true;
    }
    covered(&pixels) * 2 > area
}

/// More hidden or canvas parts than this in one window make it thin
/// without adding up their area.
const MAX_PIXEL_AREAS: usize = 512;

/// A rectangle, edges inclusive-exclusive, in screen points.
#[derive(Clone, Copy)]
struct Area {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

/// The area the rectangles cover together, each point once: strip by strip
/// between their left and right edges, the union of their spans down it.
fn covered(rects: &[Area]) -> i64 {
    let mut xs: Vec<i64> = rects.iter().flat_map(|r| [r.x0, r.x1]).collect();
    xs.sort_unstable();
    xs.dedup();
    let mut total = 0;
    let mut spans: Vec<(i64, i64)> = Vec::with_capacity(rects.len());
    for strip in xs.windows(2) {
        let (l, r) = (strip[0], strip[1]);
        spans.clear();
        spans.extend(
            rects
                .iter()
                .filter(|a| a.x0 <= l && a.x1 >= r)
                .map(|a| (a.y0, a.y1)),
        );
        spans.sort_unstable();
        let mut down = 0;
        let mut end = i64::MIN;
        for &(y0, y1) in &spans {
            if y0 > end {
                down += y1 - y0;
                end = y1;
            } else if y1 > end {
                down += y1 - end;
                end = y1;
            }
        }
        total += down * (r - l);
    }
    total
}

/// Node `n` of `window` as today's rules see an element. Its id is its ref
/// `#<id>`, which the helper's `perform` resolves to the node's centre
/// (Task 4, F1); its frame is its screen bounds.
pub fn node_to_element(n: &Node, window: &Node) -> Element {
    let secure = n.is_secure();
    let frame = n.bounds.map_or(
        Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        },
        |b| Rect {
            x: f64::from(b.x),
            y: f64::from(b.y),
            width: f64::from(b.w),
            height: f64::from(b.h),
        },
    );
    Element {
        id: ElementId(format!("#{}", n.id)),
        role: if secure {
            "AXSecureTextField".into()
        } else {
            role_name(n.role, n.role_raw.as_deref()).into()
        },
        name: n.name.clone(),
        frame,
        secure,
        enabled: n.states.contains(States::ENABLED),
        app_bundle: window
            .key
            .as_deref()
            .and_then(|k| k.strip_prefix("window."))
            .unwrap_or_default()
            .to_string(),
        // A hidden window's title never reaches agentd; its name is today's.
        window_title: if window.states.contains(States::HIDDEN) {
            String::new()
        } else {
            window.name.clone()
        },
        default_button: false,
        default_button_unknown: false,
    }
}

/// Every node of the tree (the root aside) as an element, for today's
/// rules; nodes without bounds are left out.
pub fn tree_elements(m: &Mirror) -> Vec<Element> {
    let Some(root) = m.root() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for w in root.children.iter().filter_map(|c| m.node(*c)) {
        for n in subtree(m, w.id) {
            if n.bounds.is_some() {
                out.push(node_to_element(n, w));
            }
        }
    }
    out
}

/// The canvases of every window whose app `may_capture` says no to, as
/// elements `redact` always hides: until each canvas is captured on its own
/// (Task 35), a picture of the screen shows a canvas only with its app's
/// pixels right. A window with no app id counts as no.
pub fn canvas_elements(m: &Mirror, may_capture: impl Fn(&str) -> bool) -> Vec<Element> {
    let Some(root) = m.root() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for w in root.children.iter().filter_map(|c| m.node(*c)) {
        if window_app_of(w).is_some_and(&may_capture) {
            continue;
        }
        for n in subtree(m, w.id) {
            if n.role == Role::Canvas && n.bounds.is_some() {
                let mut e = node_to_element(n, w);
                e.secure = true;
                out.push(e);
            }
        }
    }
    out
}

/// The app id of window node `w` (its `window.<app id>` key).
fn window_app_of(w: &Node) -> Option<&str> {
    w.key
        .as_deref()?
        .strip_prefix("window.")
        .filter(|a| !a.is_empty())
}

/// What a picture taken beside the tree blacks out, as elements `redact`
/// always hides: every node the helper hid (a never-show or unread window,
/// hidden whole), every password field, and Plutos's protected panes (a
/// pane under the root that isn't a shell surface). The helper's own
/// element list is hidden as well; this is the tree's word on top.
pub fn hidden_elements(m: &Mirror) -> Vec<Element> {
    let Some(root) = m.root() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for w in root.children.iter().filter_map(|c| m.node(*c)) {
        let protected =
            w.role == Role::Pane && !w.key.as_deref().is_some_and(|k| k.starts_with("shell."));
        for n in subtree(m, w.id) {
            let hide = protected || n.states.contains(States::HIDDEN) || n.is_secure();
            if hide && n.bounds.is_some() {
                let mut e = node_to_element(n, w);
                e.secure = true;
                out.push(e);
            }
        }
    }
    out
}
