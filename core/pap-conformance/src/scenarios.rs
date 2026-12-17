//! The scenarios, and what the checker learns from a provider's frames.
//!
//! [`Stream`] takes every frame read from the provider's ring and keeps a
//! `pap_tree::Mirror` of it, as the helper does. On the way it checks the
//! rules that hold for every frame, whatever the scenario (frames apply in
//! order, an upsert carries only what changed, a secure node never carries
//! its value, an id never comes back), and notes what the scenarios ask
//! about later (invoke results, text deltas, snapshots, the names of the
//! target's keyed nodes at each seq).
//!
//! [`run`] drives one provider through the scenarios with a [`Driver`] (the
//! Wayland side, in `main.rs`). It needs nothing but PAP from the provider:
//! everything it makes happen, it asks for with invokes of the target's app
//! verbs (README.md, "The target").

use std::collections::{HashMap, HashSet};

use pap_schema::{Body, LONG_VALUE_BYTES, MAX_PART_BYTES, StringTable, decode_frame, pb, states};
use pap_tree::{Mirror, Node, NodeValue, RectI, Relation, RelationKind, Role, States};

/// Every scenario, in the order the report lists them.
pub const SCENARIOS: [&str; 13] = [
    HELLO,
    APPLY,
    UPSERTS,
    TEXT,
    PARTS,
    OVERFLOW,
    SECURE,
    PRESS,
    LATE,
    UNKNOWN_VERB,
    UNOBSERVED,
    IDS,
    ROLE,
];

pub const HELLO: &str = "hello_lists_features";
pub const APPLY: &str = "snapshot_then_diffs_apply_cleanly";
pub const UPSERTS: &str = "upserts_carry_only_changed_fields";
pub const TEXT: &str = "text_delta_matches_value";
pub const PARTS: &str = "snapshot_parts_complete";
pub const OVERFLOW: &str = "overflow_sets_resync_and_next_commit_is_snapshot";
pub const SECURE: &str = "secure_nodes_have_no_value";
pub const PRESS: &str = "invoke_press_returns_done_with_result_seq";
pub const LATE: &str = "late_invoke_is_refused_late_and_not_run";
pub const UNKNOWN_VERB: &str = "unknown_verb_is_refused";
pub const UNOBSERVED: &str = "no_frames_while_unobserved";
pub const IDS: &str = "ids_never_reused";
pub const ROLE: &str = "unknown_role_keeps_raw_string";

/// The features the checker says it has (all of PAP's).
pub const FEATURES: &str = "text_delta,wait_for,teach,canvas,snapshot_parts";
/// The features a provider must list: the checker tests both.
pub const NEEDED_FEATURES: [&str; 2] = ["text_delta", "snapshot_parts"];

/// The target's keyed nodes (README.md, "The target").
pub mod keys {
    pub const COUNTER: &str = "conf.counter";
    pub const COUNT: &str = "conf.count";
    pub const TEXT: &str = "conf.text";
    pub const SECRET: &str = "conf.secret";
    pub const CUSTOM: &str = "conf.custom";
    pub const LABEL: &str = "conf.label";
    pub const ITEM: &str = "conf.item";
    pub const TICK: &str = "conf.tick";
    pub const STATUS: &str = "conf.status";
    pub const LONG: &str = "conf.long";
}

/// The target's app verbs.
pub mod verbs {
    pub const TYPE: &str = "conf.type";
    pub const RENAME: &str = "conf.rename";
    pub const REPLACE: &str = "conf.replace";
    pub const FLOOD: &str = "conf.flood";
    pub const TICK: &str = "conf.tick";
}

/// What the secure field holds. It must never be in any frame.
pub const SECRET: &str = "conformance-secret-7f3a";
/// The raw role of the node keyed `conf.custom`.
pub const RAW_ROLE: &str = "sparkline";
/// What `conf.type` is asked to type: not only ASCII, so offsets in code
/// points and bytes differ.
pub const TYPED: &str = " typed ✓ ünï";
/// The standard verb `press`.
pub const PRESS_VERB: u32 = 1;

/// The value of the node keyed `conf.long`: "00000 00001 … 05999 ", 36,000
/// bytes, over `LONG_VALUE_BYTES`, so a snapshot sends it as text deltas.
pub fn long_value() -> String {
    (0..6000).map(|i| format!("{i:05} ")).collect()
}

/// How long the checker waits for things (ms).
const OBSERVE_WITHIN: u64 = 20_000;
const ANSWER_WITHIN: u64 = 5_000;
/// The deadline an invoke gets: agentd's `[pap] invoke_timeout_ms` default.
const DEADLINE: u64 = 2_000;
/// After an unsubscribe, frames already on their way may still come.
const UNOBSERVED_GRACE: u64 = 1_000;
const UNOBSERVED_WATCH: u64 = 2_500;
const FLOOD_FILLS_WITHIN: u64 = 20_000;
const RESYNC_WITHIN: u64 = 30_000;

/// What a scenario found: `Ok` or why it failed.
pub type Verdict = Result<(), String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub name: &'static str,
    pub pass: bool,
    pub detail: String,
}

/// The Wayland and process side of a check (main.rs), so the scenarios read
/// as what they check.
pub trait Driver {
    /// Lets `ms` pass: Wayland events are handled, and the ring is drained
    /// into the stream unless reading is paused.
    fn pump(&mut self, ms: u64);
    fn stream(&mut self) -> &mut Stream;
    /// Subscribes to the scene (on) or unsubscribes.
    fn subscribe(&mut self, on: bool);
    /// Sends an invoke through the compositor.
    fn invoke(&mut self, inv: &pb::Invoke);
    /// Invokes the compositor refused since the last call
    /// (`invoke_refusal` numbers).
    fn take_refusals(&mut self) -> Vec<u32>;
    /// The newest seq the compositor said is on screen (`scene_committed`).
    fn committed(&self) -> Option<u64>;
    /// Stops (true) or starts again draining the ring.
    fn pause(&mut self, paused: bool);
    /// Whether the provider has set the ring's resync flag (it dropped a
    /// frame), looked at without draining.
    fn ring_dropped(&self) -> bool;
    /// The ring's size in bytes.
    fn ring_size(&self) -> u32;
    /// The features the provider said in its hello.
    fn hello(&mut self) -> Result<String, String>;
    /// Wall-clock Unix time in ms.
    fn now_ms(&self) -> u64;
}

/// Pumps until `done` says so or `ms` pass; whether it did.
fn wait(d: &mut dyn Driver, ms: u64, mut done: impl FnMut(&mut Stream) -> bool) -> bool {
    let mut left = ms;
    loop {
        if done(d.stream()) {
            return true;
        }
        if left == 0 {
            return false;
        }
        let step = left.min(20);
        d.pump(step);
        left -= step;
    }
}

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

    /// The scene is observed (again): a new stream starts with a snapshot,
    /// and ids are judged afresh (a provider may number them anew).
    pub fn observed(&mut self) {
        self.observed = true;
        self.quiet_from = None;
        self.expect_snapshot = true;
        self.live.clear();
        self.ever.clear();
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
            if !first_part {
                return;
            }
            self.skipping = false;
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

/// Runs every scenario against the provider behind `d`, which has just
/// found its window (not yet subscribed).
pub fn run(d: &mut dyn Driver) -> Vec<Outcome> {
    let mut verdicts: HashMap<&'static str, Verdict> = HashMap::new();
    // What the ring held before anybody observed it counts too.
    d.pump(200);
    verdicts.insert(HELLO, hello(d));

    let first = observe(d);
    match first {
        Err(why) => {
            for name in SCENARIOS {
                verdicts.entry(name).or_insert_with(|| Err(why.clone()));
            }
        }
        Ok(()) => {
            verdicts.insert(PARTS, parts(d));
            verdicts.insert(PRESS, press(d));
            verdicts.insert(LATE, late(d));
            verdicts.insert(UNKNOWN_VERB, unknown_verb(d));
            verdicts.insert(UPSERTS, rename(d));
            verdicts.insert(TEXT, typing(d));
            verdicts.insert(IDS, replace(d));
            verdicts.insert(SECURE, secure(d));
            verdicts.insert(ROLE, role(d));
            verdicts.insert(UNOBSERVED, unobserved(d));
            verdicts.insert(OVERFLOW, overflow(d));
            let applied = if d.stream().diffs_applied == 0 {
                Err("no diff came".to_string())
            } else {
                Ok(())
            };
            verdicts.insert(APPLY, applied);
        }
    }
    d.subscribe(false);
    d.pump(100);

    // The rules every frame is held to come on top of each scenario's own.
    SCENARIOS
        .iter()
        .map(|&name| {
            let own = verdicts.remove(name).unwrap_or(Ok(()));
            let rules = d.stream().fault(name);
            let detail = match (own, rules) {
                (Ok(()), Ok(())) => Ok(()),
                (Err(a), Ok(())) | (Ok(()), Err(a)) => Err(a),
                (Err(a), Err(b)) => Err(format!("{a}; {b}")),
            };
            Outcome {
                name,
                pass: detail.is_ok(),
                detail: detail.err().unwrap_or_default(),
            }
        })
        .collect()
}

fn hello(d: &mut dyn Driver) -> Verdict {
    let features = d.hello()?;
    let listed: Vec<&str> = features.split(',').filter(|f| !f.is_empty()).collect();
    if let Some(bad) = listed.iter().find(|f| {
        !f.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    }) {
        return Err(format!("its hello lists \"{bad}\", not a feature name"));
    }
    let missing: Vec<&str> = NEEDED_FEATURES
        .into_iter()
        .filter(|f| !listed.contains(f))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "its hello (\"{features}\") does not list {}",
            missing.join(" or ")
        ))
    }
}

/// Subscribes and waits for the whole first snapshot, then for the target
/// to be in the tree (a page may start its provider after its window shows:
/// its tree comes later). A target that never comes is each scenario's to
/// report.
fn observe(d: &mut dyn Driver) -> Verdict {
    let before = d.stream().snapshots.len();
    d.stream().observed();
    d.subscribe(true);
    if !wait(d, OBSERVE_WITHIN, |s| s.snapshots.len() > before) {
        return Err(format!(
            "no whole snapshot came within {} s of being observed",
            OBSERVE_WITHIN / 1000
        ));
    }
    let long = long_value().len();
    wait(d, OBSERVE_WITHIN, |s| {
        s.key(keys::COUNTER).is_some()
            && s.verb(verbs::TICK).is_some()
            && s.key(keys::LONG)
                .and_then(Node::value_text)
                .is_some_and(|v| v.len() == long)
    });
    Ok(())
}

/// The node keyed `key`, its id.
fn node(d: &mut dyn Driver, key: &str) -> Result<u64, String> {
    d.stream()
        .key(key)
        .map(|n| n.id)
        .ok_or_else(|| format!("the target has no node keyed {key}"))
}

fn verb(d: &mut dyn Driver, id: &str) -> Result<u32, String> {
    d.stream()
        .verb(id)
        .ok_or_else(|| format!("the target describes no verb {id}"))
}

/// A text param.
fn text(name: &str, value: &str) -> pb::ParamValue {
    pb::ParamValue {
        name: name.to_string(),
        value: Some(pb::param_value::Value::Text(value.to_string())),
    }
}

/// Sends an invoke with a deadline `deadline_in` ms from now (in the past
/// when negative), and waits for its answer.
fn call(
    d: &mut dyn Driver,
    node: Option<u64>,
    action: u32,
    params: Vec<pb::ParamValue>,
    deadline_in: i64,
) -> Result<pb::InvokeResult, String> {
    let request_id = next_request();
    let deadline = d.now_ms().saturating_add_signed(deadline_in);
    d.take_refusals();
    d.invoke(&pb::Invoke {
        request_id,
        node,
        action,
        params,
        change_id: String::new(),
        deadline_unix_ms: deadline,
    });
    let answered = wait(d, ANSWER_WITHIN, |s| s.results.contains_key(&request_id));
    let refused = d.take_refusals();
    if let Some(reason) = refused.first() {
        return Err(format!(
            "the compositor did not pass the invoke on (refusal {reason}: 0 is no act right)"
        ));
    }
    if !answered {
        return Err(format!(
            "no answer to invoke {request_id} (action {action}) within {} s",
            ANSWER_WITHIN / 1000
        ));
    }
    Ok(d.stream().results[&request_id].clone())
}

fn next_request() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn status(r: &pb::InvokeResult) -> String {
    let name = match pb::InvokeStatus::try_from(r.status) {
        Ok(pb::InvokeStatus::Done) => "done",
        Ok(pb::InvokeStatus::Refused) => "refused",
        Ok(pb::InvokeStatus::Failed) => "failed",
        _ => "unspecified",
    };
    match &r.message {
        Some(m) => format!("{name} (\"{m}\")"),
        None => name.to_string(),
    }
}

fn is(r: &pb::InvokeResult, s: pb::InvokeStatus) -> bool {
    r.status == s as i32
}

/// Calls verb `id` with `params` and waits for it to be done.
fn run_verb(d: &mut dyn Driver, id: &str, params: Vec<pb::ParamValue>) -> Verdict {
    let index = verb(d, id)?;
    let r = call(d, None, index, params, DEADLINE as i64)?;
    if is(&r, pb::InvokeStatus::Done) {
        Ok(())
    } else {
        Err(format!("{id} answered {}", status(&r)))
    }
}

fn parts(d: &mut dyn Driver) -> Verdict {
    let s = d.stream();
    // The snapshot that brought the target.
    let Some(snap) = s.snapshots.last().cloned() else {
        return Err("no snapshot came".to_string());
    };
    let long = s
        .key(keys::LONG)
        .ok_or_else(|| format!("the target has no node keyed {}", keys::LONG))?;
    if long.value_text() != Some(long_value().as_str()) {
        return Err(format!(
            "after the snapshot, {}'s value is {} code points, not the {} the target holds",
            keys::LONG,
            long.value_text().map_or(0, |v| v.chars().count()),
            long_value().chars().count()
        ));
    }
    if !snap.inline_long.is_empty() {
        return Err(format!(
            "the snapshot sends node {}'s value of over {LONG_VALUE_BYTES} bytes inline, not as text deltas",
            snap.inline_long[0]
        ));
    }
    if snap.frames < 2 || snap.deltas == 0 {
        return Err(format!(
            "the snapshot from frame {} came in {} frame(s) with {} text delta(s): a long value needs parts",
            snap.first_seq, snap.frames, snap.deltas
        ));
    }
    Ok(())
}

/// Waits for the compositor to say `seq` is on screen; whether it did.
fn committed(d: &mut dyn Driver, seq: u64) -> bool {
    for _ in 0..ANSWER_WITHIN / 20 {
        if d.committed().is_some_and(|c| c >= seq) {
            return true;
        }
        d.pump(20);
    }
    false
}

/// The number in a name like "count 3".
fn count_of(name: &str) -> Option<u64> {
    name.rsplit(' ').next()?.parse().ok()
}

fn press(d: &mut dyn Driver) -> Verdict {
    let counter = node(d, keys::COUNTER)?;
    node(d, keys::COUNT)?;
    let offers = d
        .stream()
        .mirror
        .node(counter)
        .is_some_and(|n| n.actions.contains(&PRESS_VERB));
    if !offers {
        return Err(format!("{} does not offer press", keys::COUNTER));
    }
    let before = d.stream().name(keys::COUNT).unwrap_or_default();
    let n = count_of(&before).ok_or_else(|| format!("{} says \"{before}\"", keys::COUNT))?;
    let want = format!("count {}", n + 1);
    let r = call(d, Some(counter), PRESS_VERB, Vec::new(), DEADLINE as i64)?;
    if !is(&r, pb::InvokeStatus::Done) {
        return Err(format!("press answered {}", status(&r)));
    }
    if r.result_seq == 0 {
        return Err("press answered done with result_seq 0, though the count changed".to_string());
    }
    let seq = r.result_seq;
    if !wait(d, ANSWER_WITHIN, |s| s.mirror.seq() >= seq) {
        return Err(format!("result_seq {seq} names a frame that never came"));
    }
    match d.stream().name_at(keys::COUNT, seq) {
        Some(at) if at == want => {}
        at => {
            return Err(format!(
                "at result_seq {seq} the count says {at:?}, not \"{want}\""
            ));
        }
    }
    if !committed(d, seq) {
        return Err(format!(
            "result_seq {seq} was never committed with a picture (newest commit {:?})",
            d.committed()
        ));
    }
    Ok(())
}

fn late(d: &mut dyn Driver) -> Verdict {
    let counter = node(d, keys::COUNTER)?;
    let before = d.stream().name(keys::COUNT).unwrap_or_default();
    let r = call(d, Some(counter), PRESS_VERB, Vec::new(), -1_000)?;
    if !is(&r, pb::InvokeStatus::Refused) || r.message.as_deref() != Some("late") {
        return Err(format!(
            "a press a second past its deadline answered {}, not refused \"late\"",
            status(&r)
        ));
    }
    d.pump(1_500);
    let after = d.stream().name(keys::COUNT).unwrap_or_default();
    if after != before {
        return Err(format!(
            "the late press ran anyway: the count went from \"{before}\" to \"{after}\""
        ));
    }
    Ok(())
}

fn unknown_verb(d: &mut dyn Driver) -> Verdict {
    let counter = node(d, keys::COUNTER)?;
    let before = d.stream().name(keys::COUNT).unwrap_or_default();
    // An index the surface never described, called alone and on a node.
    let top = d
        .stream()
        .mirror
        .actions()
        .iter()
        .map(|a| a.index)
        .max()
        .unwrap_or(100);
    let unknown = top.max(100) + 1_000;
    for on in [None, Some(counter)] {
        let r = call(d, on, unknown, Vec::new(), DEADLINE as i64)?;
        if !is(&r, pb::InvokeStatus::Refused) {
            return Err(format!(
                "verb {unknown}, which the surface never described, answered {}",
                status(&r)
            ));
        }
    }
    d.pump(500);
    let after = d.stream().name(keys::COUNT).unwrap_or_default();
    if after != before {
        return Err(format!(
            "an unknown verb changed the count from \"{before}\" to \"{after}\""
        ));
    }
    Ok(())
}

fn rename(d: &mut dyn Driver) -> Verdict {
    let label = node(d, keys::LABEL)?;
    let before = d.stream().name(keys::LABEL).unwrap_or_default();
    // The same length, so nothing but the name changes.
    let want = if before == "label B" {
        "label A"
    } else {
        "label B"
    };
    run_verb(d, verbs::RENAME, vec![text("name", want)])?;
    if !wait(d, ANSWER_WITHIN, |s| {
        s.mirror.node(label).is_some_and(|n| n.name == want)
    }) {
        return Err(format!(
            "after {} the label says {:?}, not \"{want}\"",
            verbs::RENAME,
            d.stream().name(keys::LABEL)
        ));
    }
    Ok(())
}

fn typing(d: &mut dyn Driver) -> Verdict {
    let field = node(d, keys::TEXT)?;
    let before = d
        .stream()
        .mirror
        .node(field)
        .and_then(|n| n.value_text().map(str::to_string))
        .unwrap_or_default();
    let want = format!("{before}{TYPED}");
    let (deltas, upserts) = {
        let s = d.stream();
        (s.text_deltas.len(), s.value_upserts.len())
    };
    run_verb(d, verbs::TYPE, vec![text("text", TYPED)])?;
    if !wait(d, ANSWER_WITHIN, |s| {
        s.mirror
            .node(field)
            .is_some_and(|n| n.value_text() == Some(want.as_str()))
    }) {
        let now = d
            .stream()
            .mirror
            .node(field)
            .and_then(|n| n.value_text().map(str::to_string));
        return Err(format!(
            "after typing, {} holds {now:?}, not {want:?}",
            keys::TEXT
        ));
    }
    let s = d.stream();
    if !s.text_deltas[deltas..].iter().any(|&(_, n)| n == field) {
        return Err("the typing came with no text delta".to_string());
    }
    if let Some((seq, _)) = s.value_upserts[upserts..]
        .iter()
        .find(|&&(_, n)| n == field)
    {
        return Err(format!(
            "diff frame {seq} resends the whole value of {} instead of a text delta",
            keys::TEXT
        ));
    }
    Ok(())
}

fn replace(d: &mut dyn Driver) -> Verdict {
    let old = node(d, keys::ITEM)?;
    let seen: HashSet<u64> = d.stream().ever.clone();
    run_verb(d, verbs::REPLACE, Vec::new())?;
    if !wait(d, ANSWER_WITHIN, |s| {
        s.key(keys::ITEM).is_some_and(|n| n.id != old)
    }) {
        return Err(format!(
            "{} kept id {old} after {}",
            keys::ITEM,
            verbs::REPLACE
        ));
    }
    let new = node(d, keys::ITEM)?;
    if seen.contains(&new) {
        return Err(format!(
            "the new item has id {new}, which the tree had before"
        ));
    }
    if d.stream().mirror.node(old).is_some() {
        return Err(format!("the replaced item's id {old} is still in the tree"));
    }
    Ok(())
}

fn secure(d: &mut dyn Driver) -> Verdict {
    let id = node(d, keys::SECRET)?;
    let n = d.stream().mirror.node(id).cloned().unwrap_or_default();
    if !n.is_secure() {
        return Err(format!(
            "{} is neither marked secure nor a password input",
            keys::SECRET
        ));
    }
    Ok(())
}

fn role(d: &mut dyn Driver) -> Verdict {
    let id = node(d, keys::CUSTOM)?;
    let n = d.stream().mirror.node(id).cloned().unwrap_or_default();
    if n.role != Role::Unknown || n.role_raw.as_deref() != Some(RAW_ROLE) {
        return Err(format!(
            "{} is role {:?} with raw role {:?}, not Unknown with \"{RAW_ROLE}\"",
            keys::CUSTOM,
            n.role,
            n.role_raw
        ));
    }
    Ok(())
}

fn unobserved(d: &mut dyn Driver) -> Verdict {
    let tick = verb(d, verbs::TICK)?;
    node(d, keys::TICK)?;
    let r = call(d, None, tick, vec![flag("on", true)], DEADLINE as i64)?;
    if !is(&r, pb::InvokeStatus::Done) {
        return Err(format!("{} on answered {}", verbs::TICK, status(&r)));
    }
    let changes = |s: &mut Stream| s.names.get(keys::TICK).map_or(0, Vec::len);
    let at = changes(d.stream());
    if !wait(d, ANSWER_WITHIN, |s| changes(s) >= at + 2) {
        return Err(format!("{} does not tick while observed", keys::TICK));
    }
    let snapshots = d.stream().snapshots.len();
    d.subscribe(false);
    d.stream().unobserved(UNOBSERVED_GRACE);
    d.pump(UNOBSERVED_GRACE + UNOBSERVED_WATCH);
    // A frame in that time is a fault of this scenario (Stream::ingest).
    d.stream().observed();
    d.subscribe(true);
    let fresh = wait(d, OBSERVE_WITHIN, |s| s.snapshots.len() > snapshots);
    let off = call(d, None, tick, vec![flag("on", false)], DEADLINE as i64);
    if !fresh {
        return Err("observed again, it sent no fresh snapshot".to_string());
    }
    off.map(|_| ())
}

fn flag(name: &str, on: bool) -> pb::ParamValue {
    pb::ParamValue {
        name: name.to_string(),
        value: Some(pb::param_value::Value::Flag(on)),
    }
}

fn overflow(d: &mut dyn Driver) -> Verdict {
    let flood = verb(d, verbs::FLOOD)?;
    node(d, keys::STATUS)?;
    let token = d.now_ms().to_string();
    let bytes = f64::from(d.ring_size()) * 4.0;
    let (snapshots, resyncs) = {
        let s = d.stream();
        (s.snapshots.len(), s.resyncs)
    };
    d.pause(true);
    let request_id = next_request();
    let deadline = d.now_ms() + DEADLINE;
    d.invoke(&pb::Invoke {
        request_id,
        node: None,
        action: flood,
        params: vec![
            pb::ParamValue {
                name: "bytes".to_string(),
                value: Some(pb::param_value::Value::Number(bytes)),
            },
            text("token", &token),
        ],
        change_id: String::new(),
        deadline_unix_ms: deadline,
    });
    let mut full = false;
    for _ in 0..FLOOD_FILLS_WITHIN / 20 {
        d.pump(20);
        if d.ring_dropped() {
            full = true;
            break;
        }
    }
    d.pause(false);
    if !full {
        return Err(format!(
            "{} of {bytes} bytes never filled the ring (no resync flag within {} s)",
            verbs::FLOOD,
            FLOOD_FILLS_WITHIN / 1000
        ));
    }
    let want = format!("flooded {token}");
    let back = wait(d, RESYNC_WITHIN, |s| {
        s.resyncs > resyncs
            && s.snapshots.len() > snapshots
            && s.name(keys::STATUS).as_deref() == Some(want.as_str())
    });
    let s = d.stream();
    if s.resyncs == resyncs {
        return Err("the drained ring did not say resync".to_string());
    }
    if s.snapshots.len() == snapshots {
        return Err(format!(
            "no snapshot came within {} s of the drop",
            RESYNC_WITHIN / 1000
        ));
    }
    if !back {
        return Err(format!(
            "after the snapshot the status says {:?}, not \"{want}\"",
            s.name(keys::STATUS)
        ));
    }
    let last = s.snapshots[snapshots].last_seq;
    if !committed(d, last) {
        return Err(format!(
            "the snapshot after the drop (to seq {last}) was never committed (newest commit {:?})",
            d.committed()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
