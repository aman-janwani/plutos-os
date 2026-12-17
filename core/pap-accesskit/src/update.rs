//! AccessKit tree updates as a PAP tree.
//!
//! AccessKit's own consumer panics on an update that breaks its rules; here
//! it is an [`UpdateError`]. [`Tree::apply`] keeps the last node per id and
//! [`Tree::mirror`] converts what the root reaches, so that `pap_tree::diff`
//! finds the fields that changed whatever the toolkit sent again.

use std::collections::{HashMap, HashSet};
use std::fmt;

use accesskit::{Action, Affine, Node, NodeId, Rect, Role, Toggled, TreeId, TreeUpdate};
use pap_schema::MAX_STRING_BYTES;
use pap_tree::{
    MAX_VALUE_BYTES, Mirror, NodeValue, RectI, Relation, RelationKind, States, TextInfo, wire_text,
};

use crate::actions;
use crate::roles::role;

/// Why a tree update can't be shown. All but [`OtherTree`](Self::OtherTree)
/// take the tree away: see [`Provider`](crate::Provider).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// A part of a tree, and there is no tree yet (or an earlier update
    /// broke it): the whole tree has to come, with its `TreeInfo`.
    NoTree,
    /// An update for a subtree (its `tree_id` is not `TreeId::ROOT`). Only
    /// the main tree is sent.
    OtherTree,
    /// The root is not among the nodes.
    MissingRoot(NodeId),
    /// A node lists a child that is not among the nodes.
    MissingChild(NodeId),
    /// A node is listed as a child twice, or inside itself.
    ListedTwice(NodeId),
    /// A new node that no other node lists.
    Unattached(NodeId),
    /// The focused node is not in the tree.
    MissingFocus(NodeId),
    /// The tree breaks one of PAP's limits (100,000 nodes, 64 MB).
    TooBig(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpdateError::NoTree => write!(f, "a partial update, and there is no tree"),
            UpdateError::OtherTree => write!(f, "an update for a subtree"),
            UpdateError::MissingRoot(id) => write!(f, "the root {id:?} is not in the tree"),
            UpdateError::MissingChild(id) => write!(f, "the child {id:?} is not in the tree"),
            UpdateError::ListedTwice(id) => write!(f, "the node {id:?} is listed as a child twice"),
            UpdateError::Unattached(id) => write!(f, "the new node {id:?} has no parent"),
            UpdateError::MissingFocus(id) => write!(f, "the focus {id:?} is not in the tree"),
            UpdateError::TooBig(why) => write!(f, "the tree is too big: {why}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// The app's tree as AccessKit describes it.
pub(crate) struct Tree {
    nodes: HashMap<NodeId, Node>,
    root: Option<NodeId>,
    focus: NodeId,
    /// PAP ids: given from 1 on, and never to a second node, not even one
    /// that comes back under an AccessKit id used before.
    ids: HashMap<NodeId, u64>,
    next_id: u64,
    /// Nodes that were password fields once. A field stays secure when the
    /// app shows its password (AccessKit says to change the role then).
    secret: HashSet<NodeId>,
    /// AccessKit's pixels per surface point.
    pub scale: f64,
}

impl Tree {
    pub fn new() -> Tree {
        Tree {
            nodes: HashMap::new(),
            root: None,
            focus: NodeId(0),
            ids: HashMap::new(),
            next_id: 1,
            secret: HashSet::new(),
            scale: 1.0,
        }
    }

    /// Forgets the nodes. Ids go on, and what was secret stays so.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.ids.clear();
        self.root = None;
    }

    /// Takes one update. After an error the tree is not to be used before
    /// [`clear`](Self::clear), except after `OtherTree` and `NoTree`, which
    /// change nothing.
    pub fn apply(&mut self, u: TreeUpdate) -> Result<(), UpdateError> {
        if u.tree_id != TreeId::ROOT {
            return Err(UpdateError::OtherTree);
        }
        let root = match &u.tree {
            Some(t) => t.root,
            None => self.root.ok_or(UpdateError::NoTree)?,
        };
        let mut new = Vec::new();
        for (id, node) in u.nodes {
            if node.role() == Role::PasswordInput {
                self.secret.insert(id);
            }
            if self.nodes.insert(id, node).is_none() {
                new.push(id);
            }
        }
        self.root = Some(root);
        self.focus = u.focus;

        let kept: HashSet<NodeId> = self.order(root)?.iter().map(|&(id, _)| id).collect();
        if let Some(&id) = new.iter().find(|id| !kept.contains(id)) {
            return Err(UpdateError::Unattached(id));
        }
        if !kept.contains(&u.focus) {
            return Err(UpdateError::MissingFocus(u.focus));
        }
        self.nodes.retain(|id, _| kept.contains(id));
        self.ids.retain(|id, _| kept.contains(id));
        self.secret.retain(|id| kept.contains(id));
        for id in new {
            self.ids.insert(id, self.next_id);
            self.next_id += 1;
        }
        Ok(())
    }

    /// The nodes in reading order, each with its parent's place in the list.
    fn order(&self, root: NodeId) -> Result<Vec<(NodeId, Option<usize>)>, UpdateError> {
        if !self.nodes.contains_key(&root) {
            return Err(UpdateError::MissingRoot(root));
        }
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut seen = HashSet::from([root]);
        let mut stack = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            let at = out.len();
            out.push((id, parent));
            let children = self.nodes[&id].children();
            for c in children {
                if !self.nodes.contains_key(c) {
                    return Err(UpdateError::MissingChild(*c));
                }
                if !seen.insert(*c) {
                    return Err(UpdateError::ListedTwice(*c));
                }
            }
            stack.extend(children.iter().rev().map(|&c| (c, Some(at))));
        }
        Ok(out)
    }

    /// The AccessKit node behind a PAP id.
    pub fn find(&self, pap: u64) -> Option<(NodeId, &Node)> {
        let (id, _) = self.ids.iter().find(|&(_, &p)| p == pap)?;
        Some((*id, self.nodes.get(id)?))
    }

    /// A tree that shows nothing, under a root of its own.
    pub fn empty(&mut self) -> Mirror {
        let id = self.next_id;
        self.next_id += 1;
        let root = pap_tree::Node::new(id, pap_tree::Role::GenericContainer);
        Mirror::from_tree(0, id, vec![root], None)
    }

    /// The tree in PAP's terms; `None` while there is none.
    pub fn mirror(&self) -> Option<Mirror> {
        let root = self.root?;
        let order = self.order(root).ok()?;
        let view = View::new(self, &order);
        let focus = view.focus();
        let nodes = (0..order.len())
            .filter(|&i| view.sent(i))
            .map(|i| view.node(i, focus == Some(i)))
            .collect();
        Some(Mirror::from_tree(
            0,
            self.ids[&root],
            nodes,
            focus.map(|i| self.ids[&order[i].0]),
        ))
    }
}

/// One node with what its ancestors say about it.
struct Seen<'a> {
    id: NodeId,
    node: &'a Node,
    parent: Option<usize>,
    /// A password field, now or once.
    secure: bool,
    /// Inside one: nothing of it is sent, and nobody takes its words.
    concealed: bool,
    hidden: bool,
    disabled: bool,
    offscreen: bool,
    transform: Affine,
    /// What clips it, in AccessKit's window pixels.
    clip: Option<Rect>,
    /// For a text run: the node whose text it is part of.
    owner: Option<usize>,
    /// The actions its children take because it says so ([`bit`]s).
    gives: u32,
}

/// `a` in a set of actions.
fn bit(a: Action) -> u32 {
    1 << a as u32
}

struct View<'a> {
    tree: &'a Tree,
    /// In reading order, a parent before its children.
    seen: Vec<Seen<'a>>,
    at: HashMap<NodeId, usize>,
    /// The text runs of each node that has some, in order.
    runs: HashMap<usize, Vec<usize>>,
}

impl<'a> View<'a> {
    fn new(tree: &'a Tree, order: &[(NodeId, Option<usize>)]) -> View<'a> {
        let mut v = View {
            tree,
            seen: Vec::with_capacity(order.len()),
            at: HashMap::with_capacity(order.len()),
            runs: HashMap::new(),
        };
        for (i, &(id, parent)) in order.iter().enumerate() {
            let node = &tree.nodes[&id];
            let up = parent.map(|p| &v.seen[p]);
            let own = node.transform().copied().unwrap_or(Affine::IDENTITY);
            let transform = up.map_or(own, |u| u.transform * own);
            let bounds = node.bounds().map(|b| transform.transform_rect_bbox(b));
            let clip = up.and_then(|u| u.clip);
            let offscreen = match (bounds, clip) {
                (Some(b), Some(c)) => !meets(b, c),
                _ => up.is_some_and(|u| u.offscreen),
            };
            let clip = match bounds.filter(|_| parent.is_none() || node.clips_children()) {
                Some(b) => Some(clip.map_or(b, |c| c.intersect(b))),
                None => clip,
            };
            let owner = match parent {
                Some(p) if has_text(v.seen[p].node.role()) => Some(p),
                Some(p) => v.seen[p].owner,
                None => None,
            };
            let mut gives = match up {
                Some(u) if node.role() == Role::GenericContainer => u.gives,
                _ => 0,
            };
            for (_, a) in actions::VERBS {
                if node.child_supports_action(a) {
                    gives |= bit(a);
                }
            }
            let seen = Seen {
                id,
                node,
                parent,
                secure: tree.secret.contains(&id),
                concealed: up.is_some_and(|u| u.secure || u.concealed),
                hidden: node.is_hidden() || up.is_some_and(|u| u.hidden),
                disabled: node.is_disabled() || up.is_some_and(|u| u.disabled),
                offscreen,
                transform,
                clip,
                owner,
                gives,
            };
            if let Some(o) = owner
                && node.role() == Role::TextRun
                && !seen.concealed
            {
                v.runs.entry(o).or_default().push(i);
            }
            v.at.insert(id, i);
            v.seen.push(seen);
        }
        v
    }

    /// Whether node `i` is a node of the PAP tree. The root always is.
    fn sent(&self, i: usize) -> bool {
        let s = &self.seen[i];
        s.parent.is_none()
            || !(s.concealed || s.hidden || (s.node.role() == Role::TextRun && s.owner.is_some()))
    }

    /// The focused node, or the nearest one around it that is sent.
    /// AccessKit's focus on the root says that nothing has it.
    fn focus(&self) -> Option<usize> {
        let mut i = *self.at.get(&self.tree.focus)?;
        while !self.sent(i) {
            i = self.seen[i].parent?;
        }
        (i != 0).then_some(i)
    }

    fn node(&self, i: usize, focused: bool) -> pap_tree::Node {
        let s = &self.seen[i];
        let n = s.node;
        let mut out = pap_tree::Node::new(self.tree.ids[&s.id], role(n.role()));
        out.key = n.author_id().map(|k| wire_text(k).to_owned());
        if n.role() == Role::Unknown {
            out.role_raw = n
                .role_description()
                .or(n.class_name())
                .map(|r| wire_text(r).to_owned());
        }
        let name = self.name(i);
        out.description = self.description(i, &name);
        out.states = states(s, focused);
        out.bounds = n.bounds().map(|b| {
            let b = s.transform.transform_rect_bbox(b);
            let px = |v: f64| (v / self.tree.scale).round() as i32;
            RectI {
                x: px(b.x0),
                y: px(b.y0),
                w: px(b.width()).max(0),
                h: px(b.height()).max(0),
            }
        });
        if !s.secure {
            out.children = (n.children().iter())
                .filter(|c| self.sent(self.at[c]))
                .map(|c| self.tree.ids[c])
                .collect();
            let (value, text) = self.value(i, &name);
            out.value = value;
            out.text = text;
        }
        out.actions = actions::offered(|a| self.supports(i, a))
            .filter(|&a| a != actions::SET_VALUE || !(s.secure || n.is_read_only()))
            .collect();
        out.relations = [
            (RelationKind::LabelledBy, n.labelled_by().to_vec()),
            (RelationKind::Controls, n.controls().to_vec()),
            (
                RelationKind::ErrorMessage,
                n.error_message().into_iter().collect(),
            ),
        ]
        .into_iter()
        .filter(|(_, ids)| !ids.is_empty())
        .map(|(kind, ids)| Relation {
            kind,
            // The mirror drops the targets that are not sent.
            targets: ids
                .iter()
                .filter_map(|id| self.tree.ids.get(id).copied())
                .collect(),
        })
        .collect();
        out.row_count = n
            .row_count()
            .or(n.size_of_set())
            .map(|c| u32::try_from(c).unwrap_or(u32::MAX));
        out.name = wire_text(&name).to_owned();
        out
    }

    /// Whether node `i` takes action `a`: it says so, or the nearest node
    /// around it that is more than a wrapper says so for its children.
    fn supports(&self, i: usize, a: Action) -> bool {
        let s = &self.seen[i];
        s.node.supports_action(a) || s.parent.is_some_and(|p| self.seen[p].gives & bit(a) != 0)
    }

    // ---- words --------------------------------------------------------------

    /// The label a screen reader would say. What the student reads on a node
    /// that can be pressed is always in it when the app gave any: Plutos
    /// judges a press by these words.
    fn name(&self, i: usize) -> String {
        let n = self.seen[i].node;
        let some = |s: String| (!s.trim().is_empty()).then_some(s);
        let set = |s: Option<&str>| s.and_then(|s| some(s.to_owned()));
        set(n.label())
            .or_else(|| some(self.words_of(n.labelled_by())))
            .or_else(|| self.own_text(i).and_then(some))
            .or_else(|| {
                let by_content = matches!(
                    n.role(),
                    Role::Button
                        | Role::CheckBox
                        | Role::DefaultButton
                        | Role::Link
                        | Role::MenuItem
                        | Role::MenuItemCheckBox
                        | Role::MenuItemRadio
                        | Role::RadioButton
                );
                // Not the root: its words are the whole window's.
                let named = i != 0 && (by_content || self.supports(i, Action::Click));
                named.then(|| self.words_in(i)).and_then(some)
            })
            .or_else(|| set(n.tooltip()))
            .or_else(|| set(n.placeholder()))
            .unwrap_or_default()
    }

    fn description(&self, i: usize, name: &str) -> String {
        let n = self.seen[i].node;
        let d = match n.description() {
            Some(d) => d.to_owned(),
            None => self.words_of(n.described_by()),
        };
        let d = match n.tooltip() {
            Some(t) if d.is_empty() && t != name => t,
            _ => &d,
        };
        wire_text(d).to_owned()
    }

    /// The text of a node that is nothing but text.
    fn own_text(&self, i: usize) -> Option<String> {
        let n = self.seen[i].node;
        match n.role() {
            Role::Label => n
                .value()
                .map(str::to_owned)
                .or_else(|| Some(self.run_text(i))),
            Role::TextRun => n.value().map(str::to_owned),
            _ => None,
        }
    }

    /// The words of other nodes, named by a relation. None of a password's.
    fn words_of(&self, ids: &[NodeId]) -> String {
        let mut out = String::new();
        for &i in ids.iter().filter_map(|id| self.at.get(id)) {
            let s = &self.seen[i];
            if s.concealed {
                continue;
            }
            let own = self.own_text(i).or(s.node.label().map(str::to_owned));
            join(&mut out, &own.unwrap_or_else(|| self.words_in(i)));
        }
        out
    }

    /// The words inside node `i`, but for what speaks for itself there: a
    /// part that can be pressed on its own, and what the student typed.
    fn words_in(&self, i: usize) -> String {
        let mut out = String::new();
        let children = |i: usize| {
            self.seen[i]
                .node
                .children()
                .iter()
                .rev()
                .map(|c| self.at[c])
        };
        let mut stack: Vec<usize> = children(i).collect();
        while let Some(i) = stack.pop() {
            // Longer words are cut on the wire anyway.
            if out.len() >= MAX_STRING_BYTES {
                break;
            }
            let s = &self.seen[i];
            if s.secure || s.concealed || s.hidden || self.supports(i, Action::Click) {
                continue;
            }
            match (s.node.label(), self.own_text(i)) {
                (Some(l), _) if !l.trim().is_empty() => join(&mut out, l),
                (_, Some(t)) => join(&mut out, &t),
                _ if is_text_input(s.node.role()) => {}
                _ => stack.extend(children(i)),
            }
        }
        out
    }

    /// The text of the runs that belong to node `i`.
    fn run_text(&self, i: usize) -> String {
        self.runs.get(&i).map_or(String::new(), |runs| {
            runs.iter()
                .filter_map(|&r| self.seen[r].node.value())
                .collect()
        })
    }

    /// The value of a node that isn't secure, and the caret in it.
    fn value(&self, i: usize, name: &str) -> (Option<NodeValue>, Option<TextInfo>) {
        let n = self.seen[i].node;
        if let Some(x) = n.numeric_value().filter(|x| x.is_finite()) {
            return (Some(NodeValue::Number(x)), None);
        }
        if let Some(t) = self.own_text(i) {
            // Its name says it, unless the name is other words or cut.
            let said = t == name && t.len() <= MAX_STRING_BYTES;
            let value = (!said && !t.is_empty()).then(|| NodeValue::Text(cut(t)));
            return (value, None);
        }
        let has_runs = self.runs.contains_key(&i);
        match n.value() {
            Some(v) => {
                let text = (has_runs && v == self.run_text(i)).then(|| self.caret(i));
                (Some(NodeValue::Text(cut(v.to_owned()))), text.flatten())
            }
            None if has_runs => (Some(NodeValue::Text(cut(self.run_text(i)))), self.caret(i)),
            None => (None, None),
        }
    }

    /// The caret and selection of node `i` in code points of its runs' text.
    /// `None` when they don't name a place in it.
    fn caret(&self, i: usize) -> Option<TextInfo> {
        let s = self.seen[i].node.text_selection()?;
        let caret = self.offset(i, s.focus)?;
        let anchor = self.offset(i, s.anchor)?;
        let selected = caret != anchor;
        Some(TextInfo {
            caret: Some(caret),
            selection_start: selected.then(|| caret.min(anchor)),
            selection_end: selected.then(|| caret.max(anchor)),
            line_starts: Vec::new(),
        })
    }

    /// AccessKit counts a place in a run's own characters, each of which may
    /// be several code points.
    fn offset(&self, i: usize, p: accesskit::TextPosition) -> Option<u32> {
        let run = *self.at.get(&p.node)?;
        let mut before = 0;
        for &r in self.runs.get(&i)? {
            let n = self.seen[r].node;
            let text = n.value().unwrap_or_default();
            if r != run {
                before += text.chars().count();
                continue;
            }
            let lengths = n.character_lengths().get(..p.character_index)?;
            let bytes = lengths.iter().map(|&l| usize::from(l)).sum();
            before += text.get(..bytes)?.chars().count();
            return u32::try_from(before).ok();
        }
        None
    }
}

fn states(s: &Seen, focused: bool) -> States {
    let n = s.node;
    let mut out = States::empty();
    out.set(States::ENABLED, !s.disabled);
    out.set(States::FOCUSED, focused);
    out.set(States::SELECTED, n.is_selected() == Some(true));
    // PAP has no word for a half-checked box.
    out.set(States::CHECKED, n.toggled() == Some(Toggled::True));
    out.set(States::EXPANDED, n.is_expanded() == Some(true));
    out.set(States::BUSY, n.is_busy());
    out.set(States::OFFSCREEN, s.offscreen);
    out.set(States::SECURE, s.secure);
    out.set(States::REQUIRED, n.is_required());
    out.set(States::INVALID, n.invalid().is_some());
    out
}

/// Whether any of `a` shows in `b`.
fn meets(a: Rect, b: Rect) -> bool {
    a.x1 > b.x0 && a.x0 < b.x1 && a.y1 > b.y0 && a.y0 < b.y1
}

/// Adds `words` to `out`, a space between.
fn join(out: &mut String, words: &str) {
    let words = words.trim();
    if !out.is_empty() && !words.is_empty() {
        out.push(' ');
    }
    out.push_str(words);
}

/// `s`, cut to what one value may hold.
fn cut(mut s: String) -> String {
    if s.len() > MAX_VALUE_BYTES {
        s.truncate(s.floor_char_boundary(MAX_VALUE_BYTES));
    }
    s
}

/// The nodes AccessKit gives text runs as their text.
fn has_text(r: Role) -> bool {
    is_text_input(r) || matches!(r, Role::Label | Role::Document | Role::Terminal)
}

fn is_text_input(r: Role) -> bool {
    matches!(
        r,
        Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::DateInput
            | Role::DateTimeInput
            | Role::WeekInput
            | Role::MonthInput
            | Role::TimeInput
            | Role::EmailInput
            | Role::NumberInput
            | Role::PasswordInput
            | Role::PhoneNumberInput
            | Role::UrlInput
            | Role::EditableComboBox
            | Role::SpinButton
    )
}
