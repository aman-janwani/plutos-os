//! The AT-SPI bridge (stage 1): each compositor window's AT-SPI tree as PAP
//! nodes, for apps without a PAP provider of their own.
//!
//! The bridge decides nothing about what may be seen on its own: it reads
//! through the same plan (`read_plan`) and walker (`walk::read_app`) as the
//! screenshot loop, so a window is hidden whole in exactly the cases
//! `elements::collect` hides it (never-show, unmatched, not read
//! completely). Only then does it turn what that read saw into nodes; it
//! asks the bus for nothing the walker didn't.
//!
//! Mapping:
//! - roles are AccessKit roles (`pap_role`); an unknown one is `Unknown`
//!   with the AT-SPI role name in `role_raw`;
//! - `accessible_id` is the key, the window-relative extents the bounds;
//! - states: `sensitive` (or `enabled`) is `ENABLED`, `busy` is `BUSY`, a
//!   password field or the `secure` state is `SECURE` with no value, and
//!   extents outside the window are `OFFSCREEN`. The bridge never sets
//!   `HIDDEN`: the desktop tree (Task 4) sets it on hidden-whole windows;
//! - actions: `click`, `press` and `activate` are `press` (1), `expand or
//!   contract` is `expand` (5) or, on an expanded node, `collapse` (6), and
//!   `focus` is `focus` (2); any other action is dropped. A field whose text
//!   can be set, and a slider, spin button or dial, also have `focus` and
//!   `set_value` (3), unless secure (Task 41).
//!
//! The output is capped (`Caps`), so agentd's mirror never refuses it: a
//! node that would pass a cap is left out with everything under it, and its
//! parent's `row_count` says how many children it really has, the way
//! `pap_schema::split_snapshot` marks a cut.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use pap_tree::{Action, Node, NodeValue, RectI, Role, States};
use pikko_agent::computer::pap::SettleView;
use pikko_agent::computer::{NeverShow, Rect};

use super::ids::{IdAlloc, SourceKey};
use crate::logic::window_id;
use crate::pikko::atspi::{AtspiRead, AtspiTree, NodeRef, Raw, is_secure};
use crate::pikko::atspi_roles::translate_role_with_states;
use crate::pikko::read_plan::{MAX_DEPTH, NODE_BUDGET, READ_TIME, plan, private};
use crate::pikko::windows::{CompWindow, to_listed};
use crate::walk::{
    AppCtx, Budget, ListedWindow, Tree, UNANSWERED_NAME, close, hide_unread_windows, read_app,
};

/// One look at what the bridge reads (Task 29): what the model would read
/// of it (the windows, the focus and the focused window, as agentd's
/// settle compared them) and whether a node there has `busy`.
#[derive(Debug, Clone)]
pub struct Glance {
    pub view: SettleView,
    pub busy: bool,
}

/// The settle guess for apps the bridge reads (Task 29). They send no
/// frames and no settle signal, so the helper looks at them every
/// `settle_ms` (`PapConfig`, F28) while a wait needs the screen settled. A
/// node with `busy` is busy, and a look that differs from the one before
/// is a change, which a wait counts as a frame: so `settled <ms>`, for any
/// `ms` of at least `settle_ms`, holds only after two equal looks
/// `settle_ms` apart with nothing busy.
#[derive(Debug, Clone)]
pub struct SettleGuess {
    every: Duration,
    /// The last look (None inside: nothing the bridge reads was there).
    last: Option<Option<Glance>>,
    changes: u64,
    next: Option<Instant>,
}

impl SettleGuess {
    pub fn new(settle_ms: u32) -> SettleGuess {
        SettleGuess {
            every: Duration::from_millis(u64::from(settle_ms.max(1))),
            last: None,
            changes: 0,
            next: None,
        }
    }

    /// Whether it is time to look (at once, for the first look).
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|n| now >= n)
    }

    /// When the next look is due; None before the first.
    pub fn next_at(&self) -> Option<Instant> {
        self.next
    }

    /// What a look at `now` saw.
    pub fn look(&mut self, g: Option<Glance>, now: Instant) {
        let changed = match (&self.last, &g) {
            (None, _) | (Some(None), None) => false,
            (Some(Some(a)), Some(b)) => a.busy != b.busy || b.view.differs(&a.view),
            (Some(_), _) => true,
        };
        if changed {
            self.changes += 1;
        }
        self.last = Some(g);
        self.next = Some(now + self.every);
    }

    /// How many looks differed from the one before.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Whether the last look saw a busy node.
    pub fn busy(&self) -> bool {
        matches!(&self.last, Some(Some(g)) if g.busy)
    }
}

/// The standard verbs' fixed indices (`pap-v1.proto`, `Activated.action`).
pub const VERB_PRESS: u32 = 1;
pub const VERB_FOCUS: u32 = 2;
pub const VERB_SET_VALUE: u32 = 3;
pub const VERB_EXPAND: u32 = 5;
pub const VERB_COLLAPSE: u32 = 6;

/// Left for the desktop tree's own nodes (the root, window nodes, protected
/// panes) when the bridge's output fills a response.
pub const RESERVED_NODES: usize = 1_024;
pub const RESERVED_STRINGS: usize = 1_024;
pub const RESERVED_STRING_BYTES: usize = 256 * 1024;

/// What a node costs the byte cap besides its strings, value and actions:
/// about what it costs agentd's mirror (`pap_tree`'s per-node overhead plus
/// its entry in its parent's children).
const NODE_COST: usize = 320 + 8;

/// Why a window is hidden whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hidden {
    /// A never-show app or title. Nothing of it was read.
    NeverShow,
    /// No accessibility app matches it (or the bus can't be reached).
    Unmatched,
    /// Its app didn't answer, it wasn't read completely, it can't be told
    /// apart from another window, or the response is full.
    Unread,
}

impl Hidden {
    /// The window node's name: `""` for never-show, else today's
    /// `UNANSWERED_NAME`. The title is never used.
    pub fn name(self) -> &'static str {
        match self {
            Hidden::NeverShow => "",
            Hidden::Unmatched | Hidden::Unread => UNANSWERED_NAME,
        }
    }
}

/// One window's answer.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeRead {
    /// The window's nodes, the window node first (role `Window`), then the
    /// rest breadth first. Bounds are window-relative.
    Read(Vec<Node>, u64),
    HiddenWhole {
        reason: Hidden,
    },
}

fn hidden(reason: Hidden) -> BridgeRead {
    BridgeRead::HiddenWhole { reason }
}

/// The bridge's output limits for one response (every window together),
/// below what agentd's mirror and string table accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    /// Nodes, every window together.
    pub nodes: usize,
    /// Nodes of one window.
    pub window_nodes: usize,
    /// Bytes, costed about as the mirror costs them.
    pub bytes: usize,
    /// Distinct strings (names, descriptions, keys, raw roles).
    pub strings: usize,
    /// Bytes of those strings.
    pub string_bytes: usize,
}

impl Caps {
    /// The limits for a desktop response, with room left for the desktop
    /// tree's own nodes and strings.
    pub fn desktop() -> Caps {
        Caps {
            nodes: pap_tree::MAX_NODES - RESERVED_NODES,
            window_nodes: NODE_BUDGET,
            bytes: pap_tree::MAX_TREE_BYTES / 2,
            strings: pap_schema::MAX_STRINGS - RESERVED_STRINGS,
            string_bytes: pap_schema::MAX_STRING_TABLE_BYTES - RESERVED_STRING_BYTES,
        }
    }
}

/// What one response has used of its caps, and the AT-SPI objects it holds
/// (each at most once, so no id is in it twice). The logs let a window that
/// ends up hidden give back what it took (`Mark`, `rollback`).
#[derive(Debug, Default)]
struct Used {
    nodes: usize,
    /// Action descriptors (native sources' app verbs).
    actions: usize,
    bytes: usize,
    strings: HashSet<String>,
    string_bytes: usize,
    seen: HashSet<NodeRef>,
    string_log: Vec<String>,
    seen_log: Vec<NodeRef>,
}

/// Where `Used` stood before a window was built.
#[derive(Debug, Clone, Copy)]
struct Mark {
    nodes: usize,
    bytes: usize,
    string_bytes: usize,
    strings: usize,
    seen: usize,
}

impl Used {
    fn mark(&self) -> Mark {
        Mark {
            nodes: self.nodes,
            bytes: self.bytes,
            string_bytes: self.string_bytes,
            strings: self.string_log.len(),
            seen: self.seen_log.len(),
        }
    }

    fn rollback(&mut self, m: Mark) {
        self.nodes = m.nodes;
        self.bytes = m.bytes;
        self.string_bytes = m.string_bytes;
        for s in self.string_log.drain(m.strings..) {
            self.strings.remove(&s);
        }
        for n in self.seen_log.drain(m.seen..) {
            self.seen.remove(&n);
        }
    }

    fn see(&mut self, n: &NodeRef) {
        if self.seen.insert(n.clone()) {
            self.seen_log.push(n.clone());
        }
    }
}

/// What one read needs besides the tree: the rules, the walker's budget
/// and the output caps, shared by every window of the read.
pub struct BridgeCtx<'a> {
    pub never_show: &'a NeverShow,
    pub screens: &'a [Rect],
    pub budget: Budget,
    pub caps: Caps,
    used: Used,
    /// The AT-SPI window object each read window was read from (Task 41:
    /// an action checks its node is still inside it).
    pub roots: HashMap<u32, NodeRef>,
}

impl<'a> BridgeCtx<'a> {
    pub fn new(never_show: &'a NeverShow, screens: &'a [Rect]) -> BridgeCtx<'a> {
        BridgeCtx {
            never_show,
            screens,
            budget: Budget {
                nodes_left: NODE_BUDGET,
                deadline: Some(Instant::now() + READ_TIME),
            },
            caps: Caps::desktop(),
            used: Used::default(),
            roots: HashMap::new(),
        }
    }

    pub fn with_caps(self, caps: Caps) -> BridgeCtx<'a> {
        BridgeCtx { caps, ..self }
    }

    /// Takes `n` into the response if it fits every cap, as the
    /// `window_nodes`-th node of its window.
    fn admit(&mut self, n: &Node, window_nodes: usize) -> bool {
        self.admit_costing(n, window_nodes, 0)
    }

    /// As `admit`, for a node that also costs `extra` bytes the bridge's
    /// nodes don't (a native node's relations and line starts).
    pub(super) fn admit_costing(&mut self, n: &Node, window_nodes: usize, extra: usize) -> bool {
        let caps = &self.caps;
        let used = &mut self.used;
        if used.nodes >= caps.nodes || window_nodes >= caps.window_nodes {
            return false;
        }
        let strs = [
            Some(n.name.as_str()),
            Some(n.description.as_str()),
            n.key.as_deref(),
            n.role_raw.as_deref(),
        ];
        let mut new: Vec<&str> = Vec::new();
        for s in strs.into_iter().flatten() {
            if !s.is_empty() && !used.strings.contains(s) && !new.contains(&s) {
                new.push(s);
            }
        }
        let new_bytes: usize = new.iter().map(|s| s.len()).sum();
        let value = match &n.value {
            Some(NodeValue::Text(t)) => t.len(),
            _ => 0,
        };
        let cost = NODE_COST
            + n.name.len()
            + n.description.len()
            + n.key.as_ref().map_or(0, String::len)
            + n.role_raw.as_ref().map_or(0, String::len)
            + value
            + 4 * n.actions.len()
            + extra;
        if cost > caps.bytes.saturating_sub(used.bytes)
            || new.len() > caps.strings.saturating_sub(used.strings.len())
            || new_bytes > caps.string_bytes.saturating_sub(used.string_bytes)
        {
            return false;
        }
        used.nodes += 1;
        used.bytes += cost;
        used.string_bytes += new_bytes;
        for s in new {
            used.strings.insert(s.to_string());
            used.string_log.push(s.to_string());
        }
        true
    }

    /// Takes an action descriptor into the response if it fits: at most
    /// `pap_tree::MAX_ACTIONS` in all, its label in the string caps, and its
    /// bytes (about as the mirror costs them) in the byte cap.
    pub(super) fn admit_action(&mut self, a: &Action) -> bool {
        let caps = &self.caps;
        let used = &mut self.used;
        if used.actions >= pap_tree::MAX_ACTIONS {
            return false;
        }
        let label = a.label.as_str();
        let new = !label.is_empty() && !used.strings.contains(label);
        let cost = 128
            + a.id.len()
            + label.len()
            + a.shortcut.as_ref().map_or(0, String::len)
            + a.params
                .iter()
                .map(|p| 64 + p.name.len() + p.choices.iter().map(|c| 24 + c.len()).sum::<usize>())
                .sum::<usize>();
        if cost > caps.bytes.saturating_sub(used.bytes)
            || (new
                && (used.strings.len() >= caps.strings
                    || label.len() > caps.string_bytes.saturating_sub(used.string_bytes)))
        {
            return false;
        }
        used.actions += 1;
        used.bytes += cost;
        if new {
            used.string_bytes += label.len();
            used.strings.insert(label.to_string());
            used.string_log.push(label.to_string());
        }
        true
    }
}

/// Reads `windows` (front to back) as PAP nodes, one answer for each
/// on-screen window in their order; minimised windows are left out. Pass
/// every on-screen window of an app: some rules need them all (two windows
/// the accessibility tree can't tell apart are both hidden).
/// `tree` is None when the accessibility bus can't be reached.
pub fn bridge_windows<R: AtspiRead>(
    mut tree: Option<&mut AtspiTree<R>>,
    windows: &[CompWindow],
    scope: &dyn Fn(i32) -> Option<String>,
    ids: &mut IdAlloc,
    cx: &mut BridgeCtx,
) -> Vec<(u32, BridgeRead)> {
    let plan = plan(tree.as_deref_mut(), windows, cx.never_show, scope, true);
    let mut answers: HashMap<u32, BridgeRead> = HashMap::new();
    for &w in &plan.private {
        answers.insert(w, hidden(Hidden::NeverShow));
    }
    for &w in &plan.unmatched {
        answers.insert(w, hidden(Hidden::Unmatched));
    }
    if let Some(tree) = tree {
        for ai in plan.app_order() {
            let theirs = plan.windows_of(ai);
            let Some(first) = theirs.first() else {
                continue;
            };
            let pid = plan.apps[ai].pid.unwrap_or(first.pid);
            match &plan.roots[ai] {
                Some(roots) => answers.extend(bridge_app(tree, roots, pid, &theirs, ids, cx)),
                None => answers.extend(theirs.iter().map(|w| (w.id, hidden(Hidden::Unread)))),
            }
        }
    }
    plan.on_screen
        .iter()
        .map(|w| {
            let a = answers.remove(&w.id).unwrap_or(hidden(Hidden::Unread));
            (w.id, a)
        })
        .collect()
}

/// Reads the on-screen windows of one app (front to back), whose top-level
/// children are `roots` and whose process is `pid` (as `collect` takes it:
/// the app's, else its first window's). The walker reads the app as the
/// screenshot loop does; a window it didn't account for completely is
/// hidden whole, and so is one whose accessibility window can't be told
/// apart from another's.
pub fn bridge_app<R: AtspiRead>(
    tree: &mut AtspiTree<R>,
    roots: &[NodeRef],
    pid: i32,
    windows: &[&CompWindow],
    ids: &mut IdAlloc,
    cx: &mut BridgeCtx,
) -> Vec<(u32, BridgeRead)> {
    let Some(first) = windows.first() else {
        return Vec::new();
    };
    let ctx = AppCtx {
        pid,
        bundle: &first.app_id,
        never_show: cx.never_show,
        screens: cx.screens,
        max_depth: MAX_DEPTH,
        list: true,
    };
    let read = read_app(tree, roots, &ctx, &mut cx.budget);
    let listed: Vec<ListedWindow> = windows.iter().map(|w| to_listed(w, "")).collect();
    let refs: Vec<&ListedWindow> = listed.iter().collect();
    let unread = hide_unread_windows(&refs, &read.surfaces, &[]);
    let is_unread = |w: &CompWindow| unread.iter().any(|e| e.id == window_id(w.pid, w.id));

    let found: Vec<Option<NodeRef>> = windows
        .iter()
        .map(|w| {
            if is_unread(w) {
                None
            } else {
                window_root(tree, roots, w)
            }
        })
        .collect();
    windows
        .iter()
        .zip(&found)
        .map(|(w, root)| {
            let shared = root
                .as_ref()
                .is_some_and(|r| found.iter().filter(|o| o.as_ref() == Some(r)).count() > 1);
            let answer = match root {
                Some(r) if !shared => {
                    let read = build(tree, r, w, ids, cx);
                    if matches!(read, BridgeRead::Read(..)) {
                        cx.roots.insert(w.id, r.clone());
                    }
                    read
                }
                _ => hidden(Hidden::Unread),
            };
            (w.id, answer)
        })
        .collect()
}

/// The one root of `roots` that is the accessibility window drawn as `win`:
/// a window or dialog whose screen frame is `win`'s within `FRAME_SLACK`.
/// When the compositor says which object `win` is (GTK tells it, Task 41),
/// that root and no other; else, if several fit, the one titled as `win`
/// is. None if there is none or more than one.
fn window_root<R: AtspiRead>(
    tree: &mut AtspiTree<R>,
    roots: &[NodeRef],
    win: &CompWindow,
) -> Option<NodeRef> {
    let fits_win = |tree: &mut AtspiTree<R>, r: &NodeRef| {
        tree.read(r).is_some_and(|(info, _)| {
            matches!(info.role.as_str(), "AXWindow" | "AXSheet")
                && info.frame.is_some_and(|f| close(&f, &win.rect))
        })
    };
    if let Some(own) = tree.window_ref(win.id).cloned() {
        return (roots.contains(&own) && fits_win(tree, &own)).then_some(own);
    }
    let mut fits: Vec<&NodeRef> = Vec::new();
    for r in roots {
        let Some((info, _)) = tree.read(r) else {
            continue;
        };
        let window = matches!(info.role.as_str(), "AXWindow" | "AXSheet");
        if window && info.frame.is_some_and(|f| close(&f, &win.rect)) {
            fits.push(r);
        }
    }
    if fits.len() > 1 {
        fits.retain(|r| tree.cached(r).is_some_and(|raw| raw.name == win.title));
    }
    match fits.as_slice() {
        [one] => Some((*one).clone()),
        _ => None,
    }
}

/// Turns what this read saw under `root` into nodes, breadth first, within
/// the caps. Children the walker didn't read (under something off screen),
/// children on another app's bus and objects this response already holds
/// are left out like cut ones. A window that ends up hidden gives back what
/// it took of the caps.
fn build<R: AtspiRead>(
    tree: &AtspiTree<R>,
    root: &NodeRef,
    win: &CompWindow,
    ids: &mut IdAlloc,
    cx: &mut BridgeCtx,
) -> BridgeRead {
    let mark = cx.used.mark();
    let read = build_nodes(tree, root, win, ids, cx);
    if matches!(read, BridgeRead::HiddenWhole { .. }) {
        cx.used.rollback(mark);
    }
    read
}

/// How many levels below a node a password field makes it secure.
pub(super) const WRAP_DEPTH: usize = 2;

/// Is any of `kids` on `bus`, or of theirs down to `depth` levels, secure
/// (as far as the cache has them)?
fn holds_secure<R: AtspiRead>(
    tree: &AtspiTree<R>,
    kids: &[NodeRef],
    bus: &str,
    depth: usize,
) -> bool {
    depth > 0
        && kids.iter().any(|k| {
            k.bus == bus
                && tree.cached(k).is_some_and(|c| {
                    is_secure(&c.role, &c.states) || holds_secure(tree, &c.children, bus, depth - 1)
                })
        })
}

fn build_nodes<R: AtspiRead>(
    tree: &AtspiTree<R>,
    root: &NodeRef,
    win: &CompWindow,
    ids: &mut IdAlloc,
    cx: &mut BridgeCtx,
) -> BridgeRead {
    let mut nodes: Vec<Node> = Vec::new();
    // Per node: how many children it has in the tree, and whether any of
    // them was left out.
    let mut kids_of: Vec<(usize, bool)> = Vec::new();
    let mut queue: VecDeque<(&NodeRef, Option<usize>)> = VecDeque::from([(root, None)]);
    let mut full = false;
    while let Some((n, parent)) = queue.pop_front() {
        let raw = tree.cached(n).filter(|_| !cx.used.seen.contains(n));
        let taken = match raw {
            None => None,
            Some(raw) => {
                let multi_line = raw.states.iter().any(|s| s == "multi line");
                // A window inside that the never-show list hides by title
                // hides this whole window.
                if translate_role_with_states(&raw.role, multi_line) == "AXWindow"
                    && private(
                        &CompWindow {
                            title: raw.name.clone(),
                            ..win.clone()
                        },
                        cx.never_show,
                    )
                {
                    return hidden(Hidden::NeverShow);
                }
                let mut node = to_node(raw, (win.rect.width, win.rect.height));
                // A field that holds a password field (a toolkit may wrap one
                // in an outer text field, one or two levels up) is secure
                // too: its text, if the reader got any, never leaves the
                // helper.
                if holds_secure(tree, &raw.children, &root.bus, WRAP_DEPTH) {
                    node.states.insert(States::SECURE);
                    node.value = None;
                    node.actions.retain(|a| *a != VERB_SET_VALUE);
                }
                if !full && cx.admit(&node, nodes.len()) {
                    Some((raw, node))
                } else {
                    full = true;
                    None
                }
            }
        };
        let Some((raw, mut node)) = taken else {
            match parent {
                Some(p) => kids_of[p].1 = true,
                // Not even the window node fits: the response is full.
                None => return hidden(Hidden::Unread),
            }
            continue;
        };
        cx.used.see(n);
        node.id = match parent {
            None => ids.id_for(SourceKey::Window { id: win.id }),
            Some(_) => ids.id_for(SourceKey::Atspi {
                bus: n.bus.clone(),
                path: n.path.clone(),
            }),
        };
        if let Some(p) = parent {
            nodes[p].children.push(node.id);
        }
        let at = nodes.len();
        nodes.push(node);
        // Only children on the window's own bus: the read never followed
        // the others (`AtspiTree::followed`), and an object of another app's
        // that this read did see for that app's own window isn't this one's.
        let (own, foreign): (Vec<&NodeRef>, Vec<&NodeRef>) =
            raw.children.iter().partition(|k| k.bus == root.bus);
        kids_of.push((raw.children.len(), !foreign.is_empty()));
        queue.extend(own.into_iter().map(|k| (k, Some(at))));
    }
    for (n, (count, cut)) in nodes.iter_mut().zip(kids_of) {
        if cut && n.row_count.is_none() {
            n.row_count = Some(u32::try_from(count).unwrap_or(u32::MAX));
        }
    }
    let window = nodes[0].id;
    BridgeRead::Read(nodes, window)
}

/// One AT-SPI object as a node (id 0, no children yet). `window` is the
/// window's size, for `OFFSCREEN`.
fn to_node(raw: &Raw, window: (f64, f64)) -> Node {
    let has = |s: &str| raw.states.iter().any(|x| x == s);
    let secure = is_secure(&raw.role, &raw.states);
    let role = pap_role(&raw.role, has("multi line"));
    let mut states = States::empty();
    for (on, bit) in [
        (has("sensitive") || has("enabled"), States::ENABLED),
        (has("focused"), States::FOCUSED),
        (has("selected"), States::SELECTED),
        (is_checked(raw), States::CHECKED),
        (has("expanded"), States::EXPANDED),
        (has("busy"), States::BUSY),
        (secure, States::SECURE),
        (has("required"), States::REQUIRED),
        (has("invalid entry"), States::INVALID),
        (
            raw.rel_extents.is_some_and(|r| outside(&r, window)),
            States::OFFSCREEN,
        ),
    ] {
        states.set(bit, on);
    }
    let value = if secure {
        None
    } else {
        raw.value
            .as_deref()
            .map(|t| NodeValue::Text(cut(t, pap_tree::MAX_VALUE_BYTES).to_string()))
            .or(raw.current_value.map(NodeValue::Number))
    };
    Node {
        key: raw
            .accessible_id
            .as_deref()
            .map(label)
            .filter(|k| !k.is_empty()),
        role,
        role_raw: (role == Role::Unknown && !raw.role.is_empty()).then(|| label(&raw.role)),
        name: label(&raw.name),
        description: label(&raw.description),
        value,
        states,
        bounds: raw.rel_extents.and_then(rect_i),
        actions: node_verbs(raw, states.contains(States::EXPANDED)),
        ..Node::default()
    }
}

/// A string as the string table will carry it: at most
/// `pap_schema::MAX_STRING_BYTES`, cut at a character boundary (the same
/// cut `plutos_risk` reads through, `pap_tree::wire_text`).
pub(crate) fn label(s: &str) -> String {
    pap_tree::wire_text(s).to_string()
}

/// `s` cut to at most `max` bytes at a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Wholly outside a `(width, height)` window at the origin.
fn outside(r: &Rect, (w, h): (f64, f64)) -> bool {
    let all = [r.x, r.y, r.width, r.height, w, h];
    all.iter().all(|v| v.is_finite())
        && !(r.x < w && r.x + r.width > 0.0 && r.y < h && r.y + r.height > 0.0)
}

/// Whole pixels; None if any number isn't finite.
pub(crate) fn rect_i(r: Rect) -> Option<RectI> {
    let all = [r.x, r.y, r.width, r.height];
    if !all.iter().all(|v| v.is_finite()) {
        return None;
    }
    // `as` saturates at the i32 range.
    Some(RectI {
        x: r.x.round() as i32,
        y: r.y.round() as i32,
        w: r.width.round().max(0.0) as i32,
        h: r.height.round().max(0.0) as i32,
    })
}

/// AT-SPI action names as standard verb indices, sorted, each once. Names
/// are compared without case (Qt says "Press").
pub fn verbs(actions: &[String], expanded: bool) -> Vec<u32> {
    let mut out: Vec<u32> = actions
        .iter()
        .filter_map(|a| match a.to_lowercase().as_str() {
            "click" | "press" | "activate" => Some(VERB_PRESS),
            "expand or contract" if expanded => Some(VERB_COLLAPSE),
            "expand or contract" => Some(VERB_EXPAND),
            "focus" => Some(VERB_FOCUS),
            _ => None,
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The standard verbs of one object (Task 41): those its AT-SPI actions
/// name ([`verbs`]), and `focus` and `set_value` for a field whose text can
/// be set (`EditableText`, `editable`, not secure) or a slider, spin button
/// or dial with a value. A secure field never offers `set_value`, and a
/// text field's `activate` (its Enter key) is not a press.
pub fn node_verbs(raw: &Raw, expanded: bool) -> Vec<u32> {
    let text = takes_text(raw);
    let actions: Vec<String> = offered(raw).map(|(_, a)| a.clone()).collect();
    let mut out = verbs(&actions, expanded);
    let secure = is_secure(&raw.role, &raw.states);
    let number = raw.current_value.is_some() && settable_value_role(&raw.role);
    if !secure && (text || number) {
        out.extend([VERB_FOCUS, VERB_SET_VALUE]);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The object takes typed text (`EditableText` and `editable`).
fn takes_text(raw: &Raw) -> bool {
    raw.editable_text && raw.states.iter().any(|s| s == "editable")
}

/// The object's AT-SPI actions a verb may use, with their indices: all but
/// a text field's "activate", which is its Enter key, not a press (a click
/// on the field must stay a click; it puts the caret there).
fn offered(raw: &Raw) -> impl Iterator<Item = (usize, &String)> {
    let text = takes_text(raw);
    raw.actions
        .iter()
        .enumerate()
        .filter(move |(_, a)| !(text && a.eq_ignore_ascii_case("activate")))
}

/// The index of the AT-SPI action that does standard verb `verb` on the
/// object as it is now (by [`node_verbs`]'s rules), if it offers one.
pub fn action_index(raw: &Raw, verb: u32) -> Option<usize> {
    let expanded = raw.states.iter().any(|s| s == "expanded");
    offered(raw)
        .find(|(_, a)| verbs(std::slice::from_ref(*a), expanded).contains(&verb))
        .map(|(i, _)| i)
}

/// Whether the object is checked (or a pressed toggle button), as the
/// bridge reads it.
pub fn is_checked(raw: &Raw) -> bool {
    let has = |s: &str| raw.states.iter().any(|x| x == s);
    has("checked") || (raw.role == "toggle button" && has("pressed"))
}

/// Roles whose `Value.CurrentValue` is a setting, not a reading.
pub fn settable_value_role(role: &str) -> bool {
    matches!(role, "slider" | "spin button" | "dial")
}

/// An AT-SPI role name (as libatspi names it) as an AccessKit role. A
/// `text` with the `multi line` state is a text area. Unlisted names are
/// `Unknown`.
pub fn pap_role(atspi_role: &str, multi_line: bool) -> Role {
    use Role::*;
    match atspi_role {
        "frame" | "window" | "input method window" => Window,
        "dialog" | "file chooser" | "color chooser" | "font chooser" | "option pane" => Dialog,
        "alert" => AlertDialog,
        "popup menu" | "menu" => Menu,
        "menu bar" => MenuBar,
        "menu item" | "tearoff menu item" => MenuItem,
        "check menu item" => MenuItemCheckBox,
        "radio menu item" => MenuItemRadio,
        "push button" | "button" | "toggle button" | "push button menu" => Button,
        "check box" => CheckBox,
        "switch" => Switch,
        "radio button" => RadioButton,
        "combo box" | "autocomplete" => ComboBox,
        "slider" | "dial" => Slider,
        "spin button" => SpinButton,
        "text" | "entry" | "editbar" if multi_line => MultilineTextInput,
        "text" | "entry" | "editbar" => TextInput,
        "password text" => PasswordInput,
        "date editor" => DateInput,
        "terminal" => Terminal,
        "label" | "static" | "accelerator label" => Label,
        "caption" => Caption,
        "link" => Link,
        "heading" => Heading,
        "paragraph" => Paragraph,
        "image" | "icon" | "desktop icon" | "image map" => Image,
        "page tab" => Tab,
        "page tab list" => TabList,
        "list" => List,
        "list box" => ListBox,
        "list item" => ListItem,
        "table" => Table,
        "tree" => Tree,
        "tree table" => TreeGrid,
        "tree item" => TreeItem,
        "table row" => Row,
        "table cell" => Cell,
        "table column header" | "column header" => ColumnHeader,
        "table row header" | "row header" => RowHeader,
        "document web" => RootWebArea,
        "document frame"
        | "document text"
        | "document spreadsheet"
        | "document presentation"
        | "document email" => Document,
        "panel" | "filler" | "section" | "html container" | "layered pane" | "root pane"
        | "glass pane" | "viewport" | "split pane" | "directory pane" | "redundant object"
        | "embedded" => GenericContainer,
        "grouping" => Group,
        "scroll pane" => ScrollView,
        "scroll bar" => ScrollBar,
        "separator" => Splitter,
        "tool bar" => Toolbar,
        "tool tip" => Tooltip,
        "status bar" | "info bar" => Status,
        "progress bar" => ProgressIndicator,
        "level bar" => Meter,
        "title bar" => TitleBar,
        "header" => Header,
        "footer" => Footer,
        "form" => Form,
        "landmark" => Region,
        "article" => Article,
        "block quote" => Blockquote,
        "comment" => Comment,
        "definition" | "description value" => Definition,
        "description list" => DescriptionList,
        "description term" => Term,
        "footnote" => DocFootnote,
        "content deletion" => ContentDeletion,
        "content insertion" => ContentInsertion,
        "mark" => Mark,
        "suggestion" => Suggestion,
        "log" => Log,
        "marquee" => Marquee,
        "math" => Math,
        "timer" => Timer,
        "notification" => Alert,
        "audio" => Audio,
        "video" => Video,
        "canvas" | "drawing area" => Canvas,
        "application" => Application,
        _ => Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn verbs_map_click_press_activate_expand_and_focus() {
        assert_eq!(verbs(&names(&["click"]), false), vec![VERB_PRESS]);
        assert_eq!(
            verbs(&names(&["press", "activate", "Click"]), false),
            vec![VERB_PRESS]
        );
        assert_eq!(
            verbs(&names(&["expand or contract"]), false),
            vec![VERB_EXPAND]
        );
        assert_eq!(
            verbs(&names(&["expand or contract"]), true),
            vec![VERB_COLLAPSE]
        );
        assert_eq!(
            verbs(&names(&["focus", "jump", "showmenu", "click"]), false),
            vec![VERB_PRESS, VERB_FOCUS]
        );
        assert!(verbs(&[], false).is_empty());
    }

    #[test]
    fn roles_are_accesskit_roles() {
        assert_eq!(pap_role("frame", false), Role::Window);
        assert_eq!(pap_role("button", false), Role::Button);
        assert_eq!(pap_role("push button", false), Role::Button);
        assert_eq!(pap_role("text", false), Role::TextInput);
        assert_eq!(pap_role("text", true), Role::MultilineTextInput);
        assert_eq!(pap_role("entry", true), Role::MultilineTextInput);
        assert_eq!(pap_role("password text", true), Role::PasswordInput);
        assert_eq!(pap_role("label", false), Role::Label);
        assert_eq!(pap_role("document web", false), Role::RootWebArea);
        assert_eq!(pap_role("frobnicator", false), Role::Unknown);
        assert_eq!(pap_role("", false), Role::Unknown);
    }

    #[test]
    fn rects_round_and_refuse_non_finite_numbers() {
        let r = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            rect_i(r(1.4, 1.6, 10.5, -3.0)),
            Some(RectI {
                x: 1,
                y: 2,
                w: 11,
                h: 0
            })
        );
        assert_eq!(rect_i(r(f64::NAN, 0.0, 1.0, 1.0)), None);
        assert!(outside(&r(500.0, 0.0, 10.0, 10.0), (480.0, 360.0)));
        assert!(outside(&r(-20.0, 0.0, 10.0, 10.0), (480.0, 360.0)));
        assert!(!outside(&r(470.0, 350.0, 20.0, 20.0), (480.0, 360.0)));
        assert!(!outside(&r(f64::NAN, 0.0, 10.0, 10.0), (480.0, 360.0)));
    }

    #[test]
    fn a_hidden_window_gives_back_what_it_took() {
        let never_show = NeverShow::default();
        let mut cx = BridgeCtx::new(&never_show, &[]);
        let node = |name: &str| Node {
            name: name.into(),
            ..Node::default()
        };
        let at = |p: &str| NodeRef {
            bus: ":1.1".into(),
            path: p.into(),
        };
        assert!(cx.admit(&node("kept"), 0));
        cx.used.see(&at("/kept"));
        let before = (cx.used.nodes, cx.used.bytes, cx.used.string_bytes);
        let mark = cx.used.mark();
        assert!(cx.admit(&node("dropped"), 1));
        assert!(cx.admit(&node("kept"), 2));
        cx.used.see(&at("/dropped"));
        cx.used.rollback(mark);
        assert_eq!((cx.used.nodes, cx.used.bytes, cx.used.string_bytes), before);
        assert!(cx.used.strings.contains("kept") && !cx.used.strings.contains("dropped"));
        assert!(cx.used.seen.contains(&at("/kept")) && !cx.used.seen.contains(&at("/dropped")));
    }

    #[test]
    fn cut_keeps_whole_characters() {
        assert_eq!(cut("héllo", 2), "h");
        assert_eq!(cut("héllo", 3), "hé");
        assert_eq!(cut("abc", 10), "abc");
    }
}
