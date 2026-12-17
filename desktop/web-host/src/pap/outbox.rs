//! What waits between a surface and its ring (F33). No GTK and no Wayland
//! here: [`super::wayland`] gives it the ring and the time.
//!
//! - A snapshot's parts may be more than the ring holds: the rest waits, in
//!   order, and goes as the helper makes room ([`Outbox::flush`]). What
//!   comes after it waits behind it.
//! - Any other frame that finds no room is lost, and the helper is told so
//!   by the ring itself: the surface then sends its whole tree again.
//! - The answer to an invoke is never lost: it waits, and outlives the
//!   snapshot it waited behind, and a time when nobody reads (the helper
//!   asks for a whole tree by stopping and starting to read): it goes once
//!   somebody reads again.
//! - Nothing else goes while nobody reads: whoever comes starts at a whole
//!   tree.
//! - At most [`MAX_BEHIND`] bytes wait behind a snapshot. Past that the tree
//!   as it is now is smaller than its history, so it is sent again instead.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use pap_schema::ring::{RingProducer, WriteOutcome};
use pap_schema::{Body, FrameKind, Header, MAX_PART_BYTES, decode_frame};

/// About the most that waits behind a snapshot.
pub const MAX_BEHIND: usize = 256 * 1024;

/// What the caller has to do after a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Everything is in the ring.
    Nothing,
    /// Something waits for room: call [`Outbox::flush`] in a moment.
    Retry,
    /// A frame was lost: the whole tree has to go again.
    Lost,
}

struct Waiting {
    seq: u64,
    kind: u16,
    frame: Vec<u8>,
}

/// One ring and what waits for it.
pub struct Outbox {
    ring: RingProducer,
    waiting: VecDeque<Waiting>,
    /// The bytes that came after the waiting snapshot's last part.
    behind: usize,
    /// The last snapshot's last part hasn't come.
    open: bool,
    /// The newest seq in the ring.
    written: u64,
    /// Somebody reads the ring.
    observed: bool,
}

impl Outbox {
    pub fn new(ring: RingProducer) -> Outbox {
        Outbox {
            ring,
            waiting: VecDeque::new(),
            behind: 0,
            open: false,
            written: 0,
            observed: false,
        }
    }

    /// Somebody reads the ring from now on, or nobody does. Either way what
    /// waits goes but the answers: a reader that comes starts at a whole
    /// tree, which the surface sends.
    pub fn observe(&mut self, on: bool) -> Next {
        self.observed = on;
        self.forget();
        self.flush()
    }

    /// The newest seq that is in the ring.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// One frame of the surface, in order.
    pub fn send(&mut self, frame: Vec<u8>) -> Next {
        let Ok(h) = Header::decode(&frame) else {
            return self.lost();
        };
        if !self.observed {
            if h.kind == FrameKind::InvokeResult as u16 {
                self.waiting.push_back(Waiting {
                    seq: h.seq,
                    kind: h.kind,
                    frame,
                });
            }
            return Next::Nothing;
        }
        if h.kind == FrameKind::Snapshot as u16 {
            if h.base_seq == 0 {
                // It replaces all that waits but the answers.
                self.forget();
            }
            self.open = matches!(
                decode_frame(&frame, MAX_PART_BYTES).map(|f| f.body),
                Ok(Body::Snapshot(s)) if s.more
            );
            self.behind = 0;
        } else if !self.open && !self.waiting.is_empty() && h.kind != FrameKind::InvokeResult as u16
        {
            self.behind += frame.len();
            if self.behind > MAX_BEHIND {
                return self.lost();
            }
        }
        let waits = !self.waiting.is_empty()
            || self.open
            || h.kind == FrameKind::Snapshot as u16
            || h.kind == FrameKind::InvokeResult as u16;
        if waits {
            self.waiting.push_back(Waiting {
                seq: h.seq,
                kind: h.kind,
                frame,
            });
            return self.flush();
        }
        match self.ring.write(&frame) {
            WriteOutcome::Written => {
                self.written = self.written.max(h.seq);
                Next::Nothing
            }
            WriteOutcome::Full | WriteOutcome::Dropped => Next::Lost,
        }
    }

    /// Writes what waits, as far as there is room.
    pub fn flush(&mut self) -> Next {
        if !self.observed {
            return Next::Nothing;
        }
        while let Some(w) = self.waiting.front() {
            match self.ring.write_part(&w.frame) {
                WriteOutcome::Written => {
                    self.written = self.written.max(w.seq);
                    self.waiting.pop_front();
                }
                WriteOutcome::Full => return Next::Retry,
                // No frame the surface makes is too big for a ring.
                WriteOutcome::Dropped => {
                    self.waiting.pop_front();
                    return self.lost();
                }
            }
        }
        self.behind = 0;
        Next::Nothing
    }

    fn forget(&mut self) {
        self.waiting
            .retain(|w| w.kind == FrameKind::InvokeResult as u16);
        self.behind = 0;
        self.open = false;
    }

    fn lost(&mut self) -> Next {
        self.forget();
        Next::Lost
    }
}

/// Which frames' picture is on screen. One question at a time: "is
/// everything up to seq N drawn?", asked of the page
/// ([`super::wayland`] says how). A question with no answer within
/// `within` (the page went somewhere else, or hangs) counts as a no, so the
/// page is asked again and the tree goes on being committed once it draws.
#[derive(Debug)]
pub struct Drawn {
    /// The question out: its number, the seq it is about, when it went.
    asked: Option<(u64, u64, Instant)>,
    questions: u64,
    shown: u64,
    committed: u64,
    within: Duration,
}

impl Drawn {
    pub fn new(within: Duration) -> Drawn {
        Drawn {
            asked: None,
            questions: 0,
            shown: 0,
            committed: 0,
            within,
        }
    }

    /// The question to ask now, if there is one: its number for the answer.
    pub fn ask(&mut self, written: u64, now: Instant) -> Option<u64> {
        if self.asked.is_some() || written <= self.shown {
            return None;
        }
        self.questions += 1;
        self.asked = Some((self.questions, written, now));
        Some(self.questions)
    }

    /// The answer to question `q`: yes, or the page is gone and never says.
    /// An answer to a question given up on counts for nothing: what it says
    /// is drawn may be older than the question out now.
    pub fn answer(&mut self, q: u64, yes: bool) {
        let Some((out, seq, _)) = self.asked else {
            return;
        };
        if out != q {
            return;
        }
        self.asked = None;
        if yes {
            self.shown = self.shown.max(seq);
        }
    }

    /// Whether question `q` is still out after its time: then it is given
    /// up on, as a no.
    pub fn overdue(&mut self, q: u64, now: Instant) -> bool {
        match self.asked {
            Some((out, _, at)) if out == q && now.saturating_duration_since(at) >= self.within => {
                self.asked = None;
                true
            }
            _ => false,
        }
    }

    /// How long the page has for an answer.
    pub fn within(&self) -> Duration {
        self.within
    }

    /// The seq to commit now, once.
    pub fn commit(&mut self) -> Option<u64> {
        (self.shown > self.committed).then(|| {
            self.committed = self.shown;
            self.shown
        })
    }
}

#[cfg(test)]
mod tests {
    use std::os::fd::OwnedFd;

    use pap_schema::ring::{MIN_RING_BYTES, RingConsumer};
    use pap_schema::{encode_frame, pb};

    use super::*;

    fn outbox() -> (Outbox, RingConsumer) {
        let (p, ring, wake): (_, OwnedFd, OwnedFd) = RingProducer::create(MIN_RING_BYTES).unwrap();
        let mut o = Outbox::new(p);
        assert_eq!(o.observe(true), Next::Nothing);
        (o, RingConsumer::open(ring, wake).unwrap())
    }

    fn part(seq: u64, base: u64, more: bool, kb: usize) -> Vec<u8> {
        let body = Body::Snapshot(pb::Snapshot {
            root: 1,
            new_strings: vec!["x".repeat(1024); kb],
            more,
            ..pb::Snapshot::default()
        });
        encode_frame(seq, base, &body)
    }

    fn diff(seq: u64, kb: usize) -> Vec<u8> {
        let body = Body::Diff(pb::Diff {
            new_strings: vec!["x".repeat(1024); kb],
            ..pb::Diff::default()
        });
        encode_frame(seq, seq - 1, &body)
    }

    fn result(seq: u64) -> Vec<u8> {
        encode_frame(
            seq,
            seq - 1,
            &Body::InvokeResult(pb::InvokeResult::default()),
        )
    }

    fn seqs(c: &mut RingConsumer) -> Vec<u64> {
        c.read()
            .iter()
            .map(|f| Header::decode(f).unwrap().seq)
            .collect()
    }

    #[test]
    fn a_snapshot_bigger_than_the_ring_goes_as_there_is_room() {
        let (mut o, mut c) = outbox();
        let mut got = Vec::new();
        // 10 parts of 40 KiB, 124 KiB of room.
        for i in 1..=10 {
            o.send(part(i, i - 1, i < 10, 40));
        }
        assert_eq!(o.written(), 3);
        // What comes after waits behind it, and an answer too.
        assert_eq!(o.send(diff(11, 1)), Next::Retry);
        assert_eq!(o.send(result(12)), Next::Retry);
        for _ in 0..10 {
            got.extend(seqs(&mut c));
            if o.flush() == Next::Nothing {
                break;
            }
        }
        got.extend(seqs(&mut c));
        assert_eq!(got, (1..=12).collect::<Vec<_>>());
        assert!(!c.take_resync(), "nothing was lost");
        assert_eq!(o.written(), 12);
    }

    #[test]
    fn a_diff_with_no_room_is_lost_and_the_ring_says_so() {
        let (mut o, mut c) = outbox();
        for i in 2..=4 {
            assert_eq!(o.send(diff(i, 40)), Next::Nothing);
        }
        assert_eq!(o.send(diff(5, 40)), Next::Lost);
        assert_eq!(o.written(), 4);
        // The tree goes again, and waits for room like any snapshot.
        assert_eq!(o.send(part(6, 0, false, 40)), Next::Retry);
        assert_eq!(seqs(&mut c), [2, 3, 4]);
        assert!(c.take_resync());
        assert_eq!(o.flush(), Next::Nothing);
        assert_eq!(seqs(&mut c), [6]);
    }

    #[test]
    fn an_answer_is_never_lost() {
        let (mut o, mut c) = outbox();
        for i in 2..=4 {
            o.send(diff(i, 40));
        }
        while o.send(diff(5, 1)) == Next::Nothing {}
        // Not even by the snapshot that replaces the rest.
        assert_eq!(o.send(result(6)), Next::Retry);
        assert_eq!(o.send(diff(7, 1)), Next::Retry);
        assert_eq!(o.send(part(8, 0, false, 1)), Next::Retry);
        c.read();
        assert_eq!(o.flush(), Next::Nothing);
        assert_eq!(seqs(&mut c), [6, 8]);
    }

    #[test]
    fn a_resubscribe_keeps_an_answer_that_waits() {
        let (mut o, mut c) = outbox();
        // A snapshot bigger than the ring, and an answer behind it.
        for i in 1..=4 {
            o.send(part(i, i - 1, i < 4, 40));
        }
        assert_eq!(o.send(result(5)), Next::Retry);
        // The helper asks for a whole tree again: nobody reads, then somebody does.
        o.observe(false);
        let mut got = seqs(&mut c);
        o.observe(true);
        o.send(part(6, 0, false, 1));
        o.flush();
        got.extend(seqs(&mut c));
        assert!(got.contains(&5), "the answer is lost: {got:?}");
        assert!(!got.contains(&4), "nothing else of the old tree: {got:?}");
    }

    #[test]
    fn an_answer_made_while_nobody_reads_goes_when_somebody_does() {
        let (mut o, mut c) = outbox();
        o.observe(false);
        assert_eq!(o.send(diff(1, 1)), Next::Nothing);
        assert_eq!(o.send(result(2)), Next::Nothing);
        assert_eq!(
            seqs(&mut c),
            Vec::<u64>::new(),
            "nothing goes while nobody reads"
        );
        assert_eq!(o.observe(true), Next::Nothing);
        assert_eq!(seqs(&mut c), [2]);
    }

    #[test]
    fn too_much_behind_a_snapshot_brings_the_tree_as_it_is() {
        let (mut o, mut c) = outbox();
        for i in 1..=4 {
            o.send(part(i, i - 1, i < 4, 40));
        }
        let mut seq = 5;
        while o.send(diff(seq, 10)) == Next::Retry {
            seq += 1;
            assert!(seq < 100, "it waits without end");
        }
        assert!(seq > 20);
        // The part that found no room left the ring full up to its end.
        assert_eq!(o.send(part(seq + 1, 0, false, 1)), Next::Retry);
        assert_eq!(seqs(&mut c), [1, 2, 3]);
        assert_eq!(o.flush(), Next::Nothing);
        assert_eq!(seqs(&mut c), [seq + 1], "and nothing of what waited");
    }

    #[test]
    fn a_seq_is_committed_once_and_only_when_drawn() {
        let t = Instant::now();
        let mut d = Drawn::new(Duration::from_secs(2));
        assert_eq!(d.ask(0, t), None);
        let q = d.ask(3, t).unwrap();
        assert_eq!(d.ask(5, t), None, "one question at a time");
        assert_eq!(d.commit(), None);
        d.answer(q, true);
        assert_eq!(d.commit(), Some(3));
        assert_eq!(d.commit(), None);
        let q = d.ask(5, t).unwrap();
        d.answer(q, false);
        assert_eq!(d.commit(), None);
        let q = d.ask(5, t).expect("asked again after a page that went");
        assert_eq!(d.ask(5, t), None);
        d.answer(q, true);
        assert_eq!(d.commit(), Some(5));
        assert_eq!(d.ask(5, t), None);
    }

    #[test]
    fn a_question_without_an_answer_is_asked_again() {
        let t = Instant::now();
        let s = Duration::from_secs(2);
        let mut d = Drawn::new(s);
        let first = d.ask(3, t).unwrap();
        assert!(!d.overdue(first, t + s / 2), "not yet");
        assert_eq!(d.ask(4, t + s / 2), None);
        assert!(d.overdue(first, t + s));
        assert!(!d.overdue(first, t + s), "once");
        let second = d.ask(4, t + s).expect("asked again");
        // The first answer comes after all: it was about 3 and must not say 4 is drawn.
        d.answer(first, true);
        assert_eq!(d.commit(), None);
        d.answer(second, true);
        assert_eq!(d.commit(), Some(4));
    }
}
