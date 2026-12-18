//! The transport over a PAP ring: parts and answers wait for room, a change
//! without room is lost and says resync, and a reader that never reads
//! costs a bounded queue.
#![cfg(target_os = "linux")]

use accesskit::{ActivationHandler, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
use pap_accesskit::{Carry, Delivery, Provider, RingTransport, Transport};
use pap_schema::ring::{MIN_RING_BYTES, RingConsumer};
use pap_schema::{Body, Header, MAX_PART_BYTES, decode_frame, encode_frame, pb};
use pap_tree::Mirror;

/// A frame of about `bytes` bytes at `seq`.
fn frame(seq: u64, bytes: usize) -> Vec<u8> {
    let d = pb::Diff {
        new_strings: vec!["x".repeat(bytes)],
        ..pb::Diff::default()
    };
    encode_frame(seq, seq - 1, &Body::Diff(d))
}

fn answer(seq: u64, request_id: u64) -> Vec<u8> {
    let r = pb::InvokeResult {
        request_id,
        status: pb::InvokeStatus::Done as i32,
        ..pb::InvokeResult::default()
    };
    encode_frame(seq, seq - 1, &Body::InvokeResult(r))
}

fn seqs(frames: &[Vec<u8>]) -> Vec<u64> {
    frames
        .iter()
        .map(|f| Header::decode(f).unwrap().seq)
        .collect()
}

fn ring() -> (RingTransport, RingConsumer) {
    let (t, memfd, wake) = RingTransport::create(MIN_RING_BYTES).unwrap();
    (t, RingConsumer::open(memfd, wake).unwrap())
}

#[test]
fn parts_wait_for_room_and_keep_their_order() {
    let (mut t, mut c) = ring();
    for seq in 1..=3 {
        assert_eq!(t.send(frame(seq, 50_000), Carry::Part), Delivery::Taken);
    }
    // Two fit a 128 KiB ring; the third and a change after it wait.
    assert!(t.waiting());
    assert_eq!(t.send(frame(4, 100), Carry::Change), Delivery::Taken);
    assert_eq!(t.written(), 2);
    assert_eq!(seqs(&c.read()), [1, 2]);
    assert!(t.flush());
    assert!(!t.waiting());
    assert_eq!(t.written(), 4);
    assert_eq!(seqs(&c.read()), [3, 4]);
    assert!(!c.take_resync());
    assert!(!t.take_lost());
}

#[test]
fn a_change_without_room_is_lost_and_says_resync() {
    let (mut t, mut c) = ring();
    let mut seq = 0;
    let lost = loop {
        seq += 1;
        assert!(seq < 10, "the ring never filled");
        match t.send(frame(seq, 40_000), Carry::Change) {
            Delivery::Taken => {}
            Delivery::Lost => break seq,
        }
    };
    assert!(t.take_lost());
    assert!(!t.take_lost(), "said once");
    assert!(!t.waiting(), "nothing is kept of a stream that broke");
    let read = c.read();
    assert!(c.take_resync());
    assert_eq!(seqs(&read), (1..lost).collect::<Vec<_>>());
    assert_eq!(t.written(), lost - 1);
}

#[test]
fn a_whole_tree_waits_however_big_it_is() {
    let (mut t, mut c) = ring();
    // Six rings of parts: all are taken, none is lost, and they come out in
    // order as the reader makes room.
    let parts = 6 * MIN_RING_BYTES / 60_000 + 1;
    for seq in 1..=parts as u64 {
        assert_eq!(t.send(frame(seq, 60_000), Carry::Part), Delivery::Taken);
    }
    assert!(t.waiting());
    let mut read = Vec::new();
    for _ in 0..4 * parts {
        read.extend(seqs(&c.read()));
        assert!(t.flush());
        if !t.waiting() {
            break;
        }
    }
    read.extend(seqs(&c.read()));
    assert_eq!(read, (1..=parts as u64).collect::<Vec<_>>());
    assert!(!t.take_lost());
    assert!(!c.take_resync());
}

#[test]
fn changes_behind_a_tree_are_capped_and_answers_kept() {
    let (mut t, mut c) = ring();
    let mut seq = 1;
    // A whole tree that waits, an answer behind it, then changes no reader
    // takes.
    while t.send(frame(seq, 60_000), Carry::Part) == Delivery::Taken && !t.waiting() {
        seq += 1;
    }
    seq += 1;
    assert_eq!(t.send(answer(seq, 77), Carry::Answer), Delivery::Taken);
    let mut lost = false;
    for _ in 0..40 {
        seq += 1;
        if t.send(frame(seq, 60_000), Carry::Change) == Delivery::Lost {
            lost = true;
            break;
        }
    }
    assert!(lost, "the changes grew past four rings");
    assert!(t.take_lost());
    c.read();
    assert!(c.take_resync(), "the reader is told");
    assert!(!t.waiting());
    let answers = t.take_lost_answers();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].request_id, 77);
    assert!(t.take_lost_answers().is_empty());
}

struct NoTree;

impl ActivationHandler for NoTree {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        None
    }
}

/// A window whose label says `step`, over a text of six rings.
fn tall(step: usize) -> TreeUpdate {
    let mut root = Node::new(Role::Window);
    root.set_children(vec![NodeId(1), NodeId(2)]);
    let mut label = Node::new(Role::Label);
    label.set_label(format!("step {step}"));
    let mut text = Node::new(Role::MultilineTextInput);
    text.set_label("Text");
    text.set_value("x".repeat(6 * MIN_RING_BYTES));
    TreeUpdate {
        nodes: vec![(NodeId(0), root), (NodeId(1), label), (NodeId(2), text)],
        tree: Some(TreeInfo::new(NodeId(0))),
        tree_id: TreeId::ROOT,
        focus: NodeId(0),
    }
}

#[test]
fn a_whole_tree_of_six_rings_reaches_a_slow_reader() {
    let (t, memfd, wake) = RingTransport::create(MIN_RING_BYTES).unwrap();
    let mut c = RingConsumer::open(memfd, wake).unwrap();
    let mut p = Provider::new(t);
    p.update_if_active(|| tall(0)).unwrap();
    p.activate(&mut NoTree).unwrap();
    let mut mirror = Mirror::new();
    let mut snapshots = 0;
    let mut take = |c: &mut RingConsumer, mirror: &mut Mirror| {
        for bytes in c.read() {
            let f = decode_frame(&bytes, MAX_PART_BYTES).unwrap();
            if matches!(f.body, Body::Snapshot(_)) && f.header.base_seq == 0 {
                snapshots += 1;
            }
            mirror.apply(&f).unwrap();
        }
    };
    // The app changes all the time; the reader reads every third turn.
    let last = 300;
    for step in 1..=last {
        p.update_if_active(|| tall(step)).unwrap();
        if step % 3 == 0 {
            take(&mut c, &mut mirror);
        }
        p.transport_mut().flush();
        p.catch_up().unwrap();
        assert!(
            !p.transport_mut().take_lost(),
            "a frame was lost at step {step}"
        );
        assert!(!c.take_resync(), "resync at step {step}");
    }
    for _ in 0..100 {
        take(&mut c, &mut mirror);
        p.transport_mut().flush();
        p.catch_up().unwrap();
        if !p.transport().waiting() {
            break;
        }
    }
    take(&mut c, &mut mirror);
    assert_eq!(snapshots, 1, "the tree was sent once");
    assert!(mirror.iter().any(|n| n.name == format!("step {last}")));
    let text = mirror.iter().find(|n| n.name == "Text").unwrap();
    assert_eq!(text.value_text().map(str::len), Some(6 * MIN_RING_BYTES));
}

#[test]
fn clear_forgets_what_waits() {
    let (mut t, mut c) = ring();
    for seq in 1..=3 {
        t.send(frame(seq, 50_000), Carry::Part);
    }
    t.send(answer(4, 1), Carry::Answer);
    t.clear();
    assert!(!t.waiting());
    assert_eq!(seqs(&c.read()), [1, 2]);
    assert!(t.flush());
    assert!(c.read().is_empty());
    assert!(t.take_lost_answers().is_empty());
}
