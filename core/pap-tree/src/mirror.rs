//! The mirror: a consumer's copy of one stream's tree, kept by applying
//! frames.
//!
//! Frames come from apps, so every one is untrusted. The rules:
//!
//! - A frame whose base_seq isn't the mirror's seq is dropped
//!   ([`MirrorError::BaseMismatch`]); nothing changes.
//! - A frame that breaks a rule or a limit is dropped ([`MirrorError::Bad`])
//!   and the mirror then refuses everything but a new snapshot
//!   ([`MirrorError::NeedSnapshot`]), since the producer believes it applied.
//! - Either way the tree is the last good one: a frame is checked whole
//!   before any of it is applied, and snapshot parts are buffered until the
//!   last one. Every error means "resync".
//! - A change split over several diff frames (`more = true`) is held, then
//!   applied as one change when its last frame arrives, and the tree is
//!   checked and swept only then. A gap among the held frames, a limit
//!   exceeded by the batch, or a frame that isn't a diff drops them; the
//!   tree stays as it was before the first.
//! - Memory is bounded by [`crate::MAX_NODES`], [`crate::MAX_TREE_BYTES`]
//!   and [`crate::MAX_VALUE_BYTES`], for the tree and for a pending snapshot
//!   alike, so at most two trees' worth.
//! - Walks are iterative and mark nodes as they push them, so a hostile
//!   children list (a cycle, a node under two parents, one id listed a
//!   million times, a chain 100,000 deep) neither loops, nor grows the stack
//!   past the node count, nor overflows it. After every structural change
//!   the stored tree is made a real tree: a node no walk from the root
//!   reaches is dropped, each child is kept once under its first parent, and
//!   relation and focus ids that name no node are dropped.

use std::collections::{HashMap, HashSet};
use std::fmt;

use pap_schema::{
    Body, Frame, Header, MAX_PART_BYTES, MAX_PART_NODES, StringTable, pb, split_snapshot,
};

use crate::diff::{action_to_pb, node_to_pb};
use crate::node::{
    Action, NODE_OVERHEAD, Node, NodeValue, RectI, Relation, RelationKind, Risk, Role, States,
    TextInfo, UndoKind, ids_cost, opt_str_cost, relations_cost, text_cost, u32s_cost, value_cost,
};
use crate::{MAX_ACTIONS, MAX_DOCUMENTS, MAX_NODES, MAX_TREE_BYTES, MAX_VALUE_BYTES};

/// Why a frame was not applied. Every error means "resync": ask the
/// producer for a fresh snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorError {
    /// The frame's base_seq is not the seq this mirror holds.
    BaseMismatch { have: u64, got: u64 },
    /// An earlier frame failed, or no snapshot has arrived yet: only a new
    /// snapshot (a part with base_seq 0) applies.
    NeedSnapshot,
    /// The frame breaks a protocol rule or a limit.
    Bad(String),
}

impl fmt::Display for MirrorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MirrorError::BaseMismatch { have, got } => {
                write!(f, "PAP frame is based on {got}, the mirror holds {have}")
            }
            MirrorError::NeedSnapshot => write!(f, "PAP mirror is waiting for a snapshot"),
            MirrorError::Bad(e) => write!(f, "bad PAP frame: {e}"),
        }
    }
}

impl std::error::Error for MirrorError {}

fn bad(e: impl Into<String>) -> MirrorError {
    MirrorError::Bad(e.into())
}

/// What applying one frame did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Applied {
    /// The frame's seq.
    pub seq: u64,
    /// False while snapshot parts are pending: the tree has not changed yet.
    pub complete: bool,
    /// True when the frame was a diff with `more = true`, held until the
    /// last frame of its change arrives: the tree has not changed yet.
    pub held: bool,
    /// `(node, by_user)` of `Activated` frames (Task 28's `Pressed`).
    pub activations: Vec<(u64, bool)>,
}

/// The consumer's copy of one stream's tree.
#[derive(Debug, Clone)]
pub struct Mirror {
    tree: Tree,
    seq: u64,
    need_snapshot: bool,
    busy: bool,
    /// The last `Settle` frame's test stamp, when it said idle (test builds
    /// of a provider only; the stage 4 benchmark). Kept as data: only the
    /// helper's wait passes it on, and only when built with test hooks
    /// (ADR-0038).
    idle_stamp: Option<u64>,
    /// The stream's string table (consumer side).
    strings: StringTable,
    pending: Option<Pending>,
    /// The frames of a split change held so far (`more = true`).
    held: Held,
}

/// The diff frames of one split change, waiting for its last frame.
#[derive(Debug, Clone, Default)]
struct Held {
    frames: Vec<(Header, pb::Diff)>,
    /// Upserts over all held frames.
    nodes: usize,
    /// Estimated decoded memory of all held frames, see [`held_cost`].
    bytes: usize,
}

/// The most decoded memory (by [`held_cost`]) the frames of one split change
/// may take while held.
pub const MAX_HELD_BYTES: usize = 8 * 1024 * 1024;

/// The most frames held for one split change (the last frame not counted).
pub const MAX_HELD_FRAMES: usize = 256;

/// An estimate of the memory a decoded diff holds: the wire size is the wrong
/// measure, since a removed id costs about one byte on the wire and eight
/// decoded, an empty string two and twenty-four.
fn held_cost(d: &pb::Diff) -> usize {
    use prost::Message;
    std::mem::size_of::<(Header, pb::Diff)>()
        + d.upserts
            .iter()
            .map(|n| std::mem::size_of::<pb::Node>() + n.encoded_len())
            .sum::<usize>()
        + d.removed.len() * std::mem::size_of::<u64>()
        + d.new_strings
            .iter()
            .map(|s| std::mem::size_of::<String>() + s.len())
            .sum::<usize>()
        + d.actions
            .iter()
            .map(|a| std::mem::size_of::<pb::ActionDescriptor>() + a.encoded_len())
            .sum::<usize>()
}

/// Whether a diff sweeps the tree once applied.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sweep {
    /// A frame inside a split change: the tree may be invalid.
    Skip,
    /// Only when the frame changed the structure.
    IfStructural,
    /// The last frame of a split change: always.
    Always,
}

/// A snapshot whose parts are still arriving.
#[derive(Debug, Clone)]
struct Pending {
    tree: Tree,
    strings: StringTable,
    /// The seq of the sequence's last frame; the next one names it as base.
    last: u64,
}

impl Default for Mirror {
    fn default() -> Self {
        Mirror::new()
    }
}

impl Mirror {
    /// An empty mirror that waits for a snapshot.
    pub fn new() -> Mirror {
        Mirror {
            tree: Tree::with_root(0),
            seq: 0,
            need_snapshot: true,
            busy: false,
            idle_stamp: None,
            strings: StringTable::default(),
            pending: None,
            held: Held::default(),
        }
    }

    /// A mirror holding `nodes` at `seq`, for a producer that builds its
    /// tree itself (the helper, tests). The nodes are normalized and those
    /// the root doesn't reach are dropped; the limits are not checked, since
    /// the caller is trusted.
    pub fn from_tree(seq: u64, root: u64, nodes: Vec<Node>, focus: Option<u64>) -> Mirror {
        let mut tree = Tree::with_root(root);
        for mut n in nodes {
            n.normalize();
            tree.nodes.insert(n.id, n);
        }
        tree.focus = focus;
        tree.sweep();
        Mirror {
            tree,
            seq,
            need_snapshot: false,
            ..Mirror::new()
        }
    }

    /// Replaces the action descriptors (producer side).
    pub fn set_actions(&mut self, actions: Vec<Action>) {
        let mut actions: Vec<Action> = actions
            .into_iter()
            .map(|mut a| {
                a.normalize();
                a
            })
            .collect();
        actions.sort_by_key(|a| a.index);
        actions.dedup_by_key(|a| a.index);
        self.tree.actions = actions;
        self.tree.recount();
    }

    /// Replaces the open documents' paths (producer side).
    pub fn set_documents(&mut self, documents: Vec<String>) {
        self.tree.documents = documents;
        self.tree.recount();
    }

    /// Applies one frame. On an error nothing changes but the stream state
    /// (see the module docs), and the caller should resync.
    pub fn apply(&mut self, f: &Frame) -> Result<Applied, MirrorError> {
        let h = &f.header;
        let mut out = Applied {
            seq: h.seq,
            complete: true,
            held: false,
            activations: Vec::new(),
        };
        // A frame that isn't a diff means the producer started over: the
        // frames held for a split change are dropped.
        if !matches!(f.body, Body::Diff(_)) {
            // A snapshot restarts the stream anyway; any other frame leaves
            // the stream out of step with the producer's change.
            if !self.held.frames.is_empty() && !matches!(f.body, Body::Snapshot(_)) {
                self.need_snapshot = true;
            }
            self.drop_held();
        }
        let result = match &f.body {
            Body::Snapshot(s) => self.snapshot_part(h, s).map(|done| out.complete = done),
            Body::Diff(d) => self.diff_frame(h, d).map(|held| out.held = held),
            Body::TextDelta(d) => self.apply_delta(h, d).map(|done| out.complete = done),
            Body::Settle(s) => {
                self.busy = s.busy;
                self.idle_stamp = s.test_sent_unix_us.filter(|_| !s.busy);
                self.chain(h);
                Ok(())
            }
            Body::Activated(a) => {
                out.activations.push((a.node, a.by_user));
                self.chain(h);
                Ok(())
            }
            // Not tree frames, or kinds from a newer producer: skipped.
            Body::Hello(_) | Body::InvokeResult(_) | Body::Unknown(_) => {
                self.chain(h);
                Ok(())
            }
        };
        match result {
            Ok(()) => {
                if !matches!(f.body, Body::Snapshot(_) | Body::TextDelta(_)) {
                    out.complete = self.pending.is_none() && !out.held;
                }
                Ok(out)
            }
            Err(e) => {
                // A broken part sequence is dropped; a bad frame the producer
                // thinks applied leaves the stream out of step.
                self.pending = None;
                self.drop_held();
                if matches!(e, MirrorError::Bad(_)) {
                    self.need_snapshot = true;
                }
                Err(e)
            }
        }
    }

    /// Clears the string table, for a stream whose every response is
    /// self-contained (fd 3, F5): call it before a response's first frame.
    pub fn clear_strings(&mut self) {
        self.strings.clear();
    }

    /// Drops the tree, for a reader that can't wait any longer to hear
    /// whether it still holds. The parts of a snapshot that is still coming
    /// are kept: its last part brings the new tree. Until then only a
    /// snapshot applies.
    pub fn forget_tree(&mut self) {
        self.tree = Tree::with_root(0);
        self.strings.clear();
        self.drop_held();
        self.need_snapshot = true;
    }

    /// About how many bytes the mirror takes in memory: the tree, the string
    /// table, and what is held of a snapshot or a split change under way.
    pub fn memory(&self) -> usize {
        let pending = self
            .pending
            .as_ref()
            .map_or(0, |p| p.tree.bytes + p.strings.memory());
        self.tree.bytes + self.strings.memory() + pending + self.held.bytes
    }

    pub fn node(&self, id: u64) -> Option<&Node> {
        self.tree.nodes.get(&id)
    }

    pub fn root(&self) -> Option<&Node> {
        self.tree.nodes.get(&self.tree.root)
    }

    pub fn root_id(&self) -> u64 {
        self.tree.root
    }

    pub fn focus(&self) -> Option<u64> {
        self.tree.focus
    }

    /// The seq the next frame must name as its base_seq (a pending
    /// snapshot's parts aside: until its last part the mirror keeps the old
    /// tree and seq).
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The last `Settle` frame's busy flag.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// When the provider sent its last `Settle` frame, in microseconds
    /// since the Unix epoch, if that frame said idle and carried the test
    /// stamp (`Settle.test_sent_unix_us`, test builds only). The stage 4
    /// benchmark times agentd's wake from it.
    pub fn idle_stamp(&self) -> Option<u64> {
        self.idle_stamp
    }

    /// The action descriptors, by index.
    pub fn actions(&self) -> &[Action] {
        &self.tree.actions
    }

    pub fn action(&self, index: u32) -> Option<&Action> {
        self.tree.action(index)
    }

    /// Paths of the files open in the surface (`Snapshot.documents`).
    pub fn documents(&self) -> &[String] {
        &self.tree.documents
    }

    /// How many nodes the tree holds.
    pub fn len(&self) -> usize {
        self.tree.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.nodes.is_empty()
    }

    /// The nodes in reading order (pre-order from the root).
    pub fn iter(&self) -> impl Iterator<Item = &Node> + '_ {
        self.tree
            .walk()
            .into_iter()
            .filter_map(|(id, _, _)| self.tree.nodes.get(&id))
    }

    /// The tree as snapshot parts, by `split_snapshot`. A snapshot is a
    /// resync, so `strings` is cleared first and the parts carry every
    /// string they use. Give the parts seqs with `pap_schema::encode_parts`.
    pub fn to_snapshot(&self, strings: &mut StringTable) -> Vec<Body> {
        strings.clear();
        let nodes = self
            .tree
            .walk()
            .into_iter()
            .map(|(id, _, _)| node_to_pb(&self.tree.nodes[&id], strings))
            .collect();
        let actions = self
            .tree
            .actions
            .iter()
            .map(|a| action_to_pb(a, strings))
            .collect();
        let snap = pb::Snapshot {
            root: self.tree.root,
            nodes,
            focus: self.tree.focus,
            new_strings: strings.take_new(),
            actions,
            more: false,
            documents: self.tree.documents.clone(),
        };
        split_snapshot(snap, MAX_PART_BYTES, MAX_PART_NODES)
    }

    pub(crate) fn tree(&self) -> &Tree {
        &self.tree
    }

    /// A frame that doesn't change the tree still takes its place in the
    /// chain when it names the head as its base, so the next frame can name
    /// it. One that doesn't is applied anyway and moves nothing.
    fn chain(&mut self, h: &Header) {
        if h.seq == 0 {
            return;
        }
        match &mut self.pending {
            Some(p) if p.last == h.base_seq => p.last = h.seq,
            Some(_) => {}
            None if !self.need_snapshot && h.base_seq == self.seq => self.seq = h.seq,
            None => {}
        }
    }

    /// Returns whether the snapshot is complete.
    fn snapshot_part(&mut self, h: &Header, s: &pb::Snapshot) -> Result<bool, MirrorError> {
        if h.seq == 0 {
            return Err(bad("frame seq 0"));
        }
        if h.base_seq == 0 {
            self.pending = Some(Pending {
                tree: Tree::with_root(s.root),
                strings: StringTable::default(),
                last: h.seq,
            });
        } else {
            match &mut self.pending {
                Some(p) if p.last == h.base_seq => p.last = h.seq,
                Some(p) => {
                    return Err(MirrorError::BaseMismatch {
                        have: p.last,
                        got: h.base_seq,
                    });
                }
                None => {
                    return Err(MirrorError::BaseMismatch {
                        have: self.seq,
                        got: h.base_seq,
                    });
                }
            }
        }
        let Some(p) = self.pending.as_mut() else {
            unreachable!("pending is set above");
        };
        if s.root != p.tree.root {
            return Err(bad("a snapshot part names another root"));
        }
        p.strings
            .extend(&s.new_strings)
            .map_err(|e| bad(e.to_string()))?;
        let patches = read_patches(&s.nodes, &p.strings)?;
        let actions = read_actions(&s.actions, &p.strings)?;
        let bytes = p.tree.check_nodes(&patches, true)?;
        p.tree.check_actions(&actions, bytes)?;
        p.tree.commit_nodes(patches, true);
        p.tree.commit_actions(actions);
        p.tree.add_documents(&s.documents);
        if s.more {
            return Ok(false);
        }

        let Some(mut p) = self.pending.take() else {
            unreachable!("pending is set above");
        };
        if !p.tree.nodes.contains_key(&p.tree.root) {
            return Err(bad("the snapshot's root is not among its nodes"));
        }
        p.tree.focus = s.focus.filter(|&f| f != 0);
        p.tree.sweep();
        self.tree = p.tree;
        self.strings = p.strings;
        self.seq = h.seq;
        self.need_snapshot = false;
        Ok(true)
    }

    fn drop_held(&mut self) {
        self.held = Held::default();
    }

    /// One diff frame. Returns true when it was held (`more = true`).
    fn diff_frame(&mut self, h: &Header, d: &pb::Diff) -> Result<bool, MirrorError> {
        if self.held.frames.is_empty() && !d.more {
            return self.apply_diff(h, d, Sweep::IfStructural).map(|()| false);
        }
        if self.pending.is_some() {
            return Err(bad("a diff inside a snapshot's parts"));
        }
        if self.need_snapshot {
            return Err(MirrorError::NeedSnapshot);
        }
        if h.seq == 0 {
            return Err(bad("frame seq 0"));
        }
        match self.held.frames.last() {
            None if h.base_seq != self.seq => {
                return Err(MirrorError::BaseMismatch {
                    have: self.seq,
                    got: h.base_seq,
                });
            }
            Some((last, _)) if h.base_seq != last.seq => return Err(self.resync()),
            _ => {}
        }
        // The held frames together obey the limits of one change.
        let nodes = self.held.nodes + d.upserts.len();
        let bytes = self.held.bytes + held_cost(d);
        if nodes > MAX_NODES
            || bytes > MAX_HELD_BYTES
            || (d.more && self.held.frames.len() >= MAX_HELD_FRAMES)
        {
            return Err(self.resync());
        }
        if d.more {
            self.held.nodes = nodes;
            self.held.bytes = bytes;
            self.held.frames.push((*h, d.clone()));
            return Ok(true);
        }

        // The last frame: apply the batch to a copy, check the tree once,
        // and replace ours only if every frame applied.
        let held = std::mem::take(&mut self.held);
        let mut scratch = Mirror {
            tree: self.tree.clone(),
            seq: self.seq,
            need_snapshot: false,
            busy: self.busy,
            idle_stamp: self.idle_stamp,
            strings: self.strings.clone(),
            pending: None,
            held: Held::default(),
        };
        for (fh, fd) in &held.frames {
            scratch.apply_diff(fh, fd, Sweep::Skip)?;
        }
        scratch.apply_diff(h, d, Sweep::Always)?;
        self.tree = scratch.tree;
        self.strings = scratch.strings;
        self.seq = scratch.seq;
        Ok(false)
    }

    /// Drops the held frames and asks for a snapshot.
    fn resync(&mut self) -> MirrorError {
        self.drop_held();
        self.need_snapshot = true;
        MirrorError::NeedSnapshot
    }

    fn apply_diff(&mut self, h: &Header, d: &pb::Diff, sweep: Sweep) -> Result<(), MirrorError> {
        if self.pending.is_some() {
            return Err(bad("a diff inside a snapshot's parts"));
        }
        if self.need_snapshot {
            return Err(MirrorError::NeedSnapshot);
        }
        if h.base_seq != self.seq {
            return Err(MirrorError::BaseMismatch {
                have: self.seq,
                got: h.base_seq,
            });
        }
        if h.seq == 0 {
            return Err(bad("frame seq 0"));
        }
        self.strings
            .extend(&d.new_strings)
            .map_err(|e| bad(e.to_string()))?;
        let patches = read_patches(&d.upserts, &self.strings)?;
        let actions = read_actions(&d.actions, &self.strings)?;
        if d.removed.contains(&self.tree.root) {
            return Err(bad("a diff removes the root"));
        }
        let bytes = self.tree.check_nodes(&patches, false)?;
        self.tree.check_actions(&actions, bytes)?;

        let structural = !d.removed.is_empty()
            || patches.iter().any(|p| {
                p.children.is_some()
                    || p.relations.is_some()
                    || !self.tree.nodes.contains_key(&p.id)
            });
        self.tree.commit_nodes(patches, false);
        self.tree.commit_actions(actions);
        for id in &d.removed {
            if let Some(n) = self.tree.nodes.remove(id) {
                self.tree.bytes = self.tree.bytes.saturating_sub(n.cost());
            }
        }
        if let Some(f) = d.focus {
            self.tree.focus = (f != 0).then_some(f);
        }
        if sweep == Sweep::Always || (structural && sweep == Sweep::IfStructural) {
            self.tree.sweep();
        } else if sweep == Sweep::IfStructural {
            // All the sweep would find after a change of focus alone.
            self.tree.check_focus();
        }
        self.seq = h.seq;
        Ok(())
    }

    /// Returns false when the delta went into a pending snapshot.
    fn apply_delta(&mut self, h: &Header, d: &pb::TextDelta) -> Result<bool, MirrorError> {
        if h.seq == 0 {
            return Err(bad("frame seq 0"));
        }
        if let Some(p) = &mut self.pending {
            if h.base_seq != p.last {
                return Err(MirrorError::BaseMismatch {
                    have: p.last,
                    got: h.base_seq,
                });
            }
            p.tree.text_delta(d)?;
            p.last = h.seq;
            return Ok(false);
        }
        if self.need_snapshot {
            return Err(MirrorError::NeedSnapshot);
        }
        if h.base_seq != self.seq {
            return Err(MirrorError::BaseMismatch {
                have: self.seq,
                got: h.base_seq,
            });
        }
        self.tree.text_delta(d)?;
        self.seq = h.seq;
        Ok(true)
    }
}

/// The nodes, actions and documents of one tree.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tree {
    pub(crate) nodes: HashMap<u64, Node>,
    pub(crate) root: u64,
    pub(crate) focus: Option<u64>,
    /// Sorted by index, one per index.
    pub(crate) actions: Vec<Action>,
    pub(crate) documents: Vec<String>,
    /// What the tree costs against [`MAX_TREE_BYTES`].
    bytes: usize,
}

impl Tree {
    fn with_root(root: u64) -> Tree {
        Tree {
            root,
            ..Tree::default()
        }
    }

    pub(crate) fn action(&self, index: u32) -> Option<&Action> {
        self.actions
            .binary_search_by_key(&index, |a| a.index)
            .ok()
            .map(|i| &self.actions[i])
    }

    /// Pre-order from the root: `(id, parent, depth)`, each node once. A
    /// node listed under several parents (or twice under one) belongs to the
    /// first that reaches it. Nodes are marked when pushed, so the stack never
    /// holds more entries than there are nodes, whatever the children lists.
    pub(crate) fn walk(&self) -> Vec<(u64, Option<u64>, usize)> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut seen = HashSet::with_capacity(self.nodes.len());
        let mut stack = Vec::new();
        if self.nodes.contains_key(&self.root) {
            seen.insert(self.root);
            stack.push((self.root, None, 0usize));
        }
        let mut kids = Vec::new();
        while let Some((id, parent, depth)) = stack.pop() {
            out.push((id, parent, depth));
            kids.clear();
            for &c in &self.nodes[&id].children {
                if self.nodes.contains_key(&c) && seen.insert(c) {
                    kids.push(c);
                }
            }
            stack.extend(kids.iter().rev().map(|&c| (c, Some(id), depth + 1)));
        }
        out
    }

    /// Makes the tree a real tree: drops nodes the root doesn't reach, keeps
    /// each child only under its first parent and only once, drops relation
    /// and focus ids that name no node, and recounts the bytes.
    fn sweep(&mut self) {
        let order = self.walk();
        if order.len() != self.nodes.len() {
            let keep: HashSet<u64> = order.iter().map(|&(id, _, _)| id).collect();
            self.nodes.retain(|id, _| keep.contains(id));
        }
        let parent_of: HashMap<u64, Option<u64>> =
            order.iter().map(|&(id, parent, _)| (id, parent)).collect();
        for (&id, n) in self.nodes.iter_mut() {
            let mut taken = HashSet::with_capacity(n.children.len());
            n.children
                .retain(|c| parent_of.get(c) == Some(&Some(id)) && taken.insert(*c));
            for r in &mut n.relations {
                r.targets.retain(|t| parent_of.contains_key(t));
            }
            n.relations.retain(|r| !r.targets.is_empty());
        }
        self.check_focus();
        self.recount();
    }

    /// Focus on a node that isn't there is no focus.
    fn check_focus(&mut self) {
        if self.focus.is_some_and(|f| !self.nodes.contains_key(&f)) {
            self.focus = None;
        }
    }

    fn recount(&mut self) {
        self.bytes = self.nodes.values().map(Node::cost).sum::<usize>()
            + self.actions.iter().map(Action::cost).sum::<usize>()
            + self.documents.iter().map(|d| 32 + d.len()).sum::<usize>();
    }

    /// Checks a frame's nodes against the limits; returns the tree's bytes
    /// after them. `full`: each node replaces any node with its id whole (a
    /// snapshot), rather than patching it (a diff).
    fn check_nodes(&self, patches: &[Patch], full: bool) -> Result<usize, MirrorError> {
        let mut seen = HashSet::with_capacity(patches.len());
        let mut added = 0usize;
        let mut bytes = self.bytes;
        for p in patches {
            if !seen.insert(p.id) {
                return Err(bad(format!("node {} twice in one frame", p.id)));
            }
            if let Some(Some(NodeValue::Text(t))) = &p.value
                && t.len() > MAX_VALUE_BYTES
            {
                return Err(bad(format!("a value over {MAX_VALUE_BYTES} bytes")));
            }
            let old = self.nodes.get(&p.id);
            if old.is_none() {
                added += 1;
            }
            let after = p.cost_after(if full { None } else { old });
            bytes = (bytes + after).saturating_sub(old.map_or(0, Node::cost));
        }
        if self.nodes.len() + added > MAX_NODES {
            return Err(bad(format!("a tree over {MAX_NODES} nodes")));
        }
        if bytes > MAX_TREE_BYTES {
            return Err(bad(format!("a tree over {MAX_TREE_BYTES} bytes")));
        }
        Ok(bytes)
    }

    fn commit_nodes(&mut self, patches: Vec<Patch>, full: bool) {
        for p in patches {
            let old = self.nodes.remove(&p.id);
            if let Some(o) = &old {
                self.bytes = self.bytes.saturating_sub(o.cost());
            }
            let mut n = match old {
                Some(o) if !full => o,
                _ => Node::new(p.id, Role::Unknown),
            };
            p.apply_to(&mut n);
            n.normalize();
            self.bytes += n.cost();
            self.nodes.insert(n.id, n);
        }
    }

    /// Checks a frame's actions against the limits, given the tree's bytes
    /// after its nodes.
    fn check_actions(&self, list: &[Action], mut bytes: usize) -> Result<(), MirrorError> {
        let mut seen = HashSet::with_capacity(list.len());
        let mut count = self.actions.len();
        for a in list {
            if !seen.insert(a.index) {
                return Err(bad(format!("action {} twice in one frame", a.index)));
            }
            match self.action(a.index) {
                Some(old) => bytes = (bytes + a.cost()).saturating_sub(old.cost()),
                None => {
                    count += 1;
                    bytes += a.cost();
                }
            }
        }
        if count > MAX_ACTIONS {
            return Err(bad(format!("over {MAX_ACTIONS} actions")));
        }
        if bytes > MAX_TREE_BYTES {
            return Err(bad(format!("a tree over {MAX_TREE_BYTES} bytes")));
        }
        Ok(())
    }

    fn commit_actions(&mut self, list: Vec<Action>) {
        for a in list {
            self.bytes += a.cost();
            match self.actions.binary_search_by_key(&a.index, |x| x.index) {
                Ok(i) => {
                    self.bytes = self.bytes.saturating_sub(self.actions[i].cost());
                    self.actions[i] = a;
                }
                Err(i) => self.actions.insert(i, a),
            }
        }
    }

    /// Documents past [`MAX_DOCUMENTS`] or over 4 KiB are left out.
    fn add_documents(&mut self, docs: &[String]) {
        for d in docs {
            if self.documents.len() >= MAX_DOCUMENTS {
                break;
            }
            if d.len() <= pap_schema::MAX_STRING_BYTES {
                self.bytes += 32 + d.len();
                self.documents.push(d.clone());
            }
        }
    }

    fn text_delta(&mut self, d: &pb::TextDelta) -> Result<(), MirrorError> {
        let Some(n) = self.nodes.get_mut(&d.node) else {
            return Err(bad(format!(
                "text delta for node {}, which is not there",
                d.node
            )));
        };
        if n.is_secure() {
            // A secure node never holds its value; the edit is dropped.
            return Ok(());
        }
        let (a, b, len) = {
            let cur = match &n.value {
                None => "",
                Some(NodeValue::Text(t)) => t.as_str(),
                Some(NodeValue::Number(_)) => return Err(bad("text delta on a number value")),
            };
            let (a, b) = byte_range(cur, d.start, d.delete_len)
                .ok_or_else(|| bad("text delta outside the value"))?;
            (a, b, cur.len())
        };
        let new_len = len - (b - a) + d.insert.len();
        if new_len > MAX_VALUE_BYTES {
            return Err(bad(format!("a value over {MAX_VALUE_BYTES} bytes")));
        }
        let new_bytes = (self.bytes + d.insert.len()).saturating_sub(b - a);
        if new_bytes > MAX_TREE_BYTES {
            return Err(bad(format!("a tree over {MAX_TREE_BYTES} bytes")));
        }
        let mut t = match n.value.take() {
            Some(NodeValue::Text(t)) => t,
            _ => String::new(),
        };
        t.replace_range(a..b, &d.insert);
        // An edit that completes a card number hides it, as a whole value
        // does (`Node::normalize`).
        let hidden = match crate::hide_card_numbers(&t) {
            std::borrow::Cow::Owned(h) => Some(h),
            std::borrow::Cow::Borrowed(_) => None,
        };
        if let Some(h) = hidden {
            t = h;
        }
        // Hiding keeps the code points; digits of other scripts become one
        // byte each, so the tree's bytes follow the value as it is kept.
        let new_bytes = new_bytes.saturating_sub(new_len - t.len());
        n.value = Some(NodeValue::Text(t));
        self.bytes = new_bytes;
        Ok(())
    }
}

/// The byte range of `len` code points from code point `start` in `s`, or
/// `None` if it runs past the end.
fn byte_range(s: &str, start: u32, len: u32) -> Option<(usize, usize)> {
    let start = u64::from(start);
    let end = start + u64::from(len);
    let (mut a, mut b) = (None, None);
    let mut i = 0u64;
    for (pos, _) in s.char_indices() {
        if i == start {
            a = Some(pos);
        }
        if i == end {
            b = Some(pos);
            break;
        }
        i += 1;
    }
    if b.is_none() {
        // The loop ran to the end: i is the length in code points.
        if a.is_none() && start == i {
            a = Some(s.len());
        }
        if end == i {
            b = Some(s.len());
        }
    }
    Some((a?, b?))
}

/// A node from a frame with its refs resolved: `Some` for each field the
/// frame carries.
#[derive(Debug, Default)]
struct Patch {
    id: u64,
    key: Option<Option<String>>,
    role: Option<Role>,
    role_raw: Option<Option<String>>,
    name: Option<String>,
    description: Option<String>,
    value: Option<Option<NodeValue>>,
    states: Option<States>,
    bounds: Option<Option<RectI>>,
    children: Option<Vec<u64>>,
    actions: Option<Vec<u32>>,
    relations: Option<Vec<Relation>>,
    text: Option<Option<TextInfo>>,
    row_count: Option<Option<u32>>,
    site: Option<Option<String>>,
}

/// The string behind a ref; `None` for 0. A ref past the table is an error.
fn string(strings: &StringTable, r: u32) -> Result<Option<String>, MirrorError> {
    if r == 0 {
        return Ok(None);
    }
    strings
        .get(r)
        .map(|s| Some(s.to_owned()))
        .ok_or_else(|| bad(format!("string ref {r} was never sent")))
}

fn read_patches(nodes: &[pb::Node], strings: &StringTable) -> Result<Vec<Patch>, MirrorError> {
    nodes.iter().map(|n| Patch::read(n, strings)).collect()
}

fn read_actions(
    list: &[pb::ActionDescriptor],
    strings: &StringTable,
) -> Result<Vec<Action>, MirrorError> {
    list.iter()
        // Index 0 names no action (standard verbs are 1-9, app verbs 100+).
        .filter(|a| a.index != 0)
        .map(|a| {
            let mut act = Action {
                index: a.index,
                id: a.id.clone(),
                label: string(strings, a.label_ref)?.unwrap_or_default(),
                params: a.params.clone(),
                risk: Risk::from_pb(a.risk),
                undo: UndoKind::from_pb(a.undo),
                shortcut: a.shortcut.clone(),
            };
            act.normalize();
            Ok(act)
        })
        .collect()
}

impl Patch {
    fn read(n: &pb::Node, strings: &StringTable) -> Result<Patch, MirrorError> {
        if n.id == 0 {
            return Err(bad("node id 0"));
        }
        let s = |r: u32| string(strings, r);
        Ok(Patch {
            id: n.id,
            key: n.key_ref.map(s).transpose()?,
            role: n.role.map(|r| Role::try_from(r).unwrap_or(Role::Unknown)),
            role_raw: n.role_raw_ref.map(s).transpose()?,
            name: n
                .name_ref
                .map(s)
                .transpose()?
                .map(Option::unwrap_or_default),
            description: n
                .description_ref
                .map(s)
                .transpose()?
                .map(Option::unwrap_or_default),
            value: n.value.as_ref().map(|v| match &v.kind {
                None => None,
                Some(pb::value::Kind::Text(t)) => Some(NodeValue::Text(t.clone())),
                Some(pb::value::Kind::Number(x)) => Some(NodeValue::Number(*x)),
            }),
            states: n.states.map(States::from_bits_truncate),
            bounds: n.bounds.map(|r| {
                let r = RectI {
                    x: r.x,
                    y: r.y,
                    w: r.w.max(0),
                    h: r.h.max(0),
                };
                (r != RectI::default()).then_some(r)
            }),
            children: n.children.as_ref().map(|c| c.ids.clone()),
            actions: n.actions.as_ref().map(|a| a.values.clone()),
            relations: n.relations.as_ref().map(|rl| {
                rl.relations
                    .iter()
                    .filter_map(|r| match RelationKind::try_from(r.kind) {
                        Ok(kind) if kind != RelationKind::Unspecified => Some(Relation {
                            kind,
                            targets: r.targets.clone(),
                        }),
                        _ => None,
                    })
                    .collect()
            }),
            text: n
                .text
                .as_ref()
                .map(|t| (*t != TextInfo::default()).then(|| t.clone())),
            row_count: n.row_count.map(|c| (c != 0).then_some(c)),
            site: n.site_ref.map(s).transpose()?,
        })
    }

    /// What the node costs after this patch is applied to `old` (or to an
    /// empty node). Normalizing only makes it smaller.
    fn cost_after(&self, old: Option<&Node>) -> usize {
        fn pick<P>(
            p: &Option<P>,
            old: Option<&Node>,
            fp: fn(&P) -> usize,
            fo: fn(&Node) -> usize,
        ) -> usize {
            match p {
                Some(v) => fp(v),
                None => old.map_or(0, fo),
            }
        }
        NODE_OVERHEAD
            + pick(&self.key, old, opt_str_cost, |o| opt_str_cost(&o.key))
            + pick(&self.role_raw, old, opt_str_cost, |o| {
                opt_str_cost(&o.role_raw)
            })
            + pick(&self.site, old, opt_str_cost, |o| opt_str_cost(&o.site))
            + pick(&self.name, old, String::len, |o| o.name.len())
            + pick(&self.description, old, String::len, |o| o.description.len())
            + pick(&self.value, old, value_cost, |o| value_cost(&o.value))
            + pick(
                &self.children,
                old,
                |c| ids_cost(c),
                |o| ids_cost(&o.children),
            )
            + pick(
                &self.actions,
                old,
                |a| u32s_cost(a),
                |o| u32s_cost(&o.actions),
            )
            + pick(
                &self.relations,
                old,
                |r| relations_cost(r),
                |o| relations_cost(&o.relations),
            )
            + pick(&self.text, old, text_cost, |o| text_cost(&o.text))
    }

    fn apply_to(self, n: &mut Node) {
        if let Some(v) = self.key {
            n.key = v;
        }
        if let Some(v) = self.role {
            n.role = v;
        }
        if let Some(v) = self.role_raw {
            n.role_raw = v;
        }
        if let Some(v) = self.name {
            n.name = v;
        }
        if let Some(v) = self.description {
            n.description = v;
        }
        if let Some(v) = self.value {
            n.value = v;
        }
        if let Some(v) = self.states {
            n.states = v;
        }
        if let Some(v) = self.bounds {
            n.bounds = v;
        }
        if let Some(v) = self.children {
            n.children = v;
        }
        if let Some(v) = self.actions {
            n.actions = v;
        }
        if let Some(v) = self.relations {
            n.relations = v;
        }
        if let Some(v) = self.text {
            n.text = v;
        }
        if let Some(v) = self.row_count {
            n.row_count = v;
        }
        if let Some(v) = self.site {
            n.site = v;
        }
    }
}
