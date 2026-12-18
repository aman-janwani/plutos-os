//! A provider's frames into a PAP ring (`pap_schema::ring`), in order.
//!
//! Parts and answers wait for room ([`WriteOutcome::Full`]); a change that
//! finds none is lost, which sets the ring's resync flag. Once a frame is
//! lost, the frames after it can't follow it, so all that waits goes too:
//! the answers among them are kept for [`RingTransport::take_lost_answers`].
//!
//! Nothing tells a producer when the reader has made room, so whoever owns
//! this calls [`RingTransport::flush`] again while [`waiting`] says so (about
//! once a frame). A whole tree waits however big it is: it is what the
//! reader needs. Changes don't wait behind it (the provider holds them back
//! while the transport isn't [ready](crate::Transport::ready)); were more
//! than four rings of them to wait, all that waits goes, as if lost, and
//! the ring's resync flag says so.
//!
//! [`waiting`]: RingTransport::waiting

use std::collections::VecDeque;
use std::io;
use std::os::fd::OwnedFd;

use pap_schema::ring::{RingProducer, WriteOutcome};
use pap_schema::{Body, Header, MAX_PART_BYTES, decode_frame, pb};

use crate::{Carry, Delivery, Transport};

/// See the module docs.
pub struct RingTransport {
    ring: RingProducer,
    queue: VecDeque<(Vec<u8>, Carry)>,
    /// The bytes of the changes in `queue`.
    changes: usize,
    /// The most bytes of changes `queue` may hold.
    most: usize,
    /// The seq of the last frame written.
    written: u64,
    /// A frame was lost since [`take_lost`](Self::take_lost).
    lost: bool,
    lost_answers: Vec<pb::InvokeResult>,
}

impl RingTransport {
    /// A ring of `size` bytes (a power of two from 128 KiB to 4 MiB), and
    /// the memfd and eventfd to hand the compositor
    /// (`plutos_agent_scene_v1.set_ring`).
    pub fn create(size: usize) -> io::Result<(RingTransport, OwnedFd, OwnedFd)> {
        let (ring, memfd, wake) = RingProducer::create(size)?;
        let t = RingTransport {
            ring,
            queue: VecDeque::new(),
            changes: 0,
            most: size.saturating_mul(4),
            written: 0,
            lost: false,
            lost_answers: Vec::new(),
        };
        Ok((t, memfd, wake))
    }

    /// Writes what waits, as far as there is room. False when a frame was
    /// lost.
    pub fn flush(&mut self) -> bool {
        while let Some((frame, carry)) = self.queue.front() {
            let out = match carry {
                Carry::Change => self.ring.write(frame),
                Carry::Part | Carry::Answer => self.ring.write_part(frame),
            };
            let seq = Header::decode(frame).map_or(self.written, |h| h.seq);
            match out {
                WriteOutcome::Written => {
                    self.written = seq;
                    if let Some((f, Carry::Change)) = self.queue.pop_front() {
                        self.changes -= f.len();
                    }
                }
                WriteOutcome::Full => break,
                WriteOutcome::Dropped => {
                    self.drop_all();
                    return false;
                }
            }
        }
        if self.changes > self.most {
            self.drop_all();
            // The reader learns of it as of any drop: a frame shorter than
            // a header is dropped and sets the resync flag.
            let _ = self.ring.write(&[]);
            return false;
        }
        true
    }

    /// Whether frames wait for room.
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The seq of the last frame written.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Whether a frame was lost since this was last asked.
    pub fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }

    /// The answers that went with lost frames, to send again.
    pub fn take_lost_answers(&mut self) -> Vec<pb::InvokeResult> {
        std::mem::take(&mut self.lost_answers)
    }

    /// Forgets what waits, answers too: the reader it was for is gone.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.changes = 0;
        self.lost = false;
        self.lost_answers.clear();
    }

    fn drop_all(&mut self) {
        for (frame, carry) in self.queue.drain(..) {
            if carry == Carry::Answer
                && let Ok(f) = decode_frame(&frame, MAX_PART_BYTES)
                && let Body::InvokeResult(r) = f.body
            {
                self.lost_answers.push(r);
            }
        }
        self.changes = 0;
        self.lost = true;
    }
}

impl Transport for RingTransport {
    fn send(&mut self, frame: Vec<u8>, carry: Carry) -> Delivery {
        if carry == Carry::Change {
            self.changes += frame.len();
        }
        self.queue.push_back((frame, carry));
        if self.flush() {
            Delivery::Taken
        } else {
            Delivery::Lost
        }
    }

    fn ready(&self) -> bool {
        self.queue.is_empty()
    }
}
