//! Field-level diffs between two mirrors (the producer side).

use pap_schema::{MAX_PART_BYTES, MAX_PART_NODES, StringTable, pb};
use prost::Message;

use crate::mirror::Mirror;
use crate::node::{Action, Node, NodeValue, RectI, Role};

/// What changed from `old` to `new`, as one `Diff` body.
///
/// - A node new to `new` is sent whole (its fields that aren't at their
///   default); a changed node carries its id and only the fields that
///   changed. A field that went back to its default is sent cleared (ref 0,
///   an empty list, a `Value` with neither kind, a zero rect, an empty
///   `TextInfo`, `row_count` 0), which the mirror reads back as unset.
/// - `removed` holds only the top of each removed subtree.
/// - Upserts come in reading order, so a diff is the same every time.
/// - Refs are interned into `strings`, the stream's table; the strings new to
///   it ride in `new_strings` (F5).
///
/// A diff can't change the root, the documents or remove an action, a full
/// string table makes `intern` answer 0 (which the reader takes as "no
/// string"), and a reader refuses more than 2,000 upserts or a body over its
/// limit: check [`fits_in_one_frame`] and send a snapshot instead when it
/// says no.
pub fn diff(old: &Mirror, new: &Mirror, strings: &mut StringTable) -> pb::Diff {
    let (ot, nt) = (old.tree(), new.tree());
    let mut d = pb::Diff::default();
    for (id, _, _) in nt.walk() {
        let n = &nt.nodes[&id];
        match ot.nodes.get(&id) {
            None => d.upserts.push(node_to_pb(n, strings)),
            Some(o) => {
                if let Some(u) = changed(o, n, strings) {
                    d.upserts.push(u);
                }
            }
        }
    }
    for (id, parent, _) in ot.walk() {
        if !nt.nodes.contains_key(&id) && parent.is_none_or(|p| nt.nodes.contains_key(&p)) {
            d.removed.push(id);
        }
    }
    if old.focus() != new.focus() {
        d.focus = Some(new.focus().unwrap_or(0));
    }
    for a in new.actions() {
        if old.action(a.index) != Some(a) {
            d.actions.push(action_to_pb(a, strings));
        }
    }
    d.new_strings = strings.take_new();
    d
}

/// True when `d` (from [`diff`]`(old, new, …)`) can go as one frame: same
/// root, same documents, no action gone, no string lost to a full string
/// table, at most 2,000 upserts and a body of at most 64 KiB. Otherwise send
/// `new.to_snapshot(…)`, which starts the table again.
pub fn fits_in_one_frame(old: &Mirror, new: &Mirror, d: &pb::Diff) -> bool {
    old.root_id() == new.root_id()
        && old.documents() == new.documents()
        && old.actions().iter().all(|a| new.action(a.index).is_some())
        && !lost_strings(new, d)
        && d.upserts.len() <= MAX_PART_NODES
        && d.encoded_len() <= MAX_PART_BYTES
}

/// True when `d` sends ref 0 for a string that isn't empty: the table was
/// full when `diff` interned it, so the reader would clear that string.
fn lost_strings(new: &Mirror, d: &pb::Diff) -> bool {
    let lost = |r: Option<u32>, s: Option<&str>| r == Some(0) && s.is_some_and(|s| !s.is_empty());
    d.upserts.iter().any(|u| {
        new.node(u.id).is_some_and(|n| {
            lost(u.key_ref, n.key.as_deref())
                || lost(u.role_raw_ref, n.role_raw.as_deref())
                || lost(u.name_ref, Some(&n.name))
                || lost(u.description_ref, Some(&n.description))
                || lost(u.site_ref, n.site.as_deref())
        })
    }) || d.actions.iter().any(|a| {
        new.action(a.index)
            .is_some_and(|x| lost(Some(a.label_ref), Some(&x.label)))
    })
}

fn intern(strings: &mut StringTable, s: &str) -> u32 {
    if s.is_empty() { 0 } else { strings.intern(s) }
}

fn value_pb(v: &NodeValue) -> pb::Value {
    pb::Value {
        kind: Some(match v {
            NodeValue::Text(t) => pb::value::Kind::Text(t.clone()),
            NodeValue::Number(x) => pb::value::Kind::Number(*x),
        }),
    }
}

fn rect_pb(r: RectI) -> pb::Rect {
    pb::Rect {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

fn relations_pb(n: &Node) -> pb::RelationList {
    pb::RelationList {
        relations: n
            .relations
            .iter()
            .map(|r| pb::Relation {
                kind: r.kind as i32,
                targets: r.targets.clone(),
            })
            .collect(),
    }
}

/// A whole node: every field not at its default.
pub(crate) fn node_to_pb(n: &Node, strings: &mut StringTable) -> pb::Node {
    pb::Node {
        id: n.id,
        key_ref: n.key.as_deref().map(|k| intern(strings, k)),
        role: (n.role != Role::Unknown).then_some(n.role as i32),
        role_raw_ref: n.role_raw.as_deref().map(|r| intern(strings, r)),
        name_ref: (!n.name.is_empty()).then(|| intern(strings, &n.name)),
        description_ref: (!n.description.is_empty()).then(|| intern(strings, &n.description)),
        value: n.value.as_ref().map(value_pb),
        states: (!n.states.is_empty()).then_some(n.states.bits()),
        bounds: n.bounds.map(rect_pb),
        children: (!n.children.is_empty()).then(|| pb::IdList {
            ids: n.children.clone(),
        }),
        actions: (!n.actions.is_empty()).then(|| pb::U32List {
            values: n.actions.clone(),
        }),
        relations: (!n.relations.is_empty()).then(|| relations_pb(n)),
        text: n.text.clone(),
        row_count: n.row_count,
        site_ref: n.site.as_deref().map(|s| intern(strings, s)),
    }
}

/// The id plus the fields that differ; `None` when none do.
fn changed(o: &Node, n: &Node, strings: &mut StringTable) -> Option<pb::Node> {
    let mut u = pb::Node {
        id: n.id,
        ..Default::default()
    };
    if o.key != n.key {
        u.key_ref = Some(n.key.as_deref().map_or(0, |k| intern(strings, k)));
    }
    if o.role != n.role {
        u.role = Some(n.role as i32);
    }
    if o.role_raw != n.role_raw {
        u.role_raw_ref = Some(n.role_raw.as_deref().map_or(0, |r| intern(strings, r)));
    }
    if o.name != n.name {
        u.name_ref = Some(intern(strings, &n.name));
    }
    if o.description != n.description {
        u.description_ref = Some(intern(strings, &n.description));
    }
    if o.value != n.value {
        u.value = Some(n.value.as_ref().map_or(pb::Value { kind: None }, value_pb));
    }
    if o.states != n.states {
        u.states = Some(n.states.bits());
    }
    if o.bounds != n.bounds {
        u.bounds = Some(n.bounds.map_or(pb::Rect::default(), rect_pb));
    }
    if o.children != n.children {
        u.children = Some(pb::IdList {
            ids: n.children.clone(),
        });
    }
    if o.actions != n.actions {
        u.actions = Some(pb::U32List {
            values: n.actions.clone(),
        });
    }
    if o.relations != n.relations {
        u.relations = Some(relations_pb(n));
    }
    if o.text != n.text {
        u.text = Some(n.text.clone().unwrap_or_default());
    }
    if o.row_count != n.row_count {
        u.row_count = Some(n.row_count.unwrap_or(0));
    }
    if o.site != n.site {
        u.site_ref = Some(n.site.as_deref().map_or(0, |s| intern(strings, s)));
    }
    let unchanged = pb::Node {
        id: n.id,
        ..Default::default()
    };
    (u != unchanged).then_some(u)
}

pub(crate) fn action_to_pb(a: &Action, strings: &mut StringTable) -> pb::ActionDescriptor {
    pb::ActionDescriptor {
        index: a.index,
        id: a.id.clone(),
        label_ref: intern(strings, &a.label),
        params: a.params.clone(),
        risk: a.risk.to_pb() as i32,
        undo: a.undo.to_pb() as i32,
        shortcut: a.shortcut.clone(),
    }
}
