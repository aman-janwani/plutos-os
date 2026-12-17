//! The transport over a PAP ring: parts and answers wait for room, a change
//! without room is lost and says resync, and a reader that never reads
//! costs a bounded queue.
#![cfg(target_os = "linux")]

use pap_accesskit::{Carry, Delivery, RingTransport, Transport};
use pap_schema::ring::{MIN_RING_BYTES, RingConsumer};
use pap_schema::{Body, Header, encode_frame, pb};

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
fn a_reader_that_never_reads_costs_at_most_four_rings_and_no_answer() {
    let (mut t, _c) = ring();
    let mut seq = 1;
    // A whole tree that waits, an answer behind it, then changes.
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
    assert!(lost, "the queue grew past four rings");
    assert!(t.take_lost());
    assert!(!t.waiting());
    let answers = t.take_lost_answers();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].request_id, 77);
    assert!(t.take_lost_answers().is_empty());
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
