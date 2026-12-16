//! The helper's frames on fd 4 (Task 22): the same answers as on fd 3, sent
//! as `[u32 len][frame]` records on a second socket pair instead of base64
//! text, with one string table that lasts from a snapshot to the next.
//!
//! fd 4 carries nothing nobody asked for. agentd asks on fd 3 as before; the
//! helper checks what it always checks and reads; the answer on fd 3 names
//! its frames (`Response::PapStreamed`: the first one's seq and how many),
//! and agentd takes exactly those ([`FrameReader::answer`]). A frame that is
//! missing, late, extra or out of order is never taken for another: agentd
//! asks again for a whole snapshot, which starts the string table again on
//! both sides.
//!
//! Only a read that keeps (`PapRead::keep`) goes this way. A pure look
//! (`pikko pap dump`, a settle) is answered on fd 3 with its own strings,
//! and leaves the stream as it was.
//!
//! The helper never waits for agentd to read: frames wait in an outbox a
//! task of its own writes ([`PapOut`]). The outbox holds one answer at most.
//! When the next read comes and frames of the last answer are still there,
//! they are dropped, and the new answer is a whole snapshot.

use std::collections::VecDeque;
use std::os::unix::net::UnixStream as StdStream;
use std::sync::{Arc, Mutex};

use pap_schema::{HEADER_LEN, Header, StringTable};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::Notify;

use super::super::helper::{HelperError, InputHelper};
use super::super::helper_protocol::{GARBLED, MAX_RESPONSE_BYTES, Response};
use super::wire::{PapRead, PapUpdate};

/// The length before each frame.
const PREFIX: usize = 4;

// ---- the helper's side --------------------------------------------------------

#[derive(Default)]
struct Queue {
    frames: VecDeque<Vec<u8>>,
    /// Bytes in `frames` and in the record being written.
    bytes: usize,
}

#[derive(Default)]
struct Outbox {
    queue: Mutex<Queue>,
    more: Notify,
}

impl Outbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn put(&self, frames: &[Vec<u8>]) {
        let mut q = self.lock();
        for f in frames {
            let Ok(len) = u32::try_from(f.len()) else {
                // Can't happen (a frame is far smaller); the reader would
                // see one missing and ask again.
                continue;
            };
            let mut record = Vec::with_capacity(PREFIX + f.len());
            record.extend_from_slice(&len.to_le_bytes());
            record.extend_from_slice(f);
            q.bytes += record.len();
            q.frames.push_back(record);
        }
        drop(q);
        self.more.notify_one();
    }

    /// Drops the records not begun; true if there were any. The one being
    /// written is finished, so the stream stays whole records.
    fn drop_unsent(&self) -> bool {
        let mut q = self.lock();
        let dropped: usize = q.frames.iter().map(Vec::len).sum();
        q.bytes -= dropped;
        q.frames.clear();
        dropped > 0
    }

    /// Writes records as they come, until agentd hangs up.
    async fn write_to(&self, mut to: UnixStream) {
        loop {
            let more = self.more.notified();
            let next = self.lock().frames.pop_front();
            let Some(record) = next else {
                more.await;
                continue;
            };
            let sent = to.write_all(&record).await;
            self.lock().bytes -= record.len();
            if sent.is_err() {
                return;
            }
        }
    }
}

/// The helper's end of fd 4: its string table, the seq it is at and the
/// outbox. The one writer of the stream.
pub struct PapOut {
    outbox: Arc<Outbox>,
    writer: tokio::task::JoinHandle<()>,
    strings: StringTable,
    /// The seq of the last frame of the last answer, when the next answer
    /// may be a diff from it; None makes it a snapshot.
    at: Option<u64>,
}

/// How much waits to be written (tests and the log).
#[derive(Clone)]
pub struct Waiting(Arc<Outbox>);

impl Waiting {
    pub fn bytes(&self) -> usize {
        self.0.lock().bytes
    }
}

impl PapOut {
    /// Starts the task that writes to `to`, inside a tokio runtime.
    pub fn start(to: StdStream) -> std::io::Result<PapOut> {
        to.set_nonblocking(true)?;
        let to = UnixStream::from_std(to)?;
        let outbox = Arc::new(Outbox::default());
        let mine = outbox.clone();
        Ok(PapOut {
            outbox,
            writer: tokio::spawn(async move { mine.write_to(to).await }),
            strings: StringTable::default(),
            at: None,
        })
    }

    pub fn waiting(&self) -> Waiting {
        Waiting(self.outbox.clone())
    }

    /// Answers one read that keeps: its frames go to fd 4, and what is
    /// returned (for fd 3) names them. A helper that can't share a string
    /// table between answers has them on fd 3, as without fd 4.
    ///
    /// A diff is made only from the last answer of this stream: the string
    /// table is the one that answer left. Anything else is a snapshot, and
    /// so is the first answer after an error or after dropped frames.
    pub(crate) async fn answer(&mut self, helper: &dyn InputHelper, req: PapRead) -> Response {
        let dropped = self.outbox.drop_unsent();
        let since = req.since.filter(|s| self.at == Some(*s) && !dropped);
        let strings = match since {
            Some(_) => std::mem::take(&mut self.strings),
            None => StringTable::default(),
        };
        self.at = None;
        let (update, strings) = match helper
            .pap_read_lasting(PapRead { since, ..req }, strings)
            .await
        {
            Ok(a) => a,
            Err(e) => return Response::Error(e),
        };
        if !update.lasting {
            return Response::PapFrames {
                frames: update.to_base64(),
            };
        }
        let Some((first, count)) = in_a_row(&update.frames) else {
            return Response::Error(HelperError::Failed(GARBLED.into()));
        };
        self.outbox.put(&update.frames);
        self.strings = strings;
        self.at = Some(first + u64::from(count) - 1);
        Response::PapStreamed { first, count }
    }
}

impl Drop for PapOut {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

/// The first seq and the number of `frames`, when their seqs count up by
/// one.
fn in_a_row(frames: &[Vec<u8>]) -> Option<(u64, u32)> {
    let first = Header::decode(frames.first()?).ok()?.seq;
    for (i, f) in frames.iter().enumerate() {
        if Header::decode(f).ok()?.seq != first.checked_add(i as u64)? {
            return None;
        }
    }
    Some((first, u32::try_from(frames.len()).ok()?))
}

// ---- agentd's side ------------------------------------------------------------

/// Why an answer's frames weren't taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotTaken {
    /// The frames on the stream aren't the ones the answer names.
    Mismatch,
    /// The stream ended, or what is on it isn't records.
    Broken,
}

/// agentd's end of fd 4, the one reader.
pub(crate) struct FrameReader {
    from: UnixStream,
    /// What has been read and not taken: a record stopped part way (a wait
    /// that ran out) stays here, so the next read goes on from it.
    buf: Vec<u8>,
}

impl FrameReader {
    pub(crate) fn new(from: StdStream) -> std::io::Result<FrameReader> {
        from.set_nonblocking(true)?;
        Ok(FrameReader {
            from: UnixStream::from_std(from)?,
            buf: Vec::new(),
        })
    }

    async fn next(&mut self) -> Result<Vec<u8>, NotTaken> {
        loop {
            if let Some(prefix) = self.buf.first_chunk::<PREFIX>() {
                let len = u32::from_le_bytes(*prefix) as usize;
                if len < HEADER_LEN || len as u64 > MAX_RESPONSE_BYTES {
                    return Err(NotTaken::Broken);
                }
                if self.buf.len() >= PREFIX + len {
                    let rest = self.buf.split_off(PREFIX + len);
                    let mut record = std::mem::replace(&mut self.buf, rest);
                    record.drain(..PREFIX);
                    return Ok(record);
                }
            }
            // Cancel safe: what was read is in `buf`, or still in the socket.
            match self.from.read_buf(&mut self.buf).await {
                Ok(n) if n > 0 => {}
                _ => return Err(NotTaken::Broken),
            }
        }
    }

    /// The `count` frames from seq `first` on: an answer to a read from
    /// `since`. Each must follow the one before, and the first must be a
    /// snapshot's first part (base 0) or a diff from `since`.
    ///
    /// Older frames (of an answer given up on) are passed over, but only a
    /// snapshot may follow them: they may have carried strings the next
    /// diff uses.
    pub(crate) async fn answer(
        &mut self,
        first: u64,
        count: u32,
        since: Option<u64>,
    ) -> Result<Vec<Vec<u8>>, NotTaken> {
        if count == 0 {
            return Err(NotTaken::Mismatch);
        }
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let (mut passed, mut bytes) = (false, 0u64);
        let mut prev: Option<u64> = None;
        while frames.len() < count as usize {
            let f = self.next().await?;
            let h = Header::decode(&f).map_err(|_| NotTaken::Broken)?;
            if prev.is_none() && h.seq < first {
                passed = true;
                continue;
            }
            let follows = match prev {
                None => {
                    h.seq == first && (h.base_seq == 0 || (!passed && Some(h.base_seq) == since))
                }
                Some(p) => h.base_seq == p && Some(h.seq) == p.checked_add(1),
            };
            bytes += f.len() as u64;
            if !follows || bytes > MAX_RESPONSE_BYTES {
                return Err(NotTaken::Mismatch);
            }
            prev = Some(h.seq);
            frames.push(f);
        }
        Ok(frames)
    }
}

impl PapUpdate {
    /// Puts the answer on `m`, agentd's copy. False when a frame is bad or
    /// out of step, or the answer leaves a snapshot unfinished: then read a
    /// snapshot.
    ///
    /// An answer on fd 3 carries all its own strings (F5), so `m`'s are
    /// cleared first; one from fd 4 goes on from the strings `m` has.
    pub fn apply_to(&self, m: &mut pap_tree::Mirror) -> bool {
        if !self.lasting {
            m.clear_strings();
        }
        let mut complete = false;
        for f in &self.frames {
            let Ok(frame) = pap_schema::decode_frame(f, pap_schema::MAX_PART_BYTES) else {
                return false;
            };
            match m.apply(&frame) {
                Ok(a) => complete = a.complete,
                Err(_) => return false,
            }
        }
        complete
    }
}
