//! AccessKit tree updates as a PAP tree.
//!
//! AccessKit's own consumer panics on an update that breaks its rules; here
//! it is an [`UpdateError`]. [`Tree::apply`] keeps the last node per id and
//! [`Tree::mirror`] converts what the root reaches, so that `pap_tree::diff`
//! finds the fields that changed whatever the toolkit sent again.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::fmt;

use accesskit::{Action, Affine, Node, NodeId, Rect, Role, Toggled, TreeId, TreeUpdate};
use pap_schema::MAX_STRING_BYTES;
use pap_tree::{
    MAX_NODES, MAX_VALUE_BYTES, Mirror, NodeValue, RectI, Relation, RelationKind, States, TextInfo,
    wire_text,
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
    /// The tree breaks one of PAP's limits: 64 MB, or 100,000 nodes sent.
    /// Text runs and hidden nodes are not sent, so they don't count there;
    /// but no more than [`MAX_APP_NODES`] of the app's own nodes are looked
    /// at.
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

/// The most of the app's own nodes a tree may have: four for each node the
/// reader takes, so that a text of many lines, each a label with its text
/// run, still goes.
pub const MAX_APP_NODES: usize = 4 * MAX_NODES;

/// The most secret nodes remembered one by one (about 2 MB).
const MAX_SECRETS: usize = 100_000;

/// Which nodes are secret: each that is or was a password field, and each
/// that is or was inside one. By AccessKit's id and for good: a node that
/// leaves and comes back, or another one under its id, is still secret.
enum Secrets {
    /// These.
    These(HashSet<NodeId>),
    /// More than [`MAX_SECRETS`]: every node but these, which were there when
    /// the marks ran out and have never been secret. It only gets smaller.
    AllBut(HashSet<NodeId>),
}

impl Secrets {
    fn has(&self, id: NodeId) -> bool {
        match self {
            Secrets::These(ids) => ids.contains(&id),
            Secrets::AllBut(plain) => !plain.contains(&id),
        }
    }

    /// Marks a node of the tree `nodes`. False when it was marked already.
    fn mark(&mut self, id: NodeId, nodes: &HashMap<NodeId, Node>) -> bool {
        match self {
            Secrets::These(ids) if ids.len() < MAX_SECRETS => ids.insert(id),
            Secrets::These(ids) if ids.contains(&id) => false,
            Secrets::These(ids) => {
                let plain = nodes.keys().filter(|&n| *n != id && !ids.contains(n));
                *self = Secrets::AllBut(plain.copied().collect());
                true
            }
            Secrets::AllBut(plain) => plain.remove(&id),
        }
    }
}

/// The app's tree as AccessKit describes it.
pub(crate) struct Tree {
    nodes: HashMap<NodeId, Node>,
    root: Option<NodeId>,
    focus: NodeId,
    /// PAP ids: given from 1 on, and never to a second node, not even one
    /// that comes back under an AccessKit id used before.
    ids: HashMap<NodeId, u64>,
    next_id: u64,
    /// A field stays secret when the app shows its password (AccessKit says
    /// to change the role then).
    secrets: Secrets,
    /// The nodes that were a password field themselves (not those inside
    /// one), by AccessKit id: their author id is their key. At most
    /// [`MAX_SECRETS`]; past that a new password field has no key.
    passwords: HashSet<NodeId>,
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
            secrets: Secrets::These(HashSet::new()),
            passwords: HashSet::new(),
            scale: 1.0,
        }
    }

    /// Whether there is a tree.
    pub fn has_tree(&self) -> bool {
        self.root.is_some()
    }

    /// Forgets the nodes. Ids go on, and what was secret stays so.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.ids.clear();
        self.root = None;
    }

    /// Takes one update. After an error the tree is not to be used before
    /// [`clear`](Self::clear), except after `OtherTree` and `NoTree`, which
    /// change nothing. Whatever the error, but for `OtherTree`, the update's
    /// secrets are marked.
    pub fn apply(&mut self, u: TreeUpdate) -> Result<(), UpdateError> {
        if u.tree_id != TreeId::ROOT {
            return Err(UpdateError::OtherTree);
        }
        let root = u.tree.as_ref().map(|t| t.root).or(self.root);
        let (mut new, mut secret) = (Vec::new(), Vec::new());
        let mut came = Vec::with_capacity(u.nodes.len());
        for (id, node) in u.nodes {
            if node.role() == Role::PasswordInput {
                secret.push(id);
            }
            came.push(id);
            if self.nodes.insert(id, node).is_none() {
                new.push(id);
            }
        }
        self.mark(secret, &came);
        let Some(root) = root else {
            self.clear();
            return Err(UpdateError::NoTree);
        };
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
        for id in new {
            self.ids.insert(id, self.next_id);
            self.next_id += 1;
        }
        Ok(())
    }

    /// Marks `secret`, and what is inside any secret node. Only the nodes that
    /// `came` can have put something new there.
    fn mark(&mut self, secret: Vec<NodeId>, came: &[NodeId]) {
        for id in secret {
            self.secrets.mark(id, &self.nodes);
            if self.passwords.len() < MAX_SECRETS {
                self.passwords.insert(id);
            }
        }
        let mut look: Vec<NodeId> = came.to_vec();
        look.retain(|&id| self.secrets.has(id));
        while let Some(id) = look.pop() {
            for &c in self.nodes.get(&id).map_or(&[][..], Node::children) {
                if self.secrets.mark(c, &self.nodes) {
                    look.push(c);
                }
            }
        }
    }

    /// The nodes in reading order, each with its parent's place in the list.
    /// No more than [`MAX_APP_NODES`]: nothing is built for a tree over that.
    fn order(&self, root: NodeId) -> Result<Vec<(NodeId, Option<usize>)>, UpdateError> {
        if !self.nodes.contains_key(&root) {
            return Err(UpdateError::MissingRoot(root));
        }
        let mut out = Vec::with_capacity(self.nodes.len().min(MAX_APP_NODES));
        let mut seen = HashSet::from([root]);
        let mut stack = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            let at = out.len();
            if at == MAX_APP_NODES {
                return Err(UpdateError::TooBig(format!(
                    "over {MAX_APP_NODES} of the app's nodes"
                )));
            }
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
    pub fn mirror(&self) -> Result<Option<Mirror>, UpdateError> {
        let Some(root) = self.root else {
            return Ok(None);
        };
        let order = self.order(root)?;
        let view = View::new(self, &order);
        let sent: Vec<usize> = (0..order.len()).filter(|&i| view.sent(i)).collect();
        if sent.len() > MAX_NODES {
            return Err(UpdateError::TooBig(format!(
                "{} nodes to send, over {MAX_NODES}",
                sent.len()
            )));
        }
        let focus = view.focus();
        let nodes = sent
            .into_iter()
            .map(|i| view.node(i, focus == Some(i)))
            .collect();
        Ok(Some(Mirror::from_tree(
            0,
            self.ids[&root],
            nodes,
            focus.map(|i| self.ids[&order[i].0]),
        )))
    }
}

/// One node with what its ancestors say about it.
struct Seen<'a> {
    id: NodeId,
    node: &'a Node,
    parent: Option<usize>,
    /// See [`Secrets`]. Its words are read through [`View::words`] only,
    /// which has none.
    secret: bool,
    /// Inside a secret node, which is sent without what is in it.
    inside: bool,
    /// One of its text runs is secret, so its own value, which says the runs
    /// again, is not read.
    withheld: bool,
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
    /// What it says to those it labels, once someone asks.
    says: OnceCell<String>,
}

/// Where the words inside a node are: in a text it shares with the nodes
/// around it, so that each word is copied once however deep it is.
struct Inner {
    text: usize,
    start: usize,
    end: usize,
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
    /// The text runs of each node that has some, in order, and their text.
    /// Secret ones are not among them.
    runs: HashMap<usize, (Vec<usize>, String)>,
    texts: Vec<String>,
    /// By node: its part of `texts`.
    inner: Vec<Inner>,
}

impl<'a> View<'a> {
    fn new(tree: &'a Tree, order: &[(NodeId, Option<usize>)]) -> View<'a> {
        let mut v = View {
            tree,
            seen: Vec::with_capacity(order.len()),
            at: HashMap::with_capacity(order.len()),
            runs: HashMap::new(),
            texts: Vec::new(),
            inner: Vec::new(),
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
            let inside = up.is_some_and(|u| u.secret);
            let secret = inside || tree.secrets.has(id);
            let seen = Seen {
                id,
                node,
                parent,
                secret,
                inside,
                withheld: false,
                hidden: node.is_hidden() || up.is_some_and(|u| u.hidden),
                disabled: node.is_disabled() || up.is_some_and(|u| u.disabled),
                offscreen,
                transform,
                clip,
                owner,
                gives,
                says: OnceCell::new(),
            };
            v.at.insert(id, i);
            v.seen.push(seen);
            if let Some(o) = owner
                && node.role() == Role::TextRun
            {
                match v.words(i) {
                    Some(n) => {
                        let (runs, text) = v.runs.entry(o).or_default();
                        runs.push(i);
                        text.push_str(n.value().unwrap_or_default());
                    }
                    None => v.seen[o].withheld = true,
                }
            }
        }
        v.gather();
        v
    }

    /// Collects the words inside every node, in one pass. A node whose
    /// parent says what is inside it goes on in its parent's text; any other
    /// starts one of its own.
    fn gather(&mut self) {
        let mut texts: Vec<String> = Vec::new();
        let mut inner: Vec<Inner> = Vec::with_capacity(self.seen.len());
        // The nodes around the one looked at.
        let mut open: Vec<usize> = Vec::new();
        let close = |inner: &mut Vec<Inner>, texts: &[String], i: usize| {
            inner[i].end = texts[inner[i].text].len();
        };
        for (i, s) in self.seen.iter().enumerate() {
            while let Some(&o) = open.last()
                && s.parent != Some(o)
            {
                close(&mut inner, &texts, o);
                open.pop();
            }
            let around = s.parent.map(|p| inner[p].text);
            let shared = match (around, self.part(i)) {
                (Some(t), Part::Inside) => Some(t),
                (Some(t), Part::Words(w)) => {
                    join(&mut texts[t], w);
                    None
                }
                _ => None,
            };
            let text = shared.unwrap_or_else(|| {
                texts.push(String::new());
                texts.len() - 1
            });
            let start = texts[text].len();
            inner.push(Inner {
                text,
                start,
                end: start,
            });
            open.push(i);
        }
        for o in open {
            close(&mut inner, &texts, o);
        }
        (self.texts, self.inner) = (texts, inner);
    }

    /// Whether node `i` is a node of the PAP tree. The root always is.
    fn sent(&self, i: usize) -> bool {
        let s = &self.seen[i];
        s.parent.is_none()
            || !(s.inside || s.hidden || (s.node.role() == Role::TextRun && s.owner.is_some()))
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
        match self.words(i) {
            Some(n) => {
                out.key = n.author_id().map(|k| wire_text(k).to_owned());
                if n.role() == Role::Unknown {
                    out.role_raw = n
                        .role_description()
                        .or(n.class_name())
                        .map(|r| wire_text(r).to_owned());
                }
            }
            // A password field's author id is the app's name for the field
            // (PAP's key: "stable meaning set by the app"), never what is
            // typed in it, and the reader finds the field by it, also while
            // it is shown. A node that is secret for any other reason (inside
            // one) has none.
            None if self.tree.passwords.contains(&s.id) => {
                out.key = n.author_id().map(|k| wire_text(k).to_owned());
            }
            None => {}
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
        if !s.secret {
            out.children = (n.children().iter())
                .filter(|c| self.sent(self.at[c]))
                .map(|c| self.tree.ids[c])
                .collect();
            let (value, text) = self.value(i, &name);
            out.value = value;
            out.text = text;
        }
        out.actions = actions::offered(|a| self.supports(i, a))
            .filter(|&a| a != actions::SET_VALUE || !(s.secret || n.is_read_only()))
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
        out.name = name;
        out
    }

    /// Whether node `i` takes action `a`: it says so, or the nearest node
    /// around it that is more than a wrapper says so for its children.
    fn supports(&self, i: usize, a: Action) -> bool {
        let s = &self.seen[i];
        s.node.supports_action(a) || s.parent.is_some_and(|p| self.seen[p].gives & bit(a) != 0)
    }

    // ---- words --------------------------------------------------------------

    /// The node to read words from, which a secret one is not. All the text
    /// that is sent comes from here, but for a node's own label
    /// ([`name`](Self::name)).
    fn words(&self, i: usize) -> Option<&'a Node> {
        let s = &self.seen[i];
        (!s.secret).then_some(s.node)
    }

    /// The label a screen reader would say. A node that can be pressed and
    /// has no label gets the words on it: Plutos judges a press by its name.
    /// A label the app did set is taken as it is, also when the words on the
    /// node say something else.
    ///
    /// A secret node has its own label, or that of a node which is not one.
    fn name(&self, i: usize) -> String {
        let n = self.seen[i].node;
        let some = |s: &&str| !s.trim().is_empty();
        if let Some(l) = n.label().filter(some) {
            return wire_text(l).to_owned();
        }
        let label = self.words_of(n.labelled_by());
        if !label.is_empty() {
            return label;
        }
        let Some(n) = self.words(i) else {
            return String::new();
        };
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
        let name = (self.own_text(i).filter(some))
            .or_else(|| named.then(|| self.words_in(i)).filter(some))
            .or_else(|| n.tooltip().filter(some))
            .or_else(|| n.placeholder().filter(some));
        wire_text(name.unwrap_or_default()).to_owned()
    }

    fn description(&self, i: usize, name: &str) -> String {
        let own = self.words(i);
        let d = match own.and_then(Node::description) {
            Some(d) => wire_text(d).to_owned(),
            None => self.words_of(self.seen[i].node.described_by()),
        };
        match own.and_then(Node::tooltip).map(wire_text) {
            Some(t) if d.is_empty() && t != name => t.to_owned(),
            _ => d,
        }
    }

    /// The value the app gives the node itself.
    fn own_value(&self, i: usize) -> Option<&'a str> {
        self.words(i)
            .filter(|_| !self.seen[i].withheld)
            .and_then(Node::value)
    }

    /// The text of a node that is nothing but text.
    fn own_text(&self, i: usize) -> Option<&str> {
        match self.words(i)?.role() {
            Role::Label => self.own_value(i).or_else(|| Some(self.run_text(i))),
            Role::TextRun => self.own_value(i),
            _ => None,
        }
    }

    /// The words of other nodes, named by a relation.
    fn words_of(&self, ids: &[NodeId]) -> String {
        let mut out = String::new();
        for &i in ids.iter().filter_map(|id| self.at.get(id)) {
            // Longer words are cut on the wire anyway.
            if out.len() >= MAX_STRING_BYTES {
                break;
            }
            let Some(n) = self.words(i) else { continue };
            // Kept: many nodes may have the same label.
            let says = self.seen[i].says.get_or_init(|| {
                let own = self.own_text(i).or(n.label());
                head(own.unwrap_or_else(|| self.words_in(i))).to_owned()
            });
            join(&mut out, says);
        }
        wire_text(&out).to_owned()
    }

    /// The words inside node `i`.
    fn words_in(&self, i: usize) -> &str {
        let Inner { text, start, end } = self.inner[i];
        head(&self.texts[text][start..end])
    }

    /// What node `i` adds to the words inside its parent. A part that can be
    /// pressed on its own speaks for itself, and so does what the student
    /// typed.
    fn part(&self, i: usize) -> Part<'_> {
        let Some(n) = self.words(i) else {
            return Part::Nothing;
        };
        if self.seen[i].hidden || self.supports(i, Action::Click) {
            return Part::Nothing;
        }
        match (n.label(), self.own_text(i)) {
            (Some(l), _) if !l.trim().is_empty() => Part::Words(l),
            (_, Some(t)) => Part::Words(t),
            _ if is_text_input(n.role()) => Part::Nothing,
            _ => Part::Inside,
        }
    }

    /// The text of the runs that belong to node `i`.
    fn run_text(&self, i: usize) -> &str {
        self.runs.get(&i).map_or("", |(_, text)| text)
    }

    /// The value, and the caret in it.
    fn value(&self, i: usize, name: &str) -> (Option<NodeValue>, Option<TextInfo>) {
        let Some(n) = self.words(i) else {
            return (None, None);
        };
        let number = n.numeric_value().filter(|x| x.is_finite());
        if let Some(x) = number.filter(|_| !self.seen[i].withheld) {
            return (Some(NodeValue::Number(x)), None);
        }
        if let Some(t) = self.own_text(i) {
            // Its name says it, unless the name is other words or cut.
            let value = (t != name && !t.is_empty()).then(|| NodeValue::Text(cut(t)));
            return (value, None);
        }
        let runs = self.runs.contains_key(&i).then(|| self.run_text(i));
        match (self.own_value(i), runs) {
            (Some(v), runs) => {
                let text = (runs == Some(v)).then(|| self.caret(i));
                (Some(NodeValue::Text(cut(v))), text.flatten())
            }
            (None, Some(v)) => (Some(NodeValue::Text(cut(v))), self.caret(i)),
            (None, None) => (None, None),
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
        for &r in &self.runs.get(&i)?.0 {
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
    out.set(States::SECURE, s.secret);
    out.set(States::REQUIRED, n.is_required());
    out.set(States::INVALID, n.invalid().is_some());
    out
}

/// Whether any of `a` shows in `b`.
fn meets(a: Rect, b: Rect) -> bool {
    a.x1 > b.x0 && a.x0 < b.x1 && a.y1 > b.y0 && a.y0 < b.y1
}

/// What a node adds to the words inside its parent.
enum Part<'a> {
    Nothing,
    Words(&'a str),
    /// What is inside it.
    Inside,
}

/// Adds `words` to `out`, a space between.
fn join(out: &mut String, words: &str) {
    let words = head(words);
    if !out.is_empty() && !words.is_empty() {
        out.push(' ');
    }
    out.push_str(words);
}

/// As much of `words` as can be read on the wire, without the space around
/// them. Words that are cut fill a whole string, so none after them show.
fn head(words: &str) -> &str {
    let words = words.trim_start();
    if words.len() > MAX_STRING_BYTES {
        &words[..words.ceil_char_boundary(MAX_STRING_BYTES)]
    } else {
        words.trim_end()
    }
}

/// `s`, cut to what one value may hold.
fn cut(s: &str) -> String {
    s[..s.floor_char_boundary(MAX_VALUE_BYTES)].to_owned()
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
