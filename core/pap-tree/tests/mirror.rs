//! The mirror: applying frames, field-level diffs, resync on bad frames.

use pap_schema::{
    Body, Frame, MAX_PART_BYTES, MAX_PART_NODES, StringTable, decode_frame, encode_frame,
    encode_parts, pb, split_snapshot,
};
use pap_tree::*;

/// A frame as a reader gets it: encoded, then decoded.
fn frame(seq: u64, base_seq: u64, body: Body) -> Frame {
    decode_frame(&encode_frame(seq, base_seq, &body), 1 << 20).unwrap()
}

fn node(id: u64, role: Role, name: &str) -> Node {
    Node {
        name: name.into(),
        ..Node::new(id, role)
    }
}

fn with_children(mut n: Node, children: &[u64]) -> Node {
    n.children = children.to_vec();
    n
}

fn text(s: &str) -> Option<NodeValue> {
    Some(NodeValue::Text(s.into()))
}

fn pb_text(s: &str) -> Option<pb::Value> {
    Some(pb::Value {
        kind: Some(pb::value::Kind::Text(s.into())),
    })
}

/// Root 1 (a window) with a Save button (2) and a Subject field (3).
fn form(seq: u64, save_states: States) -> Mirror {
    let save = Node {
        key: Some("save".into()),
        states: save_states,
        ..node(2, Role::Button, "Save")
    };
    let subject = Node {
        states: States::ENABLED,
        value: text("Hi"),
        ..node(3, Role::TextInput, "Subject")
    };
    Mirror::from_tree(
        seq,
        1,
        vec![
            with_children(node(1, Role::Window, "Mail"), &[2, 3]),
            save,
            subject,
        ],
        None,
    )
}

#[test]
fn diff_carries_only_changed_fields() {
    let old = form(1, States::ENABLED);
    let new = form(1, States::ENABLED | States::FOCUSED);
    let d = diff(&old, &new, &mut StringTable::default());
    assert_eq!(d.upserts.len(), 1);
    let u = &d.upserts[0];
    assert_eq!(u.id, 2);
    assert_eq!(u.states, Some((States::ENABLED | States::FOCUSED).bits()));
    assert_eq!(u.name_ref, None);
    assert_eq!(u.role, None);
    assert_eq!(u.key_ref, None);
    assert_eq!(u.value, None);
    assert_eq!(u.children, None);
    assert!(d.removed.is_empty());
    assert_eq!(d.focus, None);
    assert!(d.new_strings.is_empty());
}

#[test]
fn diff_interns_new_strings_into_the_table() {
    let old = form(1, States::ENABLED);
    let renamed = |name: &str| {
        let mut nodes: Vec<Node> = old.iter().cloned().collect();
        nodes.iter_mut().find(|n| n.id == 2).unwrap().name = name.into();
        Mirror::from_tree(1, 1, nodes, None)
    };
    let mut strings = StringTable::default();

    let d = diff(&old, &renamed("Saved"), &mut strings);
    let r = d.upserts[0].name_ref.unwrap();
    assert_ne!(r, 0);
    assert_eq!(strings.get(r), Some("Saved"));
    assert_eq!(d.new_strings, vec!["Saved".to_string()]);

    let again = diff(&old, &renamed("Saved"), &mut strings);
    assert_eq!(again.upserts[0].name_ref, Some(r));
    assert!(again.new_strings.is_empty());
}

#[test]
fn base_mismatch_asks_for_resync() {
    let mut m = form(5, States::ENABLED);
    let err = m
        .apply(&frame(8, 7, Body::Diff(pb::Diff::default())))
        .unwrap_err();
    assert_eq!(err, MirrorError::BaseMismatch { have: 5, got: 7 });
    assert_eq!(m.seq(), 5);
    // The mirror is not broken by a frame it dropped: the right base applies.
    let ok = m
        .apply(&frame(8, 5, Body::Diff(pb::Diff::default())))
        .unwrap();
    assert_eq!((ok.seq, ok.complete), (8, true));
    assert_eq!(m.seq(), 8);
}

#[test]
fn a_new_mirror_needs_a_snapshot_first() {
    let mut m = Mirror::new();
    let err = m
        .apply(&frame(1, 0, Body::Diff(pb::Diff::default())))
        .unwrap_err();
    assert_eq!(err, MirrorError::NeedSnapshot);
}

#[test]
fn text_delta_edits_value_in_place() {
    let mut m = Mirror::from_tree(
        1,
        1,
        vec![
            with_children(node(1, Role::Window, ""), &[2]),
            Node {
                value: text("Hello world"),
                ..node(2, Role::MultilineTextInput, "Essay")
            },
        ],
        None,
    );
    let delta = pb::TextDelta {
        node: 2,
        start: 6,
        delete_len: 5,
        insert: "there".into(),
    };
    m.apply(&frame(2, 1, Body::TextDelta(delta))).unwrap();
    assert_eq!(m.node(2).unwrap().value, text("Hello there"));
    assert_eq!(m.seq(), 2);
}

#[test]
fn text_delta_counts_code_points() {
    let mut m = Mirror::from_tree(
        1,
        1,
        vec![Node {
            value: text("héllo wörld"),
            ..node(1, Role::TextInput, "")
        }],
        None,
    );
    let delta = pb::TextDelta {
        node: 1,
        start: 7,
        delete_len: 1,
        insert: "o".into(),
    };
    m.apply(&frame(2, 1, Body::TextDelta(delta))).unwrap();
    assert_eq!(m.node(1).unwrap().value, text("héllo world"));
    let at_end = pb::TextDelta {
        node: 1,
        start: 11,
        delete_len: 0,
        insert: "!".into(),
    };
    m.apply(&frame(3, 2, Body::TextDelta(at_end))).unwrap();
    assert_eq!(m.node(1).unwrap().value, text("héllo world!"));
}

#[test]
fn removed_parent_removes_subtree() {
    let mut m = Mirror::from_tree(
        1,
        1,
        vec![
            with_children(node(1, Role::Window, ""), &[2, 6]),
            with_children(node(2, Role::Group, ""), &[3, 4]),
            node(3, Role::Button, "A"),
            with_children(node(4, Role::Group, ""), &[5]),
            node(5, Role::Button, "B"),
            node(6, Role::Button, "C"),
        ],
        Some(5),
    );
    let d = pb::Diff {
        removed: vec![2],
        ..Default::default()
    };
    m.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    for id in 2..=5 {
        assert!(m.node(id).is_none(), "node {id} is still there");
    }
    assert_eq!(m.root().unwrap().children, vec![6]);
    assert!(m.node(6).is_some());
    assert_eq!(m.focus(), None, "focus was inside the removed subtree");
}

#[test]
fn a_node_moved_out_of_a_removed_parent_stays() {
    let old = Mirror::from_tree(
        1,
        1,
        vec![
            with_children(node(1, Role::Window, ""), &[2, 6]),
            with_children(node(2, Role::Group, ""), &[3]),
            node(3, Role::Button, "Moved"),
            node(6, Role::Group, ""),
        ],
        None,
    );
    let new = Mirror::from_tree(
        2,
        1,
        vec![
            with_children(node(1, Role::Window, ""), &[6]),
            with_children(node(6, Role::Group, ""), &[3]),
            node(3, Role::Button, "Moved"),
        ],
        None,
    );
    let mut strings = StringTable::default();
    let d = diff(&old, &new, &mut strings);
    assert_eq!(d.removed, vec![2]);
    let mut consumer = old.clone();
    consumer.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    assert!(consumer.node(2).is_none());
    assert_eq!(consumer.node(6).unwrap().children, vec![3]);
    assert_eq!(consumer.node(3).unwrap().name, "Moved");
}

fn apply_parts(m: &mut Mirror, first_seq: u64, parts: &[Body]) -> Vec<Applied> {
    encode_parts(first_seq, parts)
        .iter()
        .map(|b| m.apply(&decode_frame(b, MAX_PART_BYTES).unwrap()).unwrap())
        .collect()
}

#[test]
fn snapshot_parts_apply_atomically() {
    let mut m = Mirror::from_tree(5, 1, vec![node(1, Role::Window, "Old")], None);
    let snap = pb::Snapshot {
        root: 1,
        new_strings: vec!["New".into(), "Row".into()],
        nodes: (1..=5)
            .map(|id| pb::Node {
                id,
                role: Some(if id == 1 { Role::Window } else { Role::Row } as i32),
                name_ref: Some(if id == 1 { 1 } else { 2 }),
                children: (id == 1).then(|| pb::IdList {
                    ids: vec![2, 3, 4, 5],
                }),
                ..Default::default()
            })
            .collect(),
        focus: Some(3),
        ..Default::default()
    };
    let parts = split_snapshot(snap, MAX_PART_BYTES, 2);
    assert_eq!(parts.len(), 3);
    let frames: Vec<Frame> = encode_parts(10, &parts)
        .iter()
        .map(|b| decode_frame(b, MAX_PART_BYTES).unwrap())
        .collect();
    assert_eq!(
        frames.iter().map(|f| f.header.base_seq).collect::<Vec<_>>(),
        vec![0, 10, 11]
    );

    for f in &frames[..2] {
        let a = m.apply(f).unwrap();
        assert!(!a.complete);
        assert_eq!(m.node(1).unwrap().name, "Old");
        assert!(m.node(2).is_none());
        assert_eq!(m.seq(), 5);
    }
    let last = m.apply(&frames[2]).unwrap();
    assert!(last.complete);
    assert_eq!(last.seq, 12);
    assert_eq!(m.seq(), 12);
    assert_eq!(m.node(1).unwrap().name, "New");
    assert_eq!(m.node(5).unwrap().name, "Row");
    assert_eq!(m.focus(), Some(3));

    // A part whose base isn't the previous part's seq: resync, and the tree
    // stays the last complete one.
    m.apply(&frame(20, 0, parts[0].clone())).unwrap();
    let err = m.apply(&frame(21, 99, parts[1].clone())).unwrap_err();
    assert_eq!(err, MirrorError::BaseMismatch { have: 20, got: 99 });
    assert_eq!(m.seq(), 12);
    assert_eq!(m.node(1).unwrap().name, "New");
    // The sequence was dropped: its next part doesn't apply either.
    let err = m.apply(&frame(22, 21, parts[2].clone())).unwrap_err();
    assert_eq!(err, MirrorError::BaseMismatch { have: 12, got: 21 });
}

#[test]
fn long_value_parts_apply_before_complete() {
    let essay: String = "Le café, the naïve wörd. ".repeat(12_500);
    assert!(essay.len() >= 300_000);
    let snap = pb::Snapshot {
        root: 1,
        nodes: vec![
            pb::Node {
                id: 1,
                role: Some(Role::Window as i32),
                children: Some(pb::IdList { ids: vec![2] }),
                ..Default::default()
            },
            pb::Node {
                id: 2,
                role: Some(Role::MultilineTextInput as i32),
                value: pb_text(&essay),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let parts = split_snapshot(snap, MAX_PART_BYTES, MAX_PART_NODES);
    assert!(parts.len() >= 6);
    let mut m = Mirror::new();
    let applied = apply_parts(&mut m, 1, &parts);
    let (last, before) = applied.split_last().unwrap();
    assert!(before.iter().all(|a| !a.complete));
    assert!(last.complete);
    assert_eq!(m.node(2).unwrap().value, Some(NodeValue::Text(essay)));
}

#[test]
fn activated_frames_are_reported_by_apply() {
    let mut m = form(3, States::ENABLED);
    let a = m
        .apply(&frame(
            4,
            3,
            Body::Activated(pb::Activated {
                node: 7,
                by_user: true,
            }),
        ))
        .unwrap();
    assert_eq!(a.activations, vec![(7, true)]);
    // It chains like any frame: the next diff names it as its base.
    m.apply(&frame(5, 4, Body::Diff(pb::Diff::default())))
        .unwrap();
}

#[test]
fn settle_sets_busy() {
    let mut m = form(3, States::ENABLED);
    assert!(!m.busy());
    m.apply(&frame(
        4,
        3,
        Body::Settle(pb::Settle {
            busy: true,
            test_sent_unix_us: None,
        }),
    ))
    .unwrap();
    assert!(m.busy());
    m.apply(&frame(
        5,
        4,
        Body::Settle(pb::Settle {
            busy: false,
            test_sent_unix_us: None,
        }),
    ))
    .unwrap();
    assert!(!m.busy());
}

#[test]
fn secure_node_value_is_dropped_on_apply() {
    let mut m = Mirror::from_tree(
        1,
        1,
        vec![
            with_children(node(1, Role::Window, ""), &[2]),
            Node {
                states: States::ENABLED | States::SECURE,
                ..node(2, Role::TextInput, "Password")
            },
        ],
        None,
    );
    let d = pb::Diff {
        upserts: vec![pb::Node {
            id: 2,
            value: pb_text("hunter2"),
            ..Default::default()
        }],
        ..Default::default()
    };
    m.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    assert_eq!(m.node(2).unwrap().value, None);
    // A text delta on it is accepted and does nothing.
    let delta = pb::TextDelta {
        node: 2,
        start: 0,
        delete_len: 0,
        insert: "hunter2".into(),
    };
    m.apply(&frame(3, 2, Body::TextDelta(delta))).unwrap();
    assert_eq!(m.node(2).unwrap().value, None);
    // Nor does a snapshot carry it in.
    let snap = pb::Snapshot {
        root: 1,
        new_strings: vec!["Password".into()],
        nodes: vec![pb::Node {
            id: 1,
            role: Some(Role::PasswordInput as i32),
            name_ref: Some(1),
            value: pb_text("hunter2"),
            ..Default::default()
        }],
        ..Default::default()
    };
    m.apply(&frame(4, 0, Body::Snapshot(snap))).unwrap();
    assert_eq!(m.node(1).unwrap().value, None);
}

/// A tree with every kind of field set.
fn rich(seq: u64) -> Mirror {
    let mut m = Mirror::from_tree(
        seq,
        1,
        vec![
            with_children(node(1, Role::Window, "Mail"), &[2, 3, 4]),
            Node {
                key: Some("save".into()),
                states: States::ENABLED,
                bounds: Some(RectI {
                    x: 10,
                    y: 20,
                    w: 80,
                    h: 24,
                }),
                actions: vec![1, 100],
                description: "Saves the draft".into(),
                ..node(2, Role::Button, "Save")
            },
            Node {
                states: States::ENABLED | States::FOCUSED,
                value: text("Hi"),
                text: Some(TextInfo {
                    caret: Some(2),
                    ..Default::default()
                }),
                relations: vec![Relation {
                    kind: RelationKind::LabelledBy,
                    targets: vec![2],
                }],
                ..node(3, Role::TextInput, "Subject")
            },
            Node {
                role_raw: Some("sparkline".into()),
                row_count: Some(40),
                value: Some(NodeValue::Number(0.5)),
                ..node(4, Role::Unknown, "")
            },
        ],
        Some(3),
    );
    m.set_actions(vec![Action {
        index: 100,
        id: "mail.send".into(),
        label: "Send".into(),
        params: vec![],
        risk: Risk::Send,
        undo: UndoKind::None,
        shortcut: Some("Ctrl+Enter".into()),
    }]);
    m
}

fn same_tree(a: &Mirror, b: &Mirror) {
    let an: Vec<&Node> = a.iter().collect();
    let bn: Vec<&Node> = b.iter().collect();
    assert_eq!(an, bn);
    assert_eq!(a.focus(), b.focus());
    assert_eq!(a.actions(), b.actions());
}

#[test]
fn to_snapshot_rebuilds_the_same_tree() {
    let producer = rich(1);
    let mut strings = StringTable::default();
    strings.intern("left over from an earlier frame");
    let parts = producer.to_snapshot(&mut strings);
    let mut consumer = Mirror::new();
    apply_parts(&mut consumer, 1, &parts);
    same_tree(&producer, &consumer);
}

#[test]
fn applying_a_diff_gives_the_new_tree() {
    let old = rich(1);
    // Change, clear and move fields, add a node, remove one, move focus.
    let mut nodes: Vec<Node> = old.iter().cloned().collect();
    for n in &mut nodes {
        match n.id {
            1 => n.children = vec![3, 5, 2],
            2 => {
                n.key = None;
                n.bounds = None;
                n.description.clear();
                n.states = States::empty();
            }
            3 => {
                n.value = None;
                n.text = None;
                n.relations.clear();
                n.name = "Subject line".into();
            }
            _ => {}
        }
    }
    nodes.retain(|n| n.id != 4);
    nodes.push(Node {
        key: Some("cc".into()),
        ..node(5, Role::TextInput, "Cc")
    });
    let mut new = Mirror::from_tree(2, 1, nodes, Some(5));
    let mut actions = old.actions().to_vec();
    actions[0].label = "Send now".into();
    new.set_actions(actions);

    let mut strings = StringTable::default();
    let mut consumer = Mirror::new();
    apply_parts(&mut consumer, 1, &old.to_snapshot(&mut strings));
    let d = diff(&old, &new, &mut strings);
    assert!(fits_in_one_frame(&old, &new, &d));
    assert_eq!(d.removed, vec![4]);
    consumer
        .apply(&frame(consumer.seq() + 1, consumer.seq(), Body::Diff(d)))
        .unwrap();
    same_tree(&new, &consumer);
}

#[test]
fn a_diff_too_big_for_a_frame_says_so() {
    let old = Mirror::from_tree(1, 1, vec![node(1, Role::List, "")], None);
    let mut nodes = vec![with_children(
        node(1, Role::List, ""),
        &(2..=2_002).collect::<Vec<_>>(),
    )];
    nodes.extend((2..=2_002).map(|id| node(id, Role::ListItem, "x")));
    let new = Mirror::from_tree(2, 1, nodes, None);
    let d = diff(&old, &new, &mut StringTable::default());
    assert!(d.upserts.len() > MAX_PART_NODES);
    assert!(!fits_in_one_frame(&old, &new, &d));
    let other_root = Mirror::from_tree(2, 9, vec![node(9, Role::Window, "")], None);
    let d = diff(&old, &other_root, &mut StringTable::default());
    assert!(!fits_in_one_frame(&old, &other_root, &d));
}

#[test]
fn bad_frames_never_panic_and_wait_for_a_snapshot() {
    let bad: Vec<Body> = vec![
        // Text delta past the end of the value.
        Body::TextDelta(pb::TextDelta {
            node: 3,
            start: 2,
            delete_len: 9,
            insert: String::new(),
        }),
        // Text delta with a start past the end.
        Body::TextDelta(pb::TextDelta {
            node: 3,
            start: u32::MAX,
            delete_len: u32::MAX,
            insert: String::new(),
        }),
        // Text delta on a node that isn't there.
        Body::TextDelta(pb::TextDelta {
            node: 99,
            ..Default::default()
        }),
        // A string ref that was never sent.
        Body::Diff(pb::Diff {
            upserts: vec![pb::Node {
                id: 2,
                name_ref: Some(500),
                ..Default::default()
            }],
            ..Default::default()
        }),
        // Removing the root.
        Body::Diff(pb::Diff {
            removed: vec![1],
            ..Default::default()
        }),
        // Node id 0.
        Body::Diff(pb::Diff {
            upserts: vec![pb::Node::default()],
            ..Default::default()
        }),
        // The same node twice in one frame.
        Body::Diff(pb::Diff {
            upserts: vec![
                pb::Node {
                    id: 2,
                    ..Default::default()
                },
                pb::Node {
                    id: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        // A snapshot whose root isn't among its nodes.
        Body::Snapshot(pb::Snapshot {
            root: 77,
            nodes: vec![pb::Node {
                id: 1,
                ..Default::default()
            }],
            ..Default::default()
        }),
    ];
    for body in bad {
        let mut m = form(1, States::ENABLED);
        let base = if matches!(body, Body::Snapshot(_)) {
            0
        } else {
            1
        };
        let err = m.apply(&frame(2, base, body.clone())).unwrap_err();
        assert!(matches!(err, MirrorError::Bad(_)), "{body:?} gave {err:?}");
        // The tree is the last good one, and only a snapshot applies now.
        assert_eq!(m.node(3).unwrap().value, text("Hi"));
        assert_eq!(m.node(2).unwrap().name, "Save");
        assert_eq!(m.seq(), 1);
        let next = m
            .apply(&frame(2, 1, Body::Diff(pb::Diff::default())))
            .unwrap_err();
        assert_eq!(next, MirrorError::NeedSnapshot);
    }
}

#[test]
fn a_cycle_of_children_does_not_hang() {
    let mut m = form(1, States::ENABLED);
    let d = pb::Diff {
        upserts: vec![
            pb::Node {
                id: 2,
                children: Some(pb::IdList { ids: vec![1, 2, 3] }),
                ..Default::default()
            },
            pb::Node {
                id: 3,
                children: Some(pb::IdList { ids: vec![2] }),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    m.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    assert_eq!(m.iter().count(), 3);
    let refs = Refs::new(&m);
    let out = compact_outline(&m, &Shape::default(), &refs);
    assert_eq!(out.lines().count(), 3);
    let parts = m.to_snapshot(&mut StringTable::default());
    let mut copy = Mirror::new();
    apply_parts(&mut copy, 1, &parts);
    assert_eq!(copy.iter().count(), 3);
}

#[test]
fn orphans_are_dropped() {
    let mut m = form(1, States::ENABLED);
    // Node 9 is upserted but no parent lists it.
    let d = pb::Diff {
        upserts: vec![pb::Node {
            id: 9,
            role: Some(Role::Button as i32),
            ..Default::default()
        }],
        ..Default::default()
    };
    m.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    assert!(m.node(9).is_none());
}

#[test]
fn snapshot_parts_cannot_grow_without_bound() {
    let mut m = form(1, States::ENABLED);
    let mut base = 0;
    let mut seq = 10;
    let mut result = Ok(());
    // Each part adds 2,000 new nodes; the mirror refuses before MAX_NODES is
    // passed by more than one part.
    for part in 0..(MAX_NODES / MAX_PART_NODES + 2) as u64 {
        let first = part * MAX_PART_NODES as u64 + 1;
        let body = Body::Snapshot(pb::Snapshot {
            root: 1,
            nodes: (first..first + MAX_PART_NODES as u64)
                .map(|id| pb::Node {
                    id,
                    ..Default::default()
                })
                .collect(),
            more: true,
            ..Default::default()
        });
        match m.apply(&frame(seq, base, body)) {
            Ok(_) => {}
            Err(e) => {
                result = Err(e);
                break;
            }
        }
        base = seq;
        seq += 1;
    }
    assert!(matches!(result, Err(MirrorError::Bad(_))), "{result:?}");
    assert_eq!(m.node(2).unwrap().name, "Save");
}

#[test]
fn diffs_cannot_grow_a_value_without_bound() {
    let mut m = form(1, States::ENABLED);
    let chunk = "x".repeat(60 * 1024);
    let mut seq = 1;
    let mut failed = None;
    for _ in 0..(MAX_VALUE_BYTES / chunk.len() + 2) {
        let delta = pb::TextDelta {
            node: 3,
            start: u32::MAX,
            delete_len: 0,
            insert: chunk.clone(),
        };
        // start = the value's length in code points (all ASCII here).
        let len = match &m.node(3).unwrap().value {
            Some(NodeValue::Text(t)) => t.chars().count() as u32,
            _ => 0,
        };
        let delta = pb::TextDelta {
            start: len,
            ..delta
        };
        match m.apply(&frame(seq + 1, seq, Body::TextDelta(delta))) {
            Ok(_) => seq += 1,
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    assert!(matches!(failed, Some(MirrorError::Bad(_))), "{failed:?}");
}

#[test]
fn unknown_frames_are_skipped_and_chain() {
    let mut m = form(1, States::ENABLED);
    let f = Frame {
        header: pap_schema::Header {
            version: pap_schema::SCHEMA_VERSION,
            kind: 99,
            seq: 2,
            base_seq: 1,
            body_len: 0,
        },
        body: Body::Unknown(99),
    };
    m.apply(&f).unwrap();
    m.apply(&frame(3, 2, Body::Diff(pb::Diff::default())))
        .unwrap();
}

#[test]
fn unknown_role_number_reads_as_unknown() {
    let mut m = form(1, States::ENABLED);
    let d = pb::Diff {
        upserts: vec![pb::Node {
            id: 2,
            role: Some(999),
            ..Default::default()
        }],
        ..Default::default()
    };
    m.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    assert_eq!(m.node(2).unwrap().role, Role::Unknown);
}

#[test]
fn a_full_string_table_forces_a_snapshot() {
    let old = form(1, States::ENABLED);
    let with_name = |name: &str| {
        let mut nodes: Vec<Node> = old.iter().cloned().collect();
        nodes.iter_mut().find(|n| n.id == 2).unwrap().name = name.into();
        Mirror::from_tree(1, 1, nodes, None)
    };
    let mut strings = StringTable::default();
    for i in 0..pap_schema::MAX_STRINGS {
        strings.intern(&format!("s{i}"));
    }
    // Those strings went out in earlier frames.
    strings.take_new();
    let new = with_name("Saved");
    let d = diff(&old, &new, &mut strings);
    assert_eq!(d.upserts[0].name_ref, Some(0), "the table is full");
    assert!(!fits_in_one_frame(&old, &new, &d));
    // Clearing a name is ref 0 too, and that still fits.
    let cleared = with_name("");
    let d = diff(&old, &cleared, &mut strings);
    assert_eq!(d.upserts[0].name_ref, Some(0));
    assert!(fits_in_one_frame(&old, &cleared, &d));
}

#[test]
fn a_hostile_children_list_is_stored_as_a_real_tree() {
    let mut m = form(1, States::ENABLED);
    let d = pb::Diff {
        upserts: vec![
            pb::Node {
                id: 1,
                children: Some(pb::IdList {
                    ids: [vec![2, 3, 2, 1, 99], vec![3; 50_000]].concat(),
                }),
                ..Default::default()
            },
            pb::Node {
                id: 2,
                children: Some(pb::IdList {
                    ids: vec![3, 3, 1, 2],
                }),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    m.apply(&frame(2, 1, Body::Diff(d))).unwrap();
    assert_eq!(m.root().unwrap().children, vec![2, 3]);
    assert!(m.node(2).unwrap().children.is_empty());
    assert!(m.node(3).unwrap().children.is_empty());
    let entries: usize = m.iter().map(|n| n.children.len()).sum();
    assert_eq!(entries, m.len() - 1);
}

// ---- split diffs (Diff.more) ----

fn kids(id: u64, children: &[u64]) -> pb::Node {
    pb::Node {
        id,
        children: Some(pb::IdList {
            ids: children.to_vec(),
        }),
        ..Default::default()
    }
}

fn leaf(id: u64) -> pb::Node {
    pb::Node {
        id,
        role: Some(pb::Role::Button as i32),
        ..Default::default()
    }
}

fn part(upserts: Vec<pb::Node>, more: bool) -> Body {
    Body::Diff(pb::Diff {
        upserts,
        more,
        ..Default::default()
    })
}

/// Root 1 with parents 2 and 3; node 4 sits under 2.
fn two_parents() -> Mirror {
    Mirror::from_tree(
        1,
        1,
        vec![
            with_children(node(1, Role::Window, "W"), &[2, 3]),
            with_children(node(2, Role::Group, "old"), &[4]),
            node(3, Role::Group, "new"),
            node(4, Role::Button, "N"),
        ],
        None,
    )
}

#[test]
fn split_diff_moves_a_node_between_parents_as_one_change() {
    let mut m = two_parents();
    let a = m
        .apply(&frame(2, 1, part(vec![kids(3, &[4])], true)))
        .unwrap();
    assert!(a.held && !a.complete);
    assert_eq!(m.seq(), 1);
    assert_eq!(m.node(3).unwrap().children, Vec::<u64>::new());
    let a = m
        .apply(&frame(3, 2, part(vec![kids(2, &[])], false)))
        .unwrap();
    assert!(!a.held && a.complete);
    assert_eq!(m.seq(), 3);
    assert_eq!(m.node(3).unwrap().children, vec![4]);
    assert!(m.node(2).unwrap().children.is_empty());
    let parents = m.iter().filter(|n| n.children.contains(&4)).count();
    assert_eq!(parents, 1);
}

#[test]
fn split_diff_new_subtree_before_its_parent() {
    let mut m = two_parents();
    m.apply(&frame(2, 1, part(vec![leaf(11), leaf(12)], true)))
        .unwrap();
    assert!(m.node(11).is_none());
    m.apply(&frame(
        3,
        2,
        part(vec![kids(10, &[11, 12]), kids(3, &[10])], false),
    ))
    .unwrap();
    for id in [10, 11, 12] {
        assert!(m.node(id).is_some(), "node {id} was swept");
    }
    assert_eq!(m.node(10).unwrap().children, vec![11, 12]);
}

#[test]
fn gap_inside_a_held_batch_asks_for_a_snapshot() {
    let mut m = two_parents();
    m.apply(&frame(5, 1, part(vec![kids(3, &[4])], true))).ok();
    // seq 5 names base 1 = the mirror's seq, so it was held.
    let err = m.apply(&frame(8, 7, part(vec![kids(2, &[])], false)));
    assert_eq!(err.unwrap_err(), MirrorError::NeedSnapshot);
    same_tree(&m, &two_parents());
    assert_eq!(m.seq(), 1);
    // The held frames are gone: only a snapshot applies now.
    assert_eq!(
        m.apply(&frame(9, 1, part(vec![], false))).unwrap_err(),
        MirrorError::NeedSnapshot
    );
}

#[test]
fn snapshot_while_held_drops_the_batch() {
    let mut m = two_parents();
    m.apply(&frame(2, 1, part(vec![leaf(20), kids(3, &[20])], true)))
        .unwrap();
    let snap = pb::Snapshot {
        root: 1,
        nodes: vec![kids(1, &[2]), leaf(2)],
        ..Default::default()
    };
    let a = m.apply(&frame(3, 0, Body::Snapshot(snap))).unwrap();
    assert!(a.complete && !a.held);
    assert!(m.node(20).is_none());
    assert!(m.node(3).is_none());
    assert_eq!(m.seq(), 3);
    // A new diff chains from the snapshot, with nothing held over.
    m.apply(&frame(4, 3, part(vec![], false))).unwrap();
    assert_eq!(m.seq(), 4);
}

#[test]
fn held_batch_obeys_the_change_limits() {
    let mut m = two_parents();
    let mut seq = 1;
    let mut err = None;
    while err.is_none() {
        let ups: Vec<pb::Node> = (0..2_000)
            .map(|i| leaf(1_000 + (seq - 1) * 2_000 + i))
            .collect();
        match m.apply(&frame(seq + 1, seq, part(ups, true))) {
            Ok(a) => assert!(a.held),
            Err(e) => err = Some(e),
        }
        seq += 1;
        assert!(seq < 100, "the limit never tripped");
    }
    assert_eq!(err.unwrap(), MirrorError::NeedSnapshot);
    same_tree(&m, &two_parents());
    assert_eq!(m.seq(), 1);
}

#[test]
fn held_batch_obeys_the_memory_cap() {
    let mut m = two_parents();
    // Few frames, but each lists many removed ids: tiny on the wire, big decoded.
    let removed: Vec<u64> = (10_000..10_000 + 100_000).collect();
    let mut err = None;
    for i in 0..64u64 {
        let d = pb::Diff {
            removed: removed.clone(),
            more: true,
            ..Default::default()
        };
        match m.apply(&frame(2 + i, 1 + i, Body::Diff(d))) {
            Ok(a) => assert!(a.held),
            Err(e) => {
                err = Some(e);
                break;
            }
        }
    }
    assert_eq!(err, Some(MirrorError::NeedSnapshot));
    same_tree(&m, &two_parents());
}

#[test]
fn held_batch_obeys_the_frame_cap() {
    let mut m = two_parents();
    let mut err = None;
    for i in 0..(MAX_HELD_FRAMES as u64 + 2) {
        match m.apply(&frame(2 + i, 1 + i, part(vec![], true))) {
            Ok(a) => assert!(a.held),
            Err(e) => {
                err = Some((i, e));
                break;
            }
        }
    }
    assert_eq!(
        err,
        Some((MAX_HELD_FRAMES as u64, MirrorError::NeedSnapshot))
    );
    same_tree(&m, &two_parents());
}

#[test]
fn a_dropped_batch_leaves_the_string_table_as_before() {
    let mut m = two_parents();
    let d = pb::Diff {
        new_strings: vec!["held".into()],
        more: true,
        ..Default::default()
    };
    assert!(m.apply(&frame(2, 1, Body::Diff(d))).unwrap().held);
    // A non-snapshot frame drops the batch and asks for a snapshot.
    m.apply(&frame(3, 2, Body::Settle(pb::Settle::default())))
        .unwrap();
    assert_eq!(
        m.apply(&frame(4, 3, part(vec![], false))).unwrap_err(),
        MirrorError::NeedSnapshot
    );
    // The snapshot's own table starts empty: its first string is index 1.
    let snap = pb::Snapshot {
        root: 1,
        nodes: vec![pb::Node {
            id: 1,
            role: Some(pb::Role::Window as i32),
            name_ref: Some(1),
            ..Default::default()
        }],
        new_strings: vec!["fresh".into()],
        ..Default::default()
    };
    m.apply(&frame(5, 0, Body::Snapshot(snap))).unwrap();
    assert_eq!(m.root().unwrap().name, "fresh");
    // A later diff interns after "fresh", not after the dropped string.
    let d = pb::Diff {
        new_strings: vec!["next".into()],
        upserts: vec![pb::Node {
            id: 1,
            name_ref: Some(2),
            ..Default::default()
        }],
        ..Default::default()
    };
    m.apply(&frame(6, 5, Body::Diff(d))).unwrap();
    assert_eq!(m.root().unwrap().name, "next");
}

// ---- what a frame costs, and what a mirror holds ------------------------------

/// A root with `n` buttons under a pane each, 2 nodes a row.
fn rows(n: u64) -> Mirror {
    let mut nodes = vec![with_children(
        node(1, Role::Window, "Rows"),
        &(0..n).map(|i| 2 + 2 * i).collect::<Vec<_>>(),
    )];
    for i in 0..n {
        let id = 2 + 2 * i;
        nodes.push(with_children(node(id, Role::Pane, "row"), &[id + 1]));
        nodes.push(node(id + 1, Role::Button, "Open"));
    }
    Mirror::from_tree(1, 1, nodes, None)
}

#[test]
fn a_focus_only_diff_costs_the_same_on_a_big_tree() {
    let mut m = rows(10_000);
    let mut run = |d: &dyn Fn(u64) -> pb::Diff| {
        let began = std::time::Instant::now();
        for i in 0..20 {
            let seq = m.seq();
            m.apply(&frame(seq + 1, seq, Body::Diff(d(i)))).unwrap();
        }
        began.elapsed()
    };
    let focus = run(&|i| pb::Diff {
        focus: Some(2 + i),
        ..Default::default()
    });
    // The same number of changes that do need the whole tree checked.
    let structural = run(&|i| pb::Diff {
        removed: vec![3 + 2 * i],
        ..Default::default()
    });
    // Thousands of times, really; a busy machine can't hide that.
    assert!(focus * 10 < structural, "{focus:?} against {structural:?}");
}

#[test]
fn a_focus_only_diff_keeps_the_rules_for_focus() {
    let mut m = form(1, States::ENABLED);
    let mut focus = |seq, f| {
        let d = pb::Diff {
            focus: Some(f),
            ..Default::default()
        };
        m.apply(&frame(seq, seq - 1, Body::Diff(d))).unwrap();
        m.focus()
    };
    assert_eq!(focus(2, 3), Some(3));
    assert_eq!(focus(3, 99), None, "no such node");
    assert_eq!(focus(4, 2), Some(2));
    assert_eq!(focus(5, 0), None, "cleared");
}

#[test]
fn memory_counts_the_tree_the_strings_and_what_is_held() {
    let p = rows(5000);
    let mut strings = StringTable::default();
    let parts = encode_parts(1, &p.to_snapshot(&mut strings));
    let parts: Vec<Frame> = parts
        .iter()
        .map(|f| decode_frame(f, MAX_PART_BYTES).unwrap())
        .collect();
    let mut m = Mirror::new();
    let empty = m.memory();
    for f in &parts {
        m.apply(f).unwrap();
    }
    let whole = m.memory();
    assert!(whole - empty > 10_000 * 320, "{whole}");
    // The next snapshot's parts are held beside the tree.
    let again = encode_parts(100, &p.to_snapshot(&mut strings));
    for f in &again[..again.len() - 1] {
        m.apply(&decode_frame(f, MAX_PART_BYTES).unwrap()).unwrap();
    }
    assert!(m.memory() > whole + whole / 2, "{}", m.memory());
    let last = decode_frame(&again[again.len() - 1], MAX_PART_BYTES).unwrap();
    m.apply(&last).unwrap();
    assert!(m.memory() < whole + whole / 10, "{}", m.memory());
    // A split change's frames too.
    let d = pb::Diff {
        removed: (0..1000).map(|i| 3 + 2 * i).collect(),
        more: true,
        ..Default::default()
    };
    let (before, seq) = (m.memory(), m.seq());
    m.apply(&frame(seq + 1, seq, Body::Diff(d))).unwrap();
    assert!(m.memory() >= before + 8000);
}

#[test]
fn forgetting_the_tree_keeps_a_snapshot_under_way() {
    let p = rows(5000);
    let mut strings = StringTable::default();
    let mut m = form(50, States::ENABLED);
    let parts = encode_parts(100, &p.to_snapshot(&mut strings));
    assert!(parts.len() > 2);
    let (last, first) = parts.split_last().unwrap();
    for f in first {
        m.apply(&decode_frame(f, MAX_PART_BYTES).unwrap()).unwrap();
    }
    m.forget_tree();
    assert!(m.is_empty() && m.focus().is_none() && m.actions().is_empty());
    let seq = m.seq();
    let d = frame(seq + 1, seq, Body::Diff(pb::Diff::default()));
    assert!(m.clone().apply(&d).is_err(), "only a snapshot applies");
    let last = decode_frame(last, MAX_PART_BYTES).unwrap();
    assert!(m.apply(&last).unwrap().complete);
    assert_eq!(m.len(), p.len());
}
