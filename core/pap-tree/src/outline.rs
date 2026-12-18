//! The outline lines the model reads.
//!
//! A line is `<change> <ref> <role> "<name>" <state words> = "<value>"`, for
//! example `~ [save] button "Save" enabled`:
//!
//! - an empty name is left out with its quotes; an unknown role reads
//!   `generic "<raw role>"`;
//! - `enabled` is shown only when it changes; `disabled` (on controls),
//!   `focused`, `selected`, `checked`, `expanded`, `busy`, `required`,
//!   `invalid` and `hidden` whenever set;
//! - the value is shown as `= "<first 80 characters>"` (numbers bare), never
//!   for a secure node;
//! - a list, grid or table sent viewport-only adds `<n> rows` (and, in the
//!   compact outline, `, <m> shown`).
//!
//! Both outlines have a budget from [`Shape`] (`max_lines`, default 400;
//! `max_children`, default 40), so a 2,000-item list can't flood the model.
//! What is left out is counted on an elision line that starts with `…`,
//! never like a node line.
//!
//! Names, values and raw roles are app text. Each goes through `one_line`
//! (control characters and line separators become spaces), is cut at 80
//! characters with a `…` mark, and has `"` and `\` escaped, so no app text
//! can end its quotes or start a line of its own. Keys are used as refs only
//! when they are short and plain (see [`Refs`]).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::mirror::Mirror;
use crate::node::{Node, NodeValue, Role, States};
use crate::roles::{is_control, role_name};

/// App text is cut at this many characters.
const TEXT_CAP: usize = 80;
/// A raw role string is cut at this many characters.
const RAW_ROLE_CAP: usize = 40;
/// A key longer than this is not used as a ref.
const MAX_REF_KEY: usize = 64;

/// How a node changed, for its outline line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Added,
    Changed,
    Removed,
}

impl Change {
    fn mark(self) -> char {
        match self {
            Change::Added => '+',
            Change::Changed => '~',
            Change::Removed => '-',
        }
    }
}

/// The compact outline's line budget when the config sets none (the
/// default of `[pap]`'s setting; 0.4.0's outline stopped at 400 entries).
pub const DEFAULT_MAX_LINES: u32 = 400;
/// How many children of one parent the outline shows when the config sets
/// no other number.
pub const DEFAULT_MAX_CHILDREN: u32 = 40;

/// What part of the tree an outline shows. Also the wire type of
/// `PapRead.shape` (Task 4, F29); roles are JSON names ("GenericContainer").
/// A field left out of the JSON takes its default; `null` for `max_lines`
/// or `max_children` means no cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shape {
    /// Show nodes at most this many printed levels below the root.
    pub depth: Option<u16>,
    /// Nodes of these roles get no line; their children move up a level.
    #[serde(with = "crate::roles::json_names")]
    pub skip_roles: Vec<Role>,
    /// Leave out offscreen nodes and everything under them.
    pub viewport_only: bool,
    /// At most this many lines, then `… <n> more not shown`. Default
    /// [`DEFAULT_MAX_LINES`]; agentd sets it from its config.
    pub max_lines: Option<u32>,
    /// At most this many children of one parent, then `… <n> more rows in
    /// [#id]`. Default [`DEFAULT_MAX_CHILDREN`]; agentd sets it from its
    /// config.
    pub max_children: Option<u32>,
}

impl Default for Shape {
    fn default() -> Self {
        Shape {
            depth: None,
            skip_roles: Vec::new(),
            viewport_only: false,
            max_lines: Some(DEFAULT_MAX_LINES),
            max_children: Some(DEFAULT_MAX_CHILDREN),
        }
    }
}

fn cap(n: Option<u32>) -> usize {
    n.map_or(usize::MAX, |n| n as usize)
}

/// One node's line. With [`Change::Changed`] it names `enabled` when the
/// node is an enabled control, as the line for a control that just became
/// enabled; [`outline_diff`] names it only when it did change. A removed
/// node's line has no state words and no value.
pub fn outline_line(change: Change, n: &Node, refname: &str) -> String {
    let show_enabled = change == Change::Changed && shows_enabled(n);
    let mut out = String::new();
    out.push(change.mark());
    out.push(' ');
    write_line(
        &mut out,
        n,
        refname,
        change != Change::Removed,
        show_enabled,
    );
    out
}

/// The outline lines for what changed from `before` to `after`, in reading
/// order: added and changed nodes, then the top of each removed subtree.
///
/// - A node is changed when anything its line shows changed, its ref
///   included (`[save]` becoming `[#5]` when a second "save" appears).
/// - Refs come from `refs` (built for `after`). A removed node keeps the
///   ref it had before unless that key now names another node; then it is
///   `[#id]`.
/// - The window holding the focus (the root's child) comes first: its added,
///   changed and removed lines, then the rest's.
/// - `shape`'s budget applies (its other fields don't): at most
///   `max_children` lines for the children of one parent, then
///   `… <n> more changes in [#id]` (or `… <n> more removed from [#id]`), and
///   at most `max_lines` lines, then `… <n> more changes not shown`.
///
/// Empty when nothing the model sees changed.
pub fn outline_diff(before: &Mirror, after: &Mirror, refs: &Refs, shape: &Shape) -> String {
    let (bt, at) = (before.tree(), after.tree());
    let before_refs = Refs::new(before);
    let mut out = Budget::new(cap(shape.max_lines));
    let mut changed = Groups::new(cap(shape.max_children), "changes in");
    let mut removed = Groups::new(cap(shape.max_children), "removed from");
    let mut hidden: HashSet<u64> = HashSet::new();

    // The focused window's lines first, so a busy background window can't
    // use up the budget; then the rest in reading order.
    let focus_window = focused_child_of_root(after);
    let (at_first, at_rest) = split_subtree(at.walk(), focus_window);
    let (bt_first, bt_rest) = split_subtree(bt.walk(), focus_window);
    for (at_walk, bt_walk) in [(at_first, bt_first), (at_rest, bt_rest)] {
        for (id, parent, depth) in at_walk {
            changed.close(depth, &mut out, refs);
            // Nothing under a hidden node is shown.
            if parent.is_some_and(|p| hidden.contains(&p)) {
                hidden.insert(id);
                continue;
            }
            let n = &at.nodes[&id];
            if n.states.contains(States::HIDDEN) {
                hidden.insert(id);
            }
            let refname = refs.name(id);
            let line = match bt.nodes.get(&id) {
                None => Some(outline_line(Change::Added, n, &refname)),
                Some(b) if seen_key(b) != seen_key(n) || before_refs.name(id) != refname => {
                    let enabled_now = shows_enabled(n) && !shows_enabled(b);
                    let mut l = String::from("~ ");
                    write_line(&mut l, n, &refname, true, enabled_now);
                    Some(l)
                }
                Some(_) => None,
            };
            changed.place(id, parent, depth, line, &mut out);
        }
        changed.close(0, &mut out, refs);

        for (id, parent, depth) in bt_walk {
            removed.close(depth, &mut out, refs);
            if at.nodes.contains_key(&id) || !parent.is_none_or(|p| at.nodes.contains_key(&p)) {
                continue;
            }
            let was = before_refs.name(id);
            let refname = if !was.starts_with("[#") && refs.resolve(&was).is_some() {
                format!("[#{id}]")
            } else {
                was
            };
            let line = outline_line(Change::Removed, &bt.nodes[&id], &refname);
            removed.place(id, parent, depth, Some(line), &mut out);
        }
        removed.close(0, &mut out, refs);
    }

    if out.over > 0 {
        let over = out.over;
        out.lines.push(format!("… {over} more changes not shown"));
    }
    out.lines.join("\n")
}

type Walk = Vec<(u64, Option<u64>, usize)>;

/// Splits a pre-order walk into the subtree of `top` (contiguous in
/// pre-order) and everything else, both still in pre-order.
fn split_subtree(walk: Walk, top: Option<u64>) -> (Walk, Walk) {
    let Some(i) = top.and_then(|t| walk.iter().position(|&(id, _, _)| id == t)) else {
        return (Vec::new(), walk);
    };
    let top_depth = walk[i].2;
    let j = walk[i + 1..]
        .iter()
        .position(|&(_, _, d)| d <= top_depth)
        .map_or(walk.len(), |k| i + 1 + k);
    let mut rest = walk;
    let first: Walk = rest.drain(i..j).collect();
    (first, rest)
}

/// Lines up to a global budget; past it, only a count.
struct Budget {
    lines: Vec<String>,
    max: usize,
    over: usize,
}

impl Budget {
    fn new(max: usize) -> Budget {
        Budget {
            lines: Vec::new(),
            max,
            over: 0,
        }
    }

    /// Adds a line that stands for `count` lines.
    fn push(&mut self, line: String, count: usize) {
        if self.lines.len() < self.max {
            self.lines.push(line);
        } else {
            self.over += count;
        }
    }
}

/// The per-parent cap of a flat (diff) outline, walked in pre-order. Lines
/// past the cap, and every line under them, are counted into one elision
/// line for their parent, written where the parent's subtree ends.
struct Groups {
    max_children: usize,
    what: &'static str,
    per_parent: HashMap<u64, usize>,
    /// A node left out -> the parent whose elision line counts it.
    left_out: HashMap<u64, u64>,
    /// Open elision lines: (parent, parent's depth, count), deepest last.
    open: Vec<(u64, usize, usize)>,
}

impl Groups {
    fn new(max_children: usize, what: &'static str) -> Groups {
        Groups {
            max_children,
            what,
            per_parent: HashMap::new(),
            left_out: HashMap::new(),
            open: Vec::new(),
        }
    }

    /// Writes the elision lines of parents whose subtree ended before a node
    /// at `depth`.
    fn close(&mut self, depth: usize, out: &mut Budget, refs: &Refs) {
        while let Some(&(parent, pdepth, count)) = self.open.last() {
            if depth > pdepth {
                break;
            }
            self.open.pop();
            let what = self.what;
            out.push(
                format!("… {count} more {what} {}", refs.name(parent)),
                count,
            );
        }
    }

    fn place(
        &mut self,
        id: u64,
        parent: Option<u64>,
        depth: usize,
        line: Option<String>,
        out: &mut Budget,
    ) {
        if let Some(owner) = parent.and_then(|p| self.left_out.get(&p).copied()) {
            self.left_out.insert(id, owner);
            if line.is_some()
                && let Some(g) = self.open.iter_mut().rev().find(|g| g.0 == owner)
            {
                g.2 += 1;
            }
            return;
        }
        let Some(line) = line else {
            return;
        };
        if let Some(p) = parent {
            let n = self.per_parent.entry(p).or_default();
            *n += 1;
            if *n > self.max_children {
                self.left_out.insert(id, p);
                match self.open.iter_mut().rev().find(|g| g.0 == p) {
                    Some(g) => g.2 += 1,
                    None => self.open.push((p, depth.saturating_sub(1), 1)),
                }
                return;
            }
        }
        out.push(line, 1);
    }
}

/// An item of the compact outline's walk.
enum Item {
    Node(u64, usize),
    /// `count` children of `parent` left out, at `depth`.
    More {
        parent: u64,
        count: usize,
        depth: usize,
        word: &'static str,
    },
}

/// The whole tree as indented lines (two spaces a level), shaped by
/// `shape`:
///
/// - the window holding the focus comes first among the root's children;
/// - at most `max_children` children of one parent, then
///   `… <n> more rows in [#id]` (or `items`, under a parent that isn't a
///   list, table, grid or tree) at the children's indent;
/// - at most `max_lines` lines, then `… <n> more not shown`.
///
/// No elision line starts like a node line. A hidden node's children are
/// never shown.
pub fn compact_outline(m: &Mirror, shape: &Shape, refs: &Refs) -> String {
    let t = m.tree();
    let shown = |n: &Node| !(shape.viewport_only && n.states.contains(States::OFFSCREEN));
    let max_children = cap(shape.max_children);
    let focus_window = focused_child_of_root(m);
    let mut out = Budget::new(cap(shape.max_lines));
    let mut seen: HashSet<u64> = HashSet::new();
    let mut stack: Vec<Item> = vec![Item::Node(t.root, 0)];
    while let Some(item) = stack.pop() {
        let (id, depth) = match item {
            Item::Node(id, depth) => (id, depth),
            Item::More {
                parent,
                count,
                depth,
                word,
            } => {
                let line = format!(
                    "{}… {count} more {word} in {}",
                    "  ".repeat(depth),
                    refs.name(parent)
                );
                out.push(line, count);
                continue;
            }
        };
        let Some(n) = t.nodes.get(&id) else {
            continue;
        };
        if !seen.insert(id) || !shown(n) {
            continue;
        }
        let mut kids: Vec<u64> = n
            .children
            .iter()
            .copied()
            .filter(|c| !seen.contains(c) && t.nodes.get(c).is_some_and(&shown))
            .collect();
        if id == t.root
            && let Some(f) = focus_window
            && let Some(i) = kids.iter().position(|&k| k == f)
        {
            let f = kids.remove(i);
            kids.insert(0, f);
        }
        let printed = !shape.skip_roles.contains(&n.role);
        if printed {
            let mut line = "  ".repeat(depth);
            write_line(&mut line, n, &refs.name(id), true, false);
            if n.row_count.is_some() {
                let _ = write!(line, ", {} shown", kids.len().min(max_children));
            }
            out.push(line, 1);
        }
        let child_depth = if printed { depth + 1 } else { depth };
        if n.states.contains(States::HIDDEN)
            || shape.depth.is_some_and(|d| child_depth > usize::from(d))
        {
            continue;
        }
        if kids.len() > max_children {
            stack.push(Item::More {
                parent: id,
                count: kids.len() - max_children,
                depth: child_depth,
                word: if lists_rows(n) { "rows" } else { "items" },
            });
            kids.truncate(max_children);
        }
        stack.extend(kids.iter().rev().map(|&c| Item::Node(c, child_depth)));
    }
    if out.over > 0 {
        let over = out.over;
        out.lines.push(format!("… {over} more not shown"));
    }
    out.lines.join("\n")
}

/// The child of the root that holds the focus (the focused window on the
/// desktop tree).
fn focused_child_of_root(m: &Mirror) -> Option<u64> {
    let t = m.tree();
    let focus = t.focus?;
    if focus == t.root {
        return None;
    }
    let parents: HashMap<u64, Option<u64>> =
        t.walk().into_iter().map(|(id, p, _)| (id, p)).collect();
    let mut id = focus;
    // Each step goes one level up, so this ends within the node count.
    for _ in 0..parents.len() {
        match parents.get(&id).copied().flatten() {
            Some(p) if p == t.root => return Some(id),
            Some(p) => id = p,
            None => return None,
        }
    }
    None
}

fn lists_rows(n: &Node) -> bool {
    use Role::*;
    n.row_count.is_some()
        || matches!(
            n.role,
            List | ListBox | ListGrid | Table | LayoutTable | Grid | TreeGrid | Tree | RowGroup
        )
}

/// The names the model uses for nodes: `[key]` for a key that is unique in
/// the mirror (and plain: ASCII letters, digits and `._-:/`, at most 64
/// characters, not all digits), else `[#id]`.
#[derive(Debug, Clone, Default)]
pub struct Refs {
    by_key: HashMap<String, u64>,
    key_of: HashMap<u64, String>,
    ids: HashSet<u64>,
}

impl Refs {
    pub fn new(m: &Mirror) -> Refs {
        let mut count: HashMap<&str, (usize, u64)> = HashMap::new();
        let mut ids = HashSet::with_capacity(m.len());
        for n in m.iter() {
            ids.insert(n.id);
            if let Some(k) = n.key.as_deref().filter(|k| usable_key(k)) {
                let e = count.entry(k).or_insert((0, n.id));
                e.0 += 1;
            }
        }
        let mut refs = Refs {
            ids,
            ..Refs::default()
        };
        for (k, (c, id)) in count {
            if c == 1 {
                refs.by_key.insert(k.to_string(), id);
                refs.key_of.insert(id, k.to_string());
            }
        }
        refs
    }

    /// `[key]` or `[#id]`.
    pub fn name(&self, id: u64) -> String {
        match self.key_of.get(&id) {
            Some(k) => format!("[{k}]"),
            None => format!("[#{id}]"),
        }
    }

    /// The node a ref names: `save`, `[save]`, `#45`, `45` or `[#45]`, or a
    /// bracketed ref with words after it (`[save] button "Save"`).
    /// `None` for a key that is not unique or a node not in the mirror.
    pub fn resolve(&self, s: &str) -> Option<u64> {
        let s = s.trim();
        // A ref may come with the rest of its outline line, as a small
        // model copies it ("[save] button \"Save\""): the bracketed ref at
        // the start is the one meant. No ref holds a `]` (`usable_key`).
        let s = s
            .strip_prefix('[')
            .and_then(|s| s.split_once(']'))
            .map_or(s, |(inner, _)| inner);
        let digits = s.strip_prefix('#').unwrap_or(s);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            let id = digits.parse().ok()?;
            return self.ids.contains(&id).then_some(id);
        }
        self.by_key.get(s).copied()
    }
}

/// A key that can stand in a `[key]` ref without being read as anything
/// else: plain characters, short, not an id, and not shaped like the
/// screenshot loop's element ids (see [`is_element_id`]).
fn usable_key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= MAX_REF_KEY
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:/".contains(&b))
        && !k.bytes().all(|b| b.is_ascii_digit())
        && !is_element_id(k)
}

/// True when `id` has the shape of an element id from the screenshot loop
/// (`<pid>:`, `<pid>:<n>.<n>…`, `<pid>:w<n>`, `shell:…`). No `[key]` ref
/// has it, so the two can never name each other's targets.
pub fn is_element_id(id: &str) -> bool {
    if id.starts_with("shell:") {
        return true;
    }
    let Some((pid, rest)) = id.split_once(':') else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    pid.parse::<i32>().is_ok()
        && (rest.is_empty()
            || rest.split('.').all(digits)
            || rest.strip_prefix('w').is_some_and(digits))
}

fn disabled(n: &Node) -> bool {
    !n.states.contains(States::ENABLED) && (is_control(n.role) || !n.actions.is_empty())
}

fn shows_enabled(n: &Node) -> bool {
    n.states.contains(States::ENABLED) && (is_control(n.role) || !n.actions.is_empty())
}

/// The state words, in order.
const STATE_WORDS: [(States, &str); 9] = [
    (States::FOCUSED, "focused"),
    (States::SELECTED, "selected"),
    (States::CHECKED, "checked"),
    (States::EXPANDED, "expanded"),
    (States::BUSY, "busy"),
    (States::REQUIRED, "required"),
    (States::INVALID, "invalid"),
    (States::HIDDEN, "hidden"),
    (States::SEE_ONLY, "see only"),
];

/// What the model sees of a node, to tell whether its line changed.
#[derive(PartialEq)]
struct Seen<'a> {
    key: Option<&'a str>,
    role: Role,
    role_raw: Option<&'a str>,
    name: &'a str,
    value: Option<&'a NodeValue>,
    row_count: Option<u32>,
    states: States,
    disabled: bool,
}

fn seen_key(n: &Node) -> Seen<'_> {
    let mut states = States::empty();
    for (bit, _) in STATE_WORDS {
        states |= n.states & bit;
    }
    Seen {
        key: n.key.as_deref(),
        role: n.role,
        role_raw: n.role_raw.as_deref(),
        name: &n.name,
        value: if n.is_secure() {
            None
        } else {
            n.value.as_ref()
        },
        row_count: n.row_count,
        states,
        disabled: disabled(n),
    }
}

/// Everything after the change mark. `details`: state words, value and
/// rows; `enabled`: name `enabled` too.
fn write_line(out: &mut String, n: &Node, refname: &str, details: bool, enabled: bool) {
    out.push_str(refname);
    out.push(' ');
    out.push_str(role_name(n.role, n.role_raw.as_deref()));
    if n.role == Role::Unknown
        && let Some(raw) = n.role_raw.as_deref()
    {
        out.push(' ');
        quoted(out, raw, RAW_ROLE_CAP);
    }
    if !n.name.is_empty() {
        out.push(' ');
        quoted(out, &n.name, TEXT_CAP);
    }
    if !details {
        return;
    }
    if enabled {
        out.push_str(" enabled");
    }
    if disabled(n) {
        out.push_str(" disabled");
    }
    for (bit, word) in STATE_WORDS {
        if n.states.contains(bit) {
            out.push(' ');
            out.push_str(word);
        }
    }
    if !n.is_secure() {
        match &n.value {
            Some(NodeValue::Text(t)) => {
                out.push_str(" = ");
                quoted(out, t, TEXT_CAP);
            }
            Some(NodeValue::Number(x)) => {
                let _ = write!(out, " = {x}");
            }
            None => {}
        }
    }
    if let Some(rows) = n.row_count {
        let _ = write!(out, " {rows} rows");
    }
}

/// `s` in quotes: one line, at most `cap` characters (then `…`), with `"`
/// and `\` escaped.
fn quoted(out: &mut String, s: &str, cap: usize) {
    out.push('"');
    for (i, c) in s.chars().enumerate() {
        if i == cap {
            out.push('…');
            break;
        }
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            // `one_line`: control characters and the Unicode line and
            // paragraph separators become spaces.
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
}
