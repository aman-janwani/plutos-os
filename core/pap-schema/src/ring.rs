//! The sealed memfd ring that carries PAP frames from a provider (an app) to
//! the consumer (the input helper). Linux only.
//!
//! Single producer, single consumer. The memfd is sealed against growing,
//! shrinking and further sealing, and an eventfd wakes the consumer.
//!
//! # Layout
//!
//! The memfd is `size` bytes, a power of two from [`MIN_RING_BYTES`] to
//! [`MAX_RING_BYTES`]. Its first 4 KiB page holds the control block alone;
//! the data area starts at [`layout::DATA`] (4096). The control block is
//! the page's first [`layout::CONTROL`] (64) bytes, in the machine's own byte
//! order (both sides run on one machine):
//!
//! | offset | field | written by |
//! |---|---|---|
//! | 0 | `head` u64: bytes ever written | producer |
//! | 8 | `tail` u64: bytes ever consumed | consumer |
//! | 16 | `flags` u32: bit 0 = resync needed ([`FLAG_RESYNC`]) | producer sets, consumer clears |
//! | 20 | `dropped` u32: frames dropped, wrapping | producer |
//! | 24 | `version` u32 = [`layout::RING_VERSION`] | producer, at create |
//! | 28 | reserved, zero, to the end of the page | |
//!
//! All of them are atomics: `head` and `tail` are stored with release and
//! loaded with acquire order.
//!
//! The data area is the rest, `size - 4096` bytes. `head` and `tail` count bytes
//! and never wrap back; a position's offset in the data area is the position
//! modulo the data area's length. Every position is a multiple of 8.
//!
//! A record is `[u32 len, little-endian][frame][zero to 7 pad bytes]`, so a
//! record takes `len + 4` rounded up to 8 bytes. `len` is from
//! [`HEADER_LEN`] (no frame is shorter than its header) to
//! [`MAX_FRAME_BYTES`]. A record never wraps: when it doesn't fit before the
//! end of the data area, the producer writes the pad marker [`layout::PAD`]
//! in place of a length, which means "skip to the end", and the record
//! starts at offset 0.
//!
//! # The consumer trusts nothing in the memfd
//!
//! The producer is an app, and it can write anything into the memfd at any
//! time. [`RingConsumer`] therefore:
//! - checks the seals with `F_GET_SEALS` and the size against `fstat` before
//!   mapping, so the mapping can never shrink under it (no `SIGBUS`);
//! - checks with `fstatfs` that the memfd is plain shared memory (tmpfs),
//!   not hugetlbfs;
//! - maps the whole memfd read only, and only page 0 (the control block)
//!   read-write: two mappings of one file. Every data read goes through the
//!   read-only one, and with 4 KiB pages no writable mapping covers the data
//!   area. (On a kernel with larger pages the read-write mapping of page 0
//!   is rounded up over the start of the data area; the consumer still
//!   never writes there.)
//! - accepts only an eventfd as the wake fd, and never does a read on it
//!   that could block: the wake fd shares its open file description with
//!   the producer, which can clear `O_NONBLOCK` or drain the counter at any
//!   time, so it is read with `RWF_NOWAIT` (see `reset_wake`). `open`
//!   refuses a wake the kernel will not read that way, and a semaphore-mode
//!   eventfd when `/proc` shows the mode;
//! - is not the judge of the wake's counter: the producer controls it, and
//!   can keep it non-zero (a semaphore eventfd on a kernel that hides the
//!   mode, or a write after every drain). So **callers must wait on
//!   [`RingConsumer::wake_fd`] edge-triggered** (`EPOLLET`, or tokio's
//!   `AsyncFd` with `clear_ready` after each [`RingConsumer::read`]), never
//!   level-triggered `poll`, which would spin on a counter that stays up,
//!   and should rate-limit drains per ring;
//! - keeps its own tail, and never reads the shared `tail` after `open`;
//! - reads `head` once per drain and checks it: not behind its tail, not
//!   more than the data area ahead, a multiple of 8;
//! - reads each length once into a local and checks it (from
//!   [`HEADER_LEN`] to [`MAX_FRAME_BYTES`], or the pad marker; the whole
//!   record inside the data area and before `head`), and only then copies
//!   the frame out;
//! - on any of these failures drops everything up to the head it read and
//!   reports a resync, without looping: one drain is one pass over at most
//!   the data area's length, so its time and memory are bounded whatever
//!   the producer does, and no single allocation is over
//!   [`MAX_FRAME_BYTES`]. Records are at least 32 bytes, so a drain of the
//!   largest ring holds at most 131,072 frames.

use crate::{HEADER_LEN, MAX_PART_BYTES};
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// The smallest ring: it always holds one largest snapshot part (F32).
pub const MIN_RING_BYTES: usize = 128 * 1024;
/// The largest ring either side accepts (16 times the default). It bounds
/// what one drain copies and allocates.
pub const MAX_RING_BYTES: usize = 4 * 1024 * 1024;
/// The largest frame a ring carries: a header and a largest part.
pub const MAX_FRAME_BYTES: usize = HEADER_LEN + MAX_PART_BYTES;
/// Bit 0 of `flags`: the producer dropped a frame, so the consumer must
/// start again from the producer's next snapshot.
pub const FLAG_RESYNC: u32 = 1;

/// The control block's byte offsets, for other producers (the C one of
/// Task 42) and for tests.
pub mod layout {
    pub const HEAD: usize = 0;
    pub const TAIL: usize = 8;
    pub const FLAGS: usize = 16;
    pub const DROPPED: usize = 20;
    pub const VERSION: usize = 24;
    /// The control block's length; the rest of page 0 is reserved.
    pub const CONTROL: usize = 64;
    /// Where the data area starts: page 1, so the consumer can map page 0
    /// read-write and keep the data read only.
    pub const DATA: usize = 4096;
    /// The layout version a producer writes at `VERSION`.
    pub const RING_VERSION: u32 = 1;
    /// A length of `PAD` means the rest of the data area is padding.
    pub const PAD: u32 = u32::MAX;
}

/// The seals a ring must carry.
const SEALS: libc::c_int = libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;

/// The control block as it sits in the memfd. Everything in it is atomic,
/// the reserved words included, because the other process may write any
/// of it at any time.
#[repr(C)]
struct Control {
    head: AtomicU64,
    tail: AtomicU64,
    flags: AtomicU32,
    dropped: AtomicU32,
    version: AtomicU32,
    _reserved: [AtomicU32; 9],
}

const _: () = assert!(std::mem::size_of::<Control>() == layout::CONTROL);
const _: () = assert!(std::mem::align_of::<Control>() <= 8);

/// A record's size: the length word and the frame, rounded up to 8.
fn record_len(frame_len: usize) -> usize {
    (4 + frame_len).next_multiple_of(8)
}

/// A shared mapping of the start of a memfd, unmapped on drop.
struct Map {
    ptr: NonNull<u8>,
    len: usize,
}

impl Map {
    fn new(fd: BorrowedFd<'_>, len: usize, writable: bool) -> io::Result<Map> {
        let prot = if writable {
            libc::PROT_READ | libc::PROT_WRITE
        } else {
            libc::PROT_READ
        };
        // SAFETY: a fresh shared mapping of an fd we hold, at a place the
        // kernel picks; no existing memory is touched. The result is checked.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                prot,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if p == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(p.cast::<u8>()).ok_or_else(|| io::Error::other("mmap gave null"))?;
        Ok(Map { ptr, len })
    }

    /// The control block at the start of the mapping.
    fn control(&self) -> &Control {
        debug_assert!(self.len >= layout::CONTROL);
        // SAFETY: the mapping is at least 64 bytes, page aligned (so aligned
        // for `Control`), and lives as long as `self`. `Control` is all
        // atomics, so shared access from this and the other process is
        // well defined, and every bit pattern is a valid value.
        unsafe { &*self.ptr.as_ptr().cast::<Control>() }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` are exactly what mmap returned and was given;
        // no reference into the mapping outlives `self`.
        unsafe {
            libc::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}

/// What became of a frame handed to the producer (F33).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    /// It is in the ring and the consumer has been woken.
    Written,
    /// No room for a snapshot part: no frame was written and the flags are
    /// unchanged. Retry the same part after the consumer drains.
    Full,
    /// The frame is lost: no room, or it was shorter than a header or over
    /// [`MAX_FRAME_BYTES`]. The resync flag is set; write a full snapshot on
    /// the next commit.
    Dropped,
}

/// The app side of a ring.
pub struct RingProducer {
    map: Map,
    wake: File,
    /// The producer's own head; the shared one is only ever stored.
    head: u64,
    /// The data area's length.
    cap: u64,
}

// SAFETY: the mapping is owned by the producer alone in this process and is
// reached only through `&self`/`&mut self`, so moving it to another thread is
// sound.
unsafe impl Send for RingProducer {}

impl fmt::Debug for RingProducer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RingProducer")
            .field("head", &self.head)
            .field("cap", &self.cap)
            .finish_non_exhaustive()
    }
}

impl RingProducer {
    /// Makes a ring of `size` bytes: a sealed memfd and a non-blocking
    /// eventfd, both close-on-exec. `size` is a power of two from
    /// [`MIN_RING_BYTES`] to [`MAX_RING_BYTES`]. Hand the two fds to the
    /// compositor (`set_ring(fd ring, fd wake, size)`).
    pub fn create(size: usize) -> io::Result<(RingProducer, OwnedFd, OwnedFd)> {
        if !valid_size(size as u64) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a PAP ring is a power of two from {MIN_RING_BYTES} to {MAX_RING_BYTES} bytes, not {size}"
                ),
            ));
        }
        // SAFETY: the name is a valid NUL-terminated string; the result is
        // checked before it is owned, and owned exactly once.
        let fd = unsafe {
            libc::memfd_create(
                c"pap-ring".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` is a fresh descriptor nothing else owns.
        let memfd = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        memfd.set_len(size as u64)?;
        // SAFETY: plain fcntl on a descriptor we own; no pointers.
        if unsafe { libc::fcntl(memfd.as_raw_fd(), libc::F_ADD_SEALS, SEALS) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let map = Map::new(memfd.as_fd(), size, true)?;
        map.control()
            .version
            .store(layout::RING_VERSION, Ordering::Release);

        // SAFETY: eventfd takes no pointers; the result is checked.
        let efd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if efd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `efd` is a fresh descriptor nothing else owns.
        let wake = unsafe { OwnedFd::from_raw_fd(efd) };
        let producer = RingProducer {
            map,
            wake: File::from(wake.try_clone()?),
            head: 0,
            cap: (size - layout::DATA) as u64,
        };
        Ok((producer, OwnedFd::from(memfd), wake))
    }

    /// Writes a diff, text delta or settle frame. When there is no room it
    /// drops the frame and sets the resync flag; it never blocks.
    pub fn write(&mut self, frame: &[u8]) -> WriteOutcome {
        if self.push(frame) {
            WriteOutcome::Written
        } else {
            self.drop_frame()
        }
    }

    /// Writes a snapshot part (or a text delta inside a part sequence). When
    /// there is no room it answers [`WriteOutcome::Full`]: no frame is
    /// written and resync is not set (the producer may have padded to the
    /// end of the data area, which carries no frame; it then wakes the
    /// consumer).
    ///
    /// Retrying after `Full`: nothing tells the producer when the consumer
    /// has drained (the ring has no wake in that direction). It retries the
    /// same part on its next frame-clock tick, or on a short timer when no
    /// frame is due; each retry reads the consumer's `tail` afresh, so it
    /// succeeds as soon as the consumer has made room. The consumer has
    /// always been woken for what is in the ring, so it will drain. A part shorter than a
    /// header or over [`MAX_FRAME_BYTES`] can never be written, so it is
    /// [`WriteOutcome::Dropped`] as in [`RingProducer::write`].
    pub fn write_part(&mut self, frame: &[u8]) -> WriteOutcome {
        if !frame_len_ok(frame.len()) {
            return self.drop_frame();
        }
        if self.push(frame) {
            WriteOutcome::Written
        } else {
            WriteOutcome::Full
        }
    }

    fn drop_frame(&mut self) -> WriteOutcome {
        let c = self.map.control();
        c.dropped.fetch_add(1, Ordering::Relaxed);
        // Release: a consumer that sees a head stored after this sees it.
        c.flags.fetch_or(FLAG_RESYNC, Ordering::Release);
        self.signal();
        WriteOutcome::Dropped
    }

    /// Puts one record in the ring; false when it is invalid or doesn't fit.
    fn push(&mut self, frame: &[u8]) -> bool {
        if !frame_len_ok(frame.len()) {
            return false;
        }
        let rec = record_len(frame.len()) as u64;
        let tail = self.map.control().tail.load(Ordering::Acquire);
        let used = self.head.wrapping_sub(tail);
        // A tail ahead of the head, or too far behind, is not a consumer's:
        // treat the ring as full rather than trust it.
        let Some(mut free) = self.cap.checked_sub(used) else {
            return false;
        };
        let contiguous = self.cap - self.head % self.cap;
        if rec > contiguous {
            if free < contiguous {
                return false;
            }
            // Pad to the end now, even if the record won't fit after it:
            // once the consumer passes the pad the whole area is free, so a
            // record of at most the data area's length always fits in the
            // end. (Without this a part could wait forever at an offset
            // where padding plus part is longer than the area.)
            self.put_u32(self.head, layout::PAD);
            self.head += contiguous;
            self.map.control().head.store(self.head, Ordering::Release);
            // Wake the consumer for the pad alone: it may have drained
            // everything else (its eventfd reset), and until it passes the
            // pad every retry of this record would stay Full.
            self.signal();
            free -= contiguous;
        }
        if rec > free {
            return false;
        }
        let off = self.offset(self.head);
        self.put_u32(self.head, (frame.len() as u32).to_le());
        // SAFETY: `off + 4 + frame.len() <= off + rec <= cap`, because the
        // record fits before the end (checked above), so the copy stays in
        // the data area of a live mapping. The consumer reads nothing past
        // the head we stored, so no one reads these bytes while we write.
        unsafe {
            std::ptr::copy_nonoverlapping(
                frame.as_ptr(),
                self.map.ptr.as_ptr().add(layout::DATA + off + 4),
                frame.len(),
            );
        }
        self.head += rec;
        self.map.control().head.store(self.head, Ordering::Release);
        self.signal();
        true
    }

    fn offset(&self, pos: u64) -> usize {
        (pos % self.cap) as usize
    }

    /// Stores a length word (already in little-endian order) at `pos`.
    fn put_u32(&self, pos: u64, v: u32) {
        let off = self.offset(pos);
        debug_assert!(off + 4 <= self.cap as usize && off.is_multiple_of(8));
        // SAFETY: positions are multiples of 8 and the data area's length is
        // a multiple of 8, so `off + 4 <= cap`: the write is inside the
        // mapping and 4-aligned (the mapping and `DATA` are 8-aligned).
        unsafe {
            self.map
                .ptr
                .as_ptr()
                .add(layout::DATA + off)
                .cast::<u32>()
                .write_volatile(v);
        }
    }

    fn signal(&self) {
        // A full counter (the consumer never reads) is EAGAIN: ignored, as
        // the consumer is already woken.
        let _ = (&self.wake).write(&1u64.to_ne_bytes());
    }
}

/// Why a consumer refused a ring.
#[derive(Debug)]
pub enum RingError {
    /// A system call failed (mapping, `fstat`, `fcntl`).
    Io(io::Error),
    /// Not a sealable memfd, or `F_SEAL_SEAL` is missing, so its seals could
    /// still change.
    Unsealed,
    /// `F_SEAL_GROW` is missing.
    Growable,
    /// `F_SEAL_SHRINK` is missing: the producer could truncate it under the
    /// mapping.
    Shrinkable,
    /// The size is not a power of two from [`MIN_RING_BYTES`] to
    /// [`MAX_RING_BYTES`].
    BadSize(u64),
    /// The size the compositor passed is not the memfd's size.
    SizeMismatch { declared: u64, actual: u64 },
    /// The control block names a layout this consumer doesn't know.
    BadVersion(u32),
    /// The wake fd is not an eventfd: reading anything else could block.
    NotEventfd,
    /// The wake eventfd is in semaphore mode (seen in `/proc`): each read
    /// takes 1 off its counter, so the producer could keep it readable.
    SemaphoreWake,
    /// The kernel will not read the wake fd with `RWF_NOWAIT`, the only
    /// read of it that cannot block whatever the producer does to its flags.
    WakeWithoutNowait,
    /// The memfd is not plain shared memory (a hugetlb memfd, say).
    NotShmem,
}

impl fmt::Display for RingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RingError::Io(e) => write!(f, "PAP ring: {e}"),
            RingError::Unsealed => write!(f, "PAP ring is not a sealed memfd"),
            RingError::Growable => write!(f, "PAP ring is not sealed against growing"),
            RingError::Shrinkable => write!(f, "PAP ring is not sealed against shrinking"),
            RingError::BadSize(n) => write!(f, "PAP ring of {n} bytes is not an allowed size"),
            RingError::SizeMismatch { declared, actual } => {
                write!(f, "PAP ring said {declared} bytes but is {actual}")
            }
            RingError::BadVersion(v) => write!(f, "PAP ring layout {v} is unknown"),
            RingError::NotEventfd => write!(f, "PAP ring wake fd is not an eventfd"),
            RingError::SemaphoreWake => write!(f, "PAP ring wake eventfd is in semaphore mode"),
            RingError::WakeWithoutNowait => {
                write!(f, "PAP ring wake fd cannot be read with RWF_NOWAIT")
            }
            RingError::NotShmem => write!(f, "PAP ring is not plain shared memory"),
        }
    }
}

impl std::error::Error for RingError {}

impl From<io::Error> for RingError {
    fn from(e: io::Error) -> Self {
        RingError::Io(e)
    }
}

/// The helper side of a ring.
pub struct RingConsumer {
    /// The whole memfd, read only: every data read goes through this.
    data: Map,
    /// Page 0, read-write: for `head`, `tail` and `flags` only.
    ctl: Map,
    wake: File,
    /// The consumer's own tail. The shared one is read once, at open.
    tail: u64,
    /// The data area's length.
    cap: u64,
    resync: bool,
}

// SAFETY: the mappings are owned by the consumer alone in this process and
// reached only through `&self`/`&mut self`, so moving it to another thread
// is sound.
unsafe impl Send for RingConsumer {}

impl fmt::Debug for RingConsumer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RingConsumer")
            .field("tail", &self.tail)
            .field("cap", &self.cap)
            .field("resync", &self.resync)
            .finish_non_exhaustive()
    }
}

impl RingConsumer {
    /// Opens a ring from its memfd and wake eventfd. The memfd must carry
    /// `F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL`, and its `fstat` size must
    /// be an allowed ring size. The wake fd is made non-blocking.
    pub fn open(memfd: OwnedFd, wake: OwnedFd) -> Result<RingConsumer, RingError> {
        Self::open_inner(memfd, wake, None)
    }

    /// [`RingConsumer::open`], and the memfd's size must also be `size`,
    /// the size the compositor passed with the ring.
    pub fn open_sized(
        memfd: OwnedFd,
        wake: OwnedFd,
        size: usize,
    ) -> Result<RingConsumer, RingError> {
        Self::open_inner(memfd, wake, Some(size as u64))
    }

    fn open_inner(
        memfd: OwnedFd,
        wake: OwnedFd,
        declared: Option<u64>,
    ) -> Result<RingConsumer, RingError> {
        // pikko-labwc checks these same rules when an app hands it a ring
        // (os/pikko-labwc/patches/0012-plutos-agent.patch, ring_refusal in
        // plutos-agent.c): keep the two in step. It refuses a write seal by
        // name; here the read-write map of page 0 below fails on one.
        // Seals first: once they hold, the size can't change after fstat.
        // SAFETY: plain fcntl on a descriptor we own; no pointers.
        let seals = unsafe { libc::fcntl(memfd.as_raw_fd(), libc::F_GET_SEALS) };
        if seals < 0 || seals & libc::F_SEAL_SEAL == 0 {
            return Err(RingError::Unsealed);
        }
        if seals & libc::F_SEAL_GROW == 0 {
            return Err(RingError::Growable);
        }
        if seals & libc::F_SEAL_SHRINK == 0 {
            return Err(RingError::Shrinkable);
        }
        let memfd = File::from(memfd);
        if !is_shmem(memfd.as_fd()) {
            return Err(RingError::NotShmem);
        }
        let meta = memfd.metadata()?;
        let actual = meta.len();
        if !meta.file_type().is_file() || !valid_size(actual) {
            return Err(RingError::BadSize(actual));
        }
        if let Some(declared) = declared
            && declared != actual
        {
            return Err(RingError::SizeMismatch { declared, actual });
        }
        let size = actual as usize;
        let data = Map::new(memfd.as_fd(), size, false)?;
        let ctl = Map::new(memfd.as_fd(), layout::DATA, true)?;
        let version = ctl.control().version.load(Ordering::Acquire);
        if version != layout::RING_VERSION {
            return Err(RingError::BadVersion(version));
        }
        // A wake fd that can block (a pipe, a FUSE file) would let the
        // producer stall every drain: only an eventfd, made non-blocking.
        if !is_eventfd(wake.as_fd()) {
            return Err(RingError::NotEventfd);
        }
        if semaphore_wake(wake.as_fd()) {
            return Err(RingError::SemaphoreWake);
        }
        // One reset now, as every drain does it. This may take a pending
        // wake, which is why the caller drains once after open.
        match nowait_read(wake.as_fd()) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {}
            Err(e) if matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EINVAL)) => {
                return Err(RingError::WakeWithoutNowait);
            }
            Err(e) => return Err(e.into()),
        }
        // SAFETY: plain fcntl on a descriptor we own; no pointers.
        let fl = unsafe { libc::fcntl(wake.as_raw_fd(), libc::F_GETFL) };
        // SAFETY: as above.
        if fl < 0
            || unsafe { libc::fcntl(wake.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK) } < 0
        {
            return Err(io::Error::last_os_error().into());
        }
        // Untrusted, like everything else; the first drain checks it.
        let tail = ctl.control().tail.load(Ordering::Acquire);
        Ok(RingConsumer {
            data,
            ctl,
            wake: File::from(wake),
            tail,
            cap: (size - layout::DATA) as u64,
            resync: false,
        })
    }

    /// The wake eventfd. Wait on it **edge-triggered** (`EPOLLET`, or
    /// tokio's `AsyncFd` with `clear_ready` after each drain), then call
    /// [`RingConsumer::read`], which resets it.
    ///
    /// Never wait on it level-triggered (plain `poll`, or epoll without
    /// `EPOLLET`): the counter belongs to the producer as much as to the
    /// consumer, and a producer can keep it non-zero (a semaphore eventfd on
    /// a kernel whose `/proc` hides the mode, or a write after every drain),
    /// which would make a level-triggered loop spin. Rate-limit drains per
    /// ring too, so a producer that writes after every drain only costs one
    /// bounded drain per period.
    ///
    /// Drain once right after open, without waiting: `open` resets the wake
    /// once to check it, which may take a wake that was already there.
    pub fn wake_fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }

    /// Drains the ring: every whole frame between the consumer's tail and the
    /// head, in order, each a copy of at most [`MAX_FRAME_BYTES`]. On a
    /// corrupt ring it returns nothing, skips to the head and reports a
    /// resync through [`RingConsumer::take_resync`].
    ///
    /// Call [`RingConsumer::take_resync`] after each drain. When it says
    /// true, a drop happened before some frame of that drain (or after its
    /// last): the consumer starts again (mirror and string table cleared) at
    /// the next snapshot whose first part has base 0, and skips every other
    /// frame until then. The producer's snapshot after a drop may come in
    /// this drain or a later one.
    ///
    /// Call it after an edge-triggered wake on [`RingConsumer::wake_fd`] (see
    /// there: never level-triggered), and once right after open.
    pub fn read(&mut self) -> Vec<Vec<u8>> {
        // Reset the wake before reading the head, so a write after this
        // drain wakes us again. Never blocks, whatever the producer did to
        // the file's flags.
        reset_wake(self.wake.as_fd());

        let c = self.ctl.control();
        // The head once per drain. Acquire: the records before it are there.
        let head = c.head.load(Ordering::Acquire);
        // After the head: a drop before any frame we are about to read is
        // seen in this drain.
        if c.flags.fetch_and(!FLAG_RESYNC, Ordering::AcqRel) & FLAG_RESYNC != 0 {
            self.resync = true;
        }
        match self.drain(head) {
            Some((frames, end)) => {
                self.tail = end;
                c.tail.store(end, Ordering::Release);
                frames
            }
            None => {
                // Corrupt: drop everything up to the head we read. Keep the
                // tail a multiple of 8 so a sane head later lines up.
                self.tail = head & !7;
                c.tail.store(self.tail, Ordering::Release);
                self.resync = true;
                Vec::new()
            }
        }
    }

    /// True once after the producer dropped a frame or the consumer found
    /// the ring corrupt.
    pub fn take_resync(&mut self) -> bool {
        std::mem::take(&mut self.resync)
    }

    /// One bounded pass from the tail to `head`; `None` when anything is
    /// wrong. It reads at most `cap` bytes and allocates per frame at most
    /// [`MAX_FRAME_BYTES`].
    fn drain(&self, head: u64) -> Option<(Vec<Vec<u8>>, u64)> {
        let mut pos = self.tail;
        if head < pos || head - pos > self.cap || !head.is_multiple_of(8) || !pos.is_multiple_of(8)
        {
            return None;
        }
        let mut frames = Vec::new();
        while pos < head {
            let off = (pos % self.cap) as usize;
            let contiguous = self.cap as usize - off;
            let left = (head - pos) as usize;
            // Positions and the area are multiples of 8: 8 <= both.
            if contiguous < 8 || left < 8 {
                return None;
            }
            let len = u32::from_le(self.read_u32(off));
            if len == layout::PAD {
                if contiguous > left {
                    return None;
                }
                pos += contiguous as u64;
                continue;
            }
            let len = len as usize;
            if !frame_len_ok(len) {
                return None;
            }
            let rec = record_len(len);
            if rec > contiguous || rec > left {
                return None;
            }
            frames.push(self.copy_out(off + 4, len));
            pos += rec as u64;
        }
        Some((frames, pos))
    }

    /// The u32 at `off` in the data area, read once.
    fn read_u32(&self, off: usize) -> u32 {
        debug_assert!(off + 4 <= self.cap as usize && off.is_multiple_of(4));
        // SAFETY: the callers check `off + 8 <= cap` and `off` is a multiple
        // of 8, so the read is inside the read-only mapping and aligned. It
        // is volatile because the producer may change it at any time; the
        // value is used only from the local copy.
        unsafe {
            self.data
                .ptr
                .as_ptr()
                .add(layout::DATA + off)
                .cast::<u32>()
                .read_volatile()
        }
    }

    /// Copies `len` bytes at `off` in the data area out of shared memory.
    fn copy_out(&self, off: usize, len: usize) -> Vec<u8> {
        debug_assert!(off + len <= self.cap as usize && len <= MAX_FRAME_BYTES);
        let mut v = vec![0u8; len];
        // SAFETY: the caller checked that the record (`off - 4 .. off + len`
        // rounded up) lies inside the data area, so the source is inside the
        // read-only mapping, and `v` holds `len` bytes; they don't overlap.
        // The producer may be writing these bytes (only a hostile one would);
        // then the copy holds garbage, which the frame decoder refuses. The
        // bytes are never read from shared memory again.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.data.ptr.as_ptr().add(layout::DATA + off),
                v.as_mut_ptr(),
                len,
            );
        }
        v
    }
}

/// Resets the wake eventfd's counter without ever blocking.
///
/// The consumer's wake fd is a duplicate of the producer's: one open file
/// description, so one set of flags and one counter. The producer can clear
/// `O_NONBLOCK` (the consumer's `F_SETFL` at open is no protection) and drain
/// the counter between the consumer's poll and its read, and a plain read
/// would then block the helper for good. `preadv2(RWF_NOWAIT)` makes this
/// one read non-blocking by itself, whatever the flags: eventfd honours
/// `RWF_NOWAIT` since Linux 5.12 (Plutos targets 6.8 and later), and `open`
/// refuses a wake that does not ([`RingError::WakeWithoutNowait`]).
///
/// The reset is best effort. EAGAIN means the producer drained it first.
/// A producer can also keep the counter up: a semaphore eventfd gives back
/// 1 per read, and the producer may write after every drain. The ring stays
/// correct either way (each drain reads the head afresh), but only an
/// edge-triggered waiter is safe from spinning on it; see
/// [`RingConsumer::wake_fd`].
fn reset_wake(fd: BorrowedFd<'_>) {
    let _ = nowait_read(fd);
}

/// One `preadv2(RWF_NOWAIT)` read of the wake's 8-byte counter.
fn nowait_read(fd: BorrowedFd<'_>) -> io::Result<()> {
    let mut counter = [0u8; 8];
    let iov = libc::iovec {
        iov_base: counter.as_mut_ptr().cast(),
        iov_len: counter.len(),
    };
    // SAFETY: `iov` points at `counter`, which is valid and writable for
    // its whole length during the call. Offset -1 reads at the current
    // position (an eventfd has none).
    let n = unsafe { libc::preadv2(fd.as_raw_fd(), &iov, 1, -1, libc::RWF_NOWAIT) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Whether `fd` is an eventfd in semaphore mode, as far as `/proc` says.
///
/// Linux shows the mode in fdinfo as `eventfd-semaphore: 1` (6.4 and
/// later). Without `/proc`, or on a kernel without that line, the answer
/// is no, and edge-triggered waiting is what holds (see
/// [`RingConsumer::wake_fd`]).
fn semaphore_wake(fd: BorrowedFd<'_>) -> bool {
    let Ok(info) = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())) else {
        return false;
    };
    info.lines()
        .find_map(|l| l.strip_prefix("eventfd-semaphore:"))
        .is_some_and(|v| v.trim() != "0")
}

/// Whether `fd` is an eventfd.
///
/// With `/proc` mounted this is exact: the link says `anon_inode:[eventfd]`.
/// Without it (a sandbox), the fallback is that `fd` sits on the same inode
/// as a fresh eventfd. eventfd, timerfd, signalfd, epoll and the like share
/// one anonymous inode, so this lets in those other kinds too; `open` then
/// refuses any of them the kernel will not read with `RWF_NOWAIT`, so a read
/// never blocks. Pipes, sockets and files (FUSE included)
/// each have their own inode and are refused.
fn is_eventfd(fd: BorrowedFd<'_>) -> bool {
    match std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())) {
        Ok(p) => p.as_os_str() == "anon_inode:[eventfd]",
        Err(_) if !std::path::Path::new("/proc/self/fd").is_dir() => shares_eventfd_inode(fd),
        Err(_) => false,
    }
}

fn shares_eventfd_inode(fd: BorrowedFd<'_>) -> bool {
    // SAFETY: eventfd takes no pointers; the result is checked and owned once.
    let probe = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if probe < 0 {
        return false;
    }
    // SAFETY: `probe` is a fresh descriptor nothing else owns.
    let probe = File::from(unsafe { OwnedFd::from_raw_fd(probe) });
    let Ok(theirs) = fd.try_clone_to_owned() else {
        return false;
    };
    let theirs = File::from(theirs);
    match (probe.metadata(), theirs.metadata()) {
        (Ok(a), Ok(b)) => {
            use std::os::unix::fs::MetadataExt;
            a.dev() == b.dev() && a.ino() == b.ino()
        }
        _ => false,
    }
}

/// Whether the file lives on tmpfs (plain shared memory), not hugetlbfs.
fn is_shmem(fd: BorrowedFd<'_>) -> bool {
    // SAFETY: `statfs` is plain data, so all zeroes is a valid value.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `st` is a valid, writable `statfs` for the call to fill.
    if unsafe { libc::fstatfs(fd.as_raw_fd(), &mut st) } != 0 {
        return false;
    }
    // `f_type` and the magic have different types on some architectures.
    #[allow(clippy::unnecessary_cast)]
    let same = st.f_type as i64 == libc::TMPFS_MAGIC as i64;
    same
}

fn valid_size(size: u64) -> bool {
    size.is_power_of_two() && (MIN_RING_BYTES as u64..=MAX_RING_BYTES as u64).contains(&size)
}

fn frame_len_ok(len: usize) -> bool {
    (HEADER_LEN..=MAX_FRAME_BYTES).contains(&len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memfd() -> File {
        let (_p, fd, _wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
        File::from(fd)
    }

    /// The fallback for a sandbox without `/proc`.
    #[test]
    fn the_inode_fallback_tells_an_eventfd_from_a_file_or_pipe() {
        let (_p, _fd, wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
        assert!(shares_eventfd_inode(wake.as_fd()));
        assert!(!shares_eventfd_inode(memfd().as_fd()));
        let (r, w) = std::io::pipe().unwrap();
        assert!(!shares_eventfd_inode(r.as_fd()));
        assert!(!shares_eventfd_inode(w.as_fd()));
    }

    #[test]
    fn a_memfd_is_shmem() {
        assert!(is_shmem(memfd().as_fd()));
    }
}
