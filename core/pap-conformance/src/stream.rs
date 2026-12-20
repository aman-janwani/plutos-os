//! What the checker learns from a provider's frames.
//!
//! [`Stream`] takes every frame read from the provider's ring and keeps a
//! `pap_tree::Mirror` of it, as the helper does. On the way it checks the
//! rules that hold for every frame, whatever the scenario (frames apply in
//! order, an upsert carries only what changed, a secure node never carries
//! its value, an id never comes back for the life of the surface, a snapshot is
//! the next thing after a drop), and notes what the scenarios ask about
//! later (invoke results, text deltas, snapshots, the names of the target's
//! keyed nodes at each seq).

use std::collections::{HashMap, HashSet};

use pap_schema::{Body, LONG_VALUE_BYTES, MAX_PART_BYTES, StringTable, decode_frame, pb, states};
use pap_tree::{Mirror, Node, NodeValue, RectI, Relation, RelationKind, Role, States};

use crate::scenarios::{APPLY, IDS, OVERFLOW, SECRET, SECURE, UNOBSERVED, UPSERTS, Verdict, keys};

/// The rules every frame is held to, by the scenario a break fails.
#[derive(Debug, Default)]
struct Faults(HashMap<&'static str, Vec<String>>);

impl Faults {
    fn add(&mut self, scenario: &'static str, what: String) {
        let list = self.0.entry(scenario).or_default();
        // The first few say enough.
        if list.len() < 5 {
            list.push(what);
        }
    }

    fn verdict(&self, scenario: &'static str) -> Verdict {
        match self.0.get(scenario) {
            Some(list) if !list.is_empty() => Err(list.join("; ")),
            _ => Ok(()),
        }
    }
}

/// One snapshot's part sequence as it came.
#[derive(Debug, Clone, Default)]
pub struct SnapshotSeen {
    pub first_seq: u64,
    pub last_seq: u64,
    /// Frames in the sequence: parts and text deltas.
    pub frames: usize,
    pub deltas: usize,
    /// Nodes whose value came inline though it is over LONG_VALUE_BYTES.
    pub inline_long: Vec<u64>,
}

/// Everything read from the provider's ring.
#[derive(Debug)]
pub struct Stream {
    pub mirror: Mirror,
    /// The stream's string table, as the provider builds it, and the one a
    /// snapshot under way builds.
    strings: StringTable,
    pending_strings: Option<StringTable>,
    /// After a resync: frames are skipped until a snapshot's first part.
    skipping: bool,
    /// The resync was a dropped frame: frames written before the drop still
    /// follow on from the last applied seq, and the first that doesn't must
    /// start a snapshot (the provider "writes a full snapshot on its next
    /// commit", spec, Data plane).
    dropped: bool,
    pub resyncs: usize,
    /// Observed: frames may come. Not observed: none may, once `quiet_from`
    /// (the grace for frames already on their way) has passed.
    observed: bool,
    quiet_from: Option<u64>,
    now_ms: u64,
    /// The first tree frame after being observed must start a snapshot.
    expect_snapshot: bool,
    current: Option<SnapshotSeen>,
    pub snapshots: Vec<SnapshotSeen>,
    pub diffs_applied: usize,
    pub results: HashMap<u64, pb::InvokeResult>,
    /// Text deltas outside snapshots: (seq, node).
    pub text_deltas: Vec<(u64, u64)>,
    /// Diff upserts that carried a value: (seq, node).
    pub value_upserts: Vec<(u64, u64)>,
    /// Ids in the tree now, and every id the tree has had since observed.
    live: HashSet<u64>,
    pub ever: HashSet<u64>,
    /// The name of each watched key after each change: key -> (seq, name).
    pub names: HashMap<&'static str, Vec<(u64, String)>>,
    faults: Faults,
}

const WATCHED: [&str; 5] = [
    keys::COUNT,
    keys::TICK,
    keys::STATUS,
    keys::LABEL,
    keys::ITEM,
];

impl Default for Stream {
    fn default() -> Self {
        Stream::new()
    }
}

impl Stream {
    pub fn new() -> Stream {
        Stream {
            mirror: Mirror::new(),
            strings: StringTable::default(),
            pending_strings: None,
            skipping: false,
            dropped: false,
            resyncs: 0,
            observed: false,
            quiet_from: Some(0),
            now_ms: 0,
            expect_snapshot: true,
            current: None,
            snapshots: Vec::new(),
            diffs_applied: 0,
            results: HashMap::new(),
            text_deltas: Vec::new(),
            value_upserts: Vec::new(),
            live: HashSet::new(),
            ever: HashSet::new(),
            names: HashMap::new(),
            faults: Faults::default(),
        }
    }

    /// The clock frames are judged by (ms).
    pub fn set_now(&mut self, ms: u64) {
        self.now_ms = ms;
    }

    /// The scene is observed (again): a new stream starts with a snapshot.
    /// Ids are still judged against every id the run has seen: a provider
    /// keeps them for the life of its surface (spec, Node).
    pub fn observed(&mut self) {
        self.observed = true;
        self.quiet_from = None;
        self.expect_snapshot = true;
    }

    /// Not observed from now: after `grace` ms no frame may come.
    pub fn unobserved(&mut self, grace: u64) {
        self.observed = false;
        self.quiet_from = Some(self.now_ms + grace);
    }

    /// The ring said a frame was dropped: start again at the next snapshot.
    pub fn resync(&mut self) {
        self.resyncs += 1;
        self.restart();
        self.dropped = true;
    }

    /// A frame was lost on the way (the web route, Task 44g: there is no
    /// ring, and the reader itself asks for a snapshot): every frame is
    /// skipped until a snapshot's first part, and none of them is a fault.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn lost(&mut self) {
        self.resyncs += 1;
        self.restart();
        self.dropped = false;
    }

    /// A fault found outside the frames (the web route reads the messages
    /// around them too).
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn add_fault(&mut self, scenario: &'static str, what: String) {
        self.faults.add(scenario, what);
    }

    /// Skips every frame until a snapshot's first part.
    fn restart(&mut self) {
        self.skipping = true;
        self.current = None;
        self.pending_strings = None;
    }

    /// The node keyed `key` in the tree now.
    pub fn key(&self, key: &str) -> Option<&Node> {
        self.mirror.iter().find(|n| n.key.as_deref() == Some(key))
    }

    pub fn name(&self, key: &str) -> Option<String> {
        self.key(key).map(|n| n.name.clone())
    }

    /// The name `key` had in the tree at `seq` (its last change at or
    /// before it).
    pub fn name_at(&self, key: &str, seq: u64) -> Option<&str> {
        self.names
            .get(key)?
            .iter()
            .rev()
            .find(|(s, _)| *s <= seq)
            .map(|(_, n)| n.as_str())
    }

    /// The index of the app verb `id`, if the surface describes it.
    pub fn verb(&self, id: &str) -> Option<u32> {
        self.mirror
            .actions()
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.index)
    }

    pub fn fault(&self, scenario: &'static str) -> Verdict {
        self.faults.verdict(scenario)
    }

    /// Takes one frame as read from the ring.
    pub fn ingest(&mut self, bytes: &[u8]) {
        if !self.observed && self.quiet_from.is_some_and(|t| self.now_ms >= t) {
            self.faults.add(
                UNOBSERVED,
                format!(
                    "a frame of {} bytes came while nobody observed the window",
                    bytes.len()
                ),
            );
        }
        if contains(bytes, SECRET.as_bytes()) {
            self.faults.add(
                SECURE,
                "a frame carries the text of the secure field".to_string(),
            );
        }
        let f = match decode_frame(bytes, MAX_PART_BYTES) {
            Ok(f) => f,
            Err(e) => {
                self.faults
                    .add(APPLY, format!("a frame does not decode: {e}"));
                self.restart();
                return;
            }
        };
        let (seq, base) = (f.header.seq, f.header.base_seq);
        // Answers count wherever they come: they are not tree frames.
        if let Body::InvokeResult(r) = &f.body {
            self.results.insert(r.request_id, r.clone());
        }
        let first_part = matches!(f.body, Body::Snapshot(_)) && base == 0;
        let tree_frame = matches!(
            f.body,
            Body::Snapshot(_) | Body::Diff(_) | Body::TextDelta(_)
        );
        if self.skipping {
            if first_part {
                self.skipping = false;
                self.dropped = false;
            } else if self.dropped && base != 0 && base == self.mirror.seq() {
                // Written before the drop: it follows on, and applies.
            } else {
                if self.dropped {
                    self.faults.add(
                        OVERFLOW,
                        format!(
                            "after a dropped frame, frame {seq} (base {base}) came before any snapshot"
                        ),
                    );
                    self.dropped = false;
                }
                return;
            }
        }
        if self.expect_snapshot && tree_frame {
            self.expect_snapshot = false;
            if !first_part {
                self.faults.add(
                    APPLY,
                    format!(
                        "frame {seq}, the first after being observed, does not start a snapshot"
                    ),
                );
            }
        }
        self.check(&f);
        match self.mirror.apply(&f) {
            Ok(applied) => {
                if matches!(f.body, Body::Diff(_)) && applied.complete {
                    self.diffs_applied += 1;
                }
                if let Body::Snapshot(s) = &f.body
                    && !s.more
                    && let Some(mut snap) = self.current.take()
                {
                    snap.last_seq = seq;
                    self.snapshots.push(snap);
                }
                if tree_frame && applied.complete {
                    self.changed(seq);
                }
            }
            Err(e) => {
                self.faults.add(
                    APPLY,
                    format!("frame {seq} (base {base}) did not apply: {e}"),
                );
                // What follows can't be trusted until the next snapshot.
                self.restart();
            }
        }
    }

    /// The rules checked on the frame as sent, before the mirror takes it
    /// (it drops a secure value, so it can't tell).
    fn check(&mut self, f: &pap_schema::Frame) {
        let seq = f.header.seq;
        match &f.body {
            Body::Snapshot(s) => {
                if f.header.base_seq == 0 {
                    self.current = Some(SnapshotSeen {
                        first_seq: seq,
                        ..SnapshotSeen::default()
                    });
                    self.pending_strings = Some(StringTable::default());
                }
                if let Some(cur) = self.current.as_mut() {
                    cur.frames += 1;
                }
                for n in &s.nodes {
                    if is_secure_pb(n, None) && has_value(n) {
                        self.faults.add(
                            SECURE,
                            format!("snapshot frame {seq} sends secure node {}'s value", n.id),
                        );
                    }
                    if let Some(pb::value::Kind::Text(t)) =
                        n.value.as_ref().and_then(|v| v.kind.as_ref())
                        && t.len() > LONG_VALUE_BYTES
                        && let Some(cur) = self.current.as_mut()
                    {
                        cur.inline_long.push(n.id);
                    }
                }
                if let Some(table) = self.pending_strings.as_mut()
                    && table.extend(&s.new_strings).is_err()
                {
                    self.pending_strings = None;
                }
                if !s.more
                    && let Some(table) = self.pending_strings.take()
                {
                    self.strings = table;
                }
            }
            Body::Diff(d) => {
                let mut table = self.strings.clone();
                if table.extend(&d.new_strings).is_err() {
                    return;
                }
                for up in &d.upserts {
                    let old = self.mirror.node(up.id);
                    if is_secure_pb(up, old) && has_value(up) {
                        self.faults.add(
                            SECURE,
                            format!("diff frame {seq} sends secure node {}'s value", up.id),
                        );
                    }
                    if up.value.is_some() {
                        self.value_upserts.push((seq, up.id));
                    }
                    if let Some(old) = old {
                        for field in unchanged_fields(up, old, &table) {
                            self.faults.add(
                                UPSERTS,
                                format!(
                                    "diff frame {seq} resends node {}'s unchanged {field}",
                                    up.id
                                ),
                            );
                        }
                    }
                }
                self.strings = table;
            }
            Body::TextDelta(t) => {
                if let Some(cur) = self.current.as_mut() {
                    cur.frames += 1;
                    cur.deltas += 1;
                } else {
                    self.text_deltas.push((seq, t.node));
                }
                if self.mirror.node(t.node).is_some_and(Node::is_secure) {
                    self.faults.add(
                        SECURE,
                        format!("text delta {seq} edits secure node {}", t.node),
                    );
                }
            }
            _ => {}
        }
    }

    /// The tree changed at `seq`: ids and watched names.
    fn changed(&mut self, seq: u64) {
        let now: HashSet<u64> = self.mirror.iter().map(|n| n.id).collect();
        for id in now.difference(&self.live) {
            if self.ever.contains(id) {
                self.faults.add(
                    IDS,
                    format!("id {id} came back at frame {seq} after it went"),
                );
            }
        }
        self.ever.extend(now.iter().copied());
        self.live = now;
        for key in WATCHED {
            let name = self.name(key).unwrap_or_default();
            let list = self.names.entry(key).or_default();
            if list.last().is_none_or(|(_, n)| *n != name) {
                list.push((seq, name));
            }
        }
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// A node whose value must never be sent: the secure bit or a password
/// input, as the upsert says it or, where it says nothing, as it was.
fn is_secure_pb(n: &pb::Node, old: Option<&Node>) -> bool {
    let secure_bit = match n.states {
        Some(s) => s & states::SECURE != 0,
        None => old.is_some_and(|o| o.states.contains(States::SECURE)),
    };
    let password = match n.role {
        Some(r) => r == Role::PasswordInput as i32,
        None => old.is_some_and(|o| o.role == Role::PasswordInput),
    };
    secure_bit || password
}

fn has_value(n: &pb::Node) -> bool {
    n.value.as_ref().is_some_and(|v| v.kind.is_some())
}

/// The fields an upsert carries with the value they already had: a diff
/// must carry only what changed. Refs are read with `strings` (the table
/// with the frame's new strings in it); a ref it doesn't hold is left to
/// the mirror to refuse.
pub fn unchanged_fields(up: &pb::Node, old: &Node, strings: &StringTable) -> Vec<&'static str> {
    let text = |r: u32| -> Option<Option<String>> {
        if r == 0 {
            return Some(None);
        }
        strings
            .get(r)
            .map(|s| (!s.is_empty()).then(|| s.to_string()))
    };
    let mut same = Vec::new();
    if let Some(r) = up.key_ref
        && text(r).is_some_and(|k| k == old.key)
    {
        same.push("key");
    }
    if let Some(r) = up.role
        && Role::try_from(r).unwrap_or(Role::Unknown) == old.role
    {
        same.push("role");
    }
    if let Some(r) = up.role_raw_ref
        && text(r).is_some_and(|k| k == old.role_raw)
    {
        same.push("raw role");
    }
    if let Some(r) = up.name_ref
        && text(r).is_some_and(|k| k.unwrap_or_default() == old.name)
    {
        same.push("name");
    }
    if let Some(r) = up.description_ref
        && text(r).is_some_and(|k| k.unwrap_or_default() == old.description)
    {
        same.push("description");
    }
    if let Some(v) = &up.value
        && !old.is_secure()
    {
        let v = match &v.kind {
            None => None,
            Some(pb::value::Kind::Text(t)) => Some(NodeValue::Text(t.clone())),
            Some(pb::value::Kind::Number(x)) => Some(NodeValue::Number(*x)),
        };
        if v == old.value {
            same.push("value");
        }
    }
    if let Some(s) = up.states
        && States::from_bits_truncate(s) == old.states
    {
        same.push("states");
    }
    if let Some(b) = up.bounds {
        let r = RectI {
            x: b.x,
            y: b.y,
            w: b.w.max(0),
            h: b.h.max(0),
        };
        if (r != RectI::default()).then_some(r) == old.bounds {
            same.push("bounds");
        }
    }
    if let Some(c) = &up.children
        && c.ids == old.children
    {
        same.push("children");
    }
    if let Some(a) = &up.actions
        && a.values == old.actions
    {
        same.push("actions");
    }
    if let Some(rl) = &up.relations {
        let rel: Vec<Relation> = rl
            .relations
            .iter()
            .filter_map(|r| match RelationKind::try_from(r.kind) {
                Ok(kind) if kind != RelationKind::Unspecified => Some(Relation {
                    kind,
                    targets: r.targets.clone(),
                }),
                _ => None,
            })
            .collect();
        if rel == old.relations {
            same.push("relations");
        }
    }
    if let Some(t) = &up.text
        && !old.is_secure()
        && (*t != pb::TextInfo::default()).then(|| t.clone()) == old.text
    {
        same.push("text info");
    }
    if let Some(c) = up.row_count
        && (c != 0).then_some(c) == old.row_count
    {
        same.push("row count");
    }
    same
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenarios::{first_difference, long_value};
    use pap_schema::encode_frame;
    use pap_tree::diff;

    fn tree(name: &str, value: &str) -> Mirror {
        let nodes = vec![
            Node {
                children: vec![2, 3],
                ..Node::new(1, Role::Window)
            },
            Node {
                name: name.into(),
                key: Some(keys::LABEL.into()),
                bounds: Some(RectI {
                    x: 1,
                    y: 2,
                    w: 30,
                    h: 10,
                }),
                ..Node::new(2, Role::Label)
            },
            Node {
                states: States::SECURE,
                key: Some(keys::SECRET.into()),
                value: Some(NodeValue::Text(value.into())),
                ..Node::new(3, Role::TextInput)
            },
        ];
        Mirror::from_tree(0, 1, nodes, None)
    }

    /// A stream that has read `m`'s snapshot at seqs from 1.
    fn read(m: &Mirror, strings: &mut StringTable) -> (Stream, u64) {
        let mut s = Stream::new();
        s.observed();
        let frames = pap_schema::encode_parts(1, &m.to_snapshot(strings));
        let n = frames.len() as u64;
        for f in frames {
            s.ingest(&f);
        }
        (s, n)
    }

    #[test]
    fn a_diff_of_one_name_is_clean() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        let d = diff(&a, &tree("label B", ""), &mut strings);
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(d)));
        assert_eq!(s.name(keys::LABEL).as_deref(), Some("label B"));
        assert_eq!(s.fault(UPSERTS), Ok(()));
        assert_eq!(s.fault(APPLY), Ok(()));
        assert_eq!(s.diffs_applied, 1);
    }

    #[test]
    fn an_unchanged_field_resent_is_a_fault() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        let mut d = diff(&a, &tree("label B", ""), &mut strings);
        d.upserts[0].role = Some(Role::Label as i32);
        d.upserts[0].bounds = Some(pb::Rect {
            x: 1,
            y: 2,
            w: 30,
            h: 10,
        });
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(d)));
        let why = s.fault(UPSERTS).unwrap_err();
        assert!(
            why.contains("unchanged role") && why.contains("unchanged bounds"),
            "{why}"
        );
    }

    #[test]
    fn a_secure_value_on_the_wire_is_a_fault_though_the_mirror_drops_it() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        assert_eq!(s.fault(SECURE), Ok(()));
        let d = pb::Diff {
            upserts: vec![pb::Node {
                id: 3,
                value: Some(pb::Value {
                    kind: Some(pb::value::Kind::Text(SECRET.into())),
                }),
                ..pb::Node::default()
            }],
            ..pb::Diff::default()
        };
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(d)));
        let why = s.fault(SECURE).unwrap_err();
        assert!(why.contains("secure node 3's value"), "{why}");
        assert!(why.contains("text of the secure field"), "{why}");
        assert_eq!(s.mirror.node(3).and_then(|n| n.value.clone()), None);
    }

    #[test]
    fn a_frame_on_a_gap_fails_apply_and_waits_for_a_snapshot() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        let d = diff(&a, &tree("label B", ""), &mut strings);
        s.ingest(&encode_frame(seq + 2, seq + 1, &Body::Diff(d)));
        assert!(s.fault(APPLY).unwrap_err().contains("did not apply"));
        assert_eq!(s.name(keys::LABEL).as_deref(), Some("label A"));
    }

    #[test]
    fn after_a_drop_the_first_frame_that_does_not_follow_on_must_be_a_snapshot() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        s.resync();
        // Written before the drop: it follows on and applies.
        let d = diff(&a, &tree("label B", ""), &mut strings);
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(d)));
        assert_eq!(s.name(keys::LABEL).as_deref(), Some("label B"));
        assert_eq!(s.fault(OVERFLOW), Ok(()));
        // Frame seq + 2 was dropped; seq + 3 is a diff on it, not a snapshot.
        let d = diff(&tree("label C", ""), &tree("label D", ""), &mut strings);
        s.ingest(&encode_frame(seq + 3, seq + 2, &Body::Diff(d)));
        assert!(
            s.fault(OVERFLOW)
                .unwrap_err()
                .contains("before any snapshot")
        );
        assert_eq!(s.fault(APPLY), Ok(()), "a skipped frame is not applied");
    }

    #[test]
    fn after_a_drop_a_snapshot_is_what_comes() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        s.resync();
        let parts = tree("label E", "").to_snapshot(&mut strings);
        for f in pap_schema::encode_parts(seq + 5, &parts) {
            s.ingest(&f);
        }
        assert_eq!(s.name(keys::LABEL).as_deref(), Some("label E"));
        assert_eq!(s.fault(OVERFLOW), Ok(()));
        assert_eq!(s.snapshots.len(), 2);
    }

    #[test]
    fn frames_while_unobserved_are_a_fault_after_the_grace() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        s.set_now(1_000);
        s.unobserved(500);
        let d = diff(&a, &tree("label B", ""), &mut strings);
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(d)));
        assert_eq!(s.fault(UNOBSERVED), Ok(()), "still in the grace");
        s.set_now(1_600);
        let d = diff(&tree("label B", ""), &tree("label C", ""), &mut strings);
        s.ingest(&encode_frame(seq + 2, seq + 1, &Body::Diff(d)));
        assert!(s.fault(UNOBSERVED).is_err());
    }

    #[test]
    fn an_id_that_comes_back_is_a_fault() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        let gone = pb::Diff {
            removed: vec![2],
            upserts: vec![pb::Node {
                id: 1,
                children: Some(pb::IdList { ids: vec![3] }),
                ..pb::Node::default()
            }],
            ..pb::Diff::default()
        };
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(gone)));
        assert_eq!(s.fault(IDS), Ok(()));
        let back = pb::Diff {
            upserts: vec![
                pb::Node {
                    id: 1,
                    children: Some(pb::IdList { ids: vec![2, 3] }),
                    ..pb::Node::default()
                },
                pb::Node {
                    id: 2,
                    role: Some(Role::Label as i32),
                    ..pb::Node::default()
                },
            ],
            ..pb::Diff::default()
        };
        s.ingest(&encode_frame(seq + 2, seq + 1, &Body::Diff(back)));
        assert!(s.fault(IDS).unwrap_err().contains("id 2 came back"));
    }

    /// A provider keeps its ids for the life of its surface, across
    /// observations too: an id that left before an unsubscribe never comes
    /// back after the next subscribe.
    #[test]
    fn ids_are_judged_across_observations() {
        let mut strings = StringTable::default();
        let a = tree("label A", "");
        let (mut s, seq) = read(&a, &mut strings);
        let gone = pb::Diff {
            removed: vec![2],
            upserts: vec![pb::Node {
                id: 1,
                children: Some(pb::IdList { ids: vec![3] }),
                ..pb::Node::default()
            }],
            ..pb::Diff::default()
        };
        s.ingest(&encode_frame(seq + 1, seq, &Body::Diff(gone)));
        s.unobserved(0);
        s.observed();
        // Observed again, the provider gives id 2 to a node once more.
        for f in pap_schema::encode_parts(seq + 2, &a.to_snapshot(&mut strings)) {
            s.ingest(&f);
        }
        assert!(s.fault(IDS).unwrap_err().contains("id 2 came back"));
    }

    #[test]
    fn a_long_value_comes_as_deltas_in_the_parts() {
        let mut nodes = tree("label A", "").iter().cloned().collect::<Vec<_>>();
        nodes[0].children.push(9);
        nodes.push(Node {
            key: Some(keys::LONG.into()),
            value: Some(NodeValue::Text(long_value())),
            ..Node::new(9, Role::MultilineTextInput)
        });
        let m = Mirror::from_tree(0, 1, nodes, None);
        let mut strings = StringTable::default();
        let (s, _) = read(&m, &mut strings);
        let snap = &s.snapshots[0];
        assert!(snap.frames >= 2 && snap.deltas >= 1, "{snap:?}");
        assert!(snap.inline_long.is_empty());
        assert_eq!(
            s.key(keys::LONG).and_then(|n| n.value_text().map(str::len)),
            Some(36_000)
        );
    }

    #[test]
    fn the_long_value_is_over_the_limit() {
        assert!(long_value().len() > LONG_VALUE_BYTES);
        assert_eq!(long_value().len(), 36_000);
    }

    #[test]
    fn the_long_value_is_held_as_sent_and_a_hidden_digit_still_counts() {
        // conf.long is a list of numbers, never a card number: a mirror
        // holds it as sent (a run of more than 23 digits, a card and its
        // code, is never looked at for a card number).
        let sent = long_value();
        let n = Node {
            value: Some(NodeValue::Text(sent.clone())),
            ..Node::new(2, Role::TextInput)
        };
        let root = Node {
            children: vec![2],
            ..Node::new(1, Role::Window)
        };
        let m = Mirror::from_tree(0, 1, vec![root, n], None);
        let held = m.node(2).and_then(Node::value_text).unwrap().to_string();
        assert_eq!(held, sent);
        assert_eq!(first_difference(&held, &sent), None);
        // Were a digit hidden, a `*` for it would still count as that digit.
        let starred = format!("*{}", &sent[1..]);
        assert_eq!(first_difference(&starred, &sent), None);
        // Anything else differs, where it does.
        let mut wrong: Vec<char> = sent.chars().collect();
        wrong[7] = '9';
        let wrong: String = wrong.into_iter().collect();
        assert_eq!(first_difference(&wrong, &sent), Some(7));
        assert_eq!(first_difference(&sent.replace(' ', "*"), &sent), Some(5));
        assert_eq!(
            first_difference(&sent[..sent.len() - 1], &sent),
            Some(35_999)
        );
        assert_eq!(first_difference(&format!("{sent}0"), &sent), Some(36_000));
    }
}
