//! The sealed memfd ring (Linux only: memfd and eventfd).
//!
//! The consumer is the helper and the producer is an app, so most of these
//! tests play a hostile producer: they scribble on the shared memory through
//! a second handle on the memfd and check that the consumer never panics,
//! never hands back a frame over the limit, and resyncs.
#![cfg(target_os = "linux")]

use pap_schema::ring::{
    FLAG_RESYNC, MAX_FRAME_BYTES, MAX_RING_BYTES, MIN_RING_BYTES, RingConsumer, RingError,
    RingProducer, WriteOutcome, layout,
};
use pap_schema::*;
use proptest::prelude::*;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

const K: usize = 1024;

/// A producer, its consumer, and a raw handle on the memfd for scribbling.
fn pair(size: usize) -> (RingProducer, RingConsumer, File) {
    let (p, memfd, wake) = RingProducer::create(size).expect("create");
    let view = File::from(memfd.try_clone().expect("dup memfd"));
    let c = RingConsumer::open(memfd, wake).expect("open");
    (p, c, view)
}

/// A frame: a real 28-byte header, then `body_len` bytes stamped with `seq`.
fn frame(seq: u64, body_len: usize) -> Vec<u8> {
    let h = Header {
        version: SCHEMA_VERSION,
        kind: 5,
        seq,
        base_seq: seq.saturating_sub(1),
        body_len: body_len as u32,
    };
    let mut out = h.encode().to_vec();
    out.extend((0..body_len).map(|i| (seq as u8).wrapping_add(i as u8)));
    out
}

fn get_u32(view: &File, at: usize) -> u32 {
    let mut b = [0u8; 4];
    view.read_exact_at(&mut b, at as u64).unwrap();
    u32::from_ne_bytes(b)
}

fn get_u64(view: &File, at: usize) -> u64 {
    let mut b = [0u8; 8];
    view.read_exact_at(&mut b, at as u64).unwrap();
    u64::from_ne_bytes(b)
}

fn put_u32(view: &File, at: usize, v: u32) {
    view.write_all_at(&v.to_ne_bytes(), at as u64).unwrap();
}

fn put_u64(view: &File, at: usize, v: u64) {
    view.write_all_at(&v.to_ne_bytes(), at as u64).unwrap();
}

/// A memfd made by hand, for the open checks. Its control block is valid,
/// so only the seals or the size can be wrong.
fn raw_memfd(size: usize, seals: libc::c_int) -> OwnedFd {
    // SAFETY: the name is a valid NUL-terminated string; the result is
    // checked before it is owned, and owned exactly once.
    let fd = unsafe {
        libc::memfd_create(
            c"pap-ring-test".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    assert!(fd >= 0, "memfd_create: {}", std::io::Error::last_os_error());
    // SAFETY: `fd` is a fresh descriptor nothing else owns.
    let f = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    f.set_len(size as u64).unwrap();
    put_u32(&f, layout::VERSION, layout::RING_VERSION);
    if seals != 0 {
        // SAFETY: plain fcntl on a descriptor we own.
        let r = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_ADD_SEALS, seals) };
        assert_eq!(r, 0, "F_ADD_SEALS: {}", std::io::Error::last_os_error());
    }
    OwnedFd::from(f)
}

fn raw_eventfd() -> OwnedFd {
    // SAFETY: eventfd takes no pointers; the result is checked before use.
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    assert!(fd >= 0);
    // SAFETY: `fd` is a fresh descriptor nothing else owns.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

const SEALED: libc::c_int = libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;

/// A tiny deterministic generator for frame sizes.
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

#[test]
fn frames_come_out_in_order() {
    let (mut p, mut c, view) = pair(MIN_RING_BYTES);
    let mut sent = Vec::new();
    let mut got = Vec::new();
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    // About 9 MB through a 128 KiB ring: it wraps many times, with padding.
    for i in 0..2_000u64 {
        let f = frame(i, (next(&mut seed) % 9_000) as usize);
        assert_eq!(p.write(&f), WriteOutcome::Written, "frame {i}");
        sent.push(f);
        if i % 8 == 7 {
            got.extend(c.read());
        }
    }
    got.extend(c.read());
    assert_eq!(got.len(), sent.len());
    assert!(got == sent, "frames differ or are out of order");
    assert!(!c.take_resync());
    // The consumer gave every byte back.
    assert_eq!(get_u64(&view, layout::TAIL), get_u64(&view, layout::HEAD));
}

#[test]
fn full_ring_drops_and_sets_resync_never_blocks() {
    let (mut p, mut c, view) = pair(MIN_RING_BYTES);
    let f = frame(1, 4_096);
    let mut written = 0;
    let outcome = loop {
        match p.write(&f) {
            WriteOutcome::Written => written += 1,
            other => break other,
        }
        assert!(written < 1_000, "the ring never filled");
    };
    assert_eq!(outcome, WriteOutcome::Dropped);
    assert_eq!(get_u32(&view, layout::FLAGS) & FLAG_RESYNC, FLAG_RESYNC);
    assert_eq!(get_u32(&view, layout::DROPPED), 1);
    // Still full: it drops again at once rather than wait.
    assert_eq!(p.write(&f), WriteOutcome::Dropped);
    assert_eq!(get_u32(&view, layout::DROPPED), 2);

    let got = c.read();
    assert_eq!(got.len(), written);
    assert!(got.iter().all(|g| *g == f));
    assert!(c.take_resync());
    assert!(!c.take_resync(), "take_resync clears");
    assert_eq!(get_u32(&view, layout::FLAGS) & FLAG_RESYNC, 0);
    // Room again.
    assert_eq!(p.write(&f), WriteOutcome::Written);
    assert_eq!(c.read(), vec![f]);
    assert!(!c.take_resync());
}

#[test]
fn full_ring_refuses_a_part_without_resync() {
    let (mut p, mut c, view) = pair(MIN_RING_BYTES);
    let part = frame(1, MAX_PART_BYTES);
    assert_eq!(part.len(), MAX_FRAME_BYTES);
    // The smallest ring holds one largest part.
    assert_eq!(p.write_part(&part), WriteOutcome::Written);
    let flags = get_u32(&view, layout::FLAGS);
    let dropped = get_u32(&view, layout::DROPPED);
    assert_eq!(p.write_part(&part), WriteOutcome::Full);
    assert_eq!(get_u32(&view, layout::FLAGS), flags, "flags unchanged");
    assert_eq!(get_u32(&view, layout::DROPPED), dropped);
    assert_eq!(flags & FLAG_RESYNC, 0);

    assert_eq!(c.read(), vec![part.clone()]);
    assert!(!c.take_resync());
    // After the drain the same part goes in.
    assert_eq!(p.write_part(&part), WriteOutcome::Written);
    assert_eq!(c.read(), vec![part]);
    assert!(!c.take_resync());
}

/// Whatever the offset, an empty ring takes a largest part after at most one
/// `Full` (the producer pads to the end, the consumer passes the pad): a part
/// never waits forever.
#[test]
fn a_largest_part_fits_an_empty_ring_at_any_offset() {
    let cap = MIN_RING_BYTES - layout::DATA;
    let part = frame(9, MAX_PART_BYTES);
    let rec = MAX_FRAME_BYTES + 4;
    assert_eq!(rec % 8, 0);
    // Around `cap - rec` padding plus a part is longer than the data area.
    let offsets = [
        32,
        4_096,
        cap - rec - 8,
        cap - rec,
        cap - rec + 8,
        cap - rec + 64,
        rec - 8,
        rec,
        cap - 32,
        cap - 8,
    ];
    for at in offsets {
        let (mut p, mut c, _view) = pair(MIN_RING_BYTES);
        // Fillers whose records end exactly at `at`.
        let mut left = at;
        while left > 0 {
            let r = if left <= rec {
                left
            } else if left - rec >= 32 {
                rec
            } else {
                rec - 32
            };
            let filler = frame(1, r - 4 - HEADER_LEN);
            assert_eq!(p.write(&filler), WriteOutcome::Written);
            assert_eq!(c.read(), vec![filler]);
            left -= r;
        }
        let mut fulls = 0;
        while p.write_part(&part) == WriteOutcome::Full {
            fulls += 1;
            assert!(fulls < 2, "an empty ring refused a part at offset {at}");
            assert!(c.read().is_empty());
        }
        assert_eq!(c.read(), vec![part.clone()], "offset {at}");
        assert!(!c.take_resync());
    }
}

/// The consumer drained everything (its eventfd is reset), then a part lands
/// where it needs a pad and the pad leaves too little room: `Full`. The pad
/// must still wake the consumer, or no drain ever passes it and every retry
/// stays `Full`.
#[test]
fn a_pad_then_full_still_wakes_the_consumer() {
    assert_eq!((layout::CONTROL, layout::DATA), (64, 4096));
    let cap = MIN_RING_BYTES - layout::DATA;
    let part = frame(9, MAX_PART_BYTES);
    let rec = MAX_FRAME_BYTES + 4;
    let (mut p, memfd, wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
    let mut probe = File::from(wake.try_clone().unwrap());
    let mut c = RingConsumer::open(memfd, wake).unwrap();
    // Move the head to an offset where pad + part is longer than the area.
    let at = cap - rec + 64;
    assert!(at < rec);
    let filler = frame(1, at - 4 - HEADER_LEN);
    assert_eq!(p.write(&filler), WriteOutcome::Written);
    assert_eq!(c.read(), vec![filler]);
    let mut n = [0u8; 8];
    assert!(
        probe.read_exact(&mut n).is_err(),
        "the drain reset the wake"
    );

    assert_eq!(p.write_part(&part), WriteOutcome::Full);
    probe.read_exact(&mut n).expect("the pad woke the consumer");
    // The woken consumer passes the pad; the retry goes in.
    assert!(c.read().is_empty());
    assert_eq!(p.write_part(&part), WriteOutcome::Written);
    assert_eq!(c.read(), vec![part]);
    assert!(!c.take_resync());
}

fn small_node(id: u64) -> pb::Node {
    pb::Node {
        id,
        role: Some(pb::Role::ListItem as i32),
        name_ref: Some(1),
        states: Some(1),
        bounds: Some(pb::Rect {
            x: 10,
            y: id as i32 * 20,
            w: 300,
            h: 20,
        }),
        value: Some(pb::Value {
            kind: Some(pb::value::Kind::Text("x".repeat(40))),
        }),
        ..Default::default()
    }
}

#[test]
fn a_300k_snapshot_crosses_a_256k_ring() {
    let (mut p, mut c, _view) = pair(DEFAULT_RING_BYTES);
    let nodes: Vec<pb::Node> = (1..=4_500).map(small_node).collect();
    let snap = pb::Snapshot {
        root: 1,
        nodes: nodes.clone(),
        new_strings: vec!["Row".into()],
        ..Default::default()
    };
    let frames = encode_parts(1, &split_snapshot(snap, MAX_PART_BYTES, MAX_PART_NODES));
    let total: usize = frames.iter().map(Vec::len).sum();
    assert!(total > DEFAULT_RING_BYTES, "{total} bytes");

    let mut got = Vec::new();
    let mut fulls = 0;
    for f in &frames {
        loop {
            match p.write_part(f) {
                WriteOutcome::Written => break,
                WriteOutcome::Full => {
                    fulls += 1;
                    assert!(fulls < 1_000, "the consumer never made room");
                    got.extend(c.read());
                }
                WriteOutcome::Dropped => panic!("a part was dropped"),
            }
        }
    }
    got.extend(c.read());
    assert!(fulls > 0, "the snapshot should not fit at once");
    assert!(!c.take_resync());
    assert!(got == frames);

    let mut back = Vec::new();
    for (i, f) in got.iter().enumerate() {
        let Body::Snapshot(s) = decode_frame(f, MAX_PART_BYTES).unwrap().body else {
            panic!("part {i} is not a snapshot")
        };
        assert_eq!(s.more, i + 1 < got.len());
        back.extend(s.nodes);
    }
    assert_eq!(back, nodes);
}

#[test]
fn ring_under_128k_is_refused() {
    assert_eq!(MIN_RING_BYTES, 128 * K);
    for size in [0, 4 * K, 64 * K, 128 * K - 8, 192 * K, MAX_RING_BYTES * 2] {
        assert!(RingProducer::create(size).is_err(), "{size}");
    }
    assert!(RingProducer::create(128 * K).is_ok());
    assert!(RingProducer::create(DEFAULT_RING_BYTES).is_ok());
    // A sealed memfd under the minimum is refused by the consumer too.
    let r = RingConsumer::open(raw_memfd(64 * K, SEALED), raw_eventfd());
    assert!(matches!(r, Err(RingError::BadSize(_))), "{r:?}");
}

#[test]
fn unsealed_memfd_is_refused() {
    let r = RingConsumer::open(raw_memfd(128 * K, 0), raw_eventfd());
    assert!(matches!(r, Err(RingError::Unsealed)), "{r:?}");
    // Sealed against growing and shrinking, but the seals can still change.
    let r = RingConsumer::open(
        raw_memfd(128 * K, libc::F_SEAL_GROW | libc::F_SEAL_SHRINK),
        raw_eventfd(),
    );
    assert!(matches!(r, Err(RingError::Unsealed)), "{r:?}");
    // Not a memfd at all: an eventfd has no seals.
    let r = RingConsumer::open(raw_eventfd(), raw_eventfd());
    assert!(r.is_err(), "{r:?}");
    // The hand-made one with every seal opens.
    assert!(RingConsumer::open(raw_memfd(128 * K, SEALED), raw_eventfd()).is_ok());
}

#[test]
fn growable_memfd_is_refused() {
    let r = RingConsumer::open(
        raw_memfd(128 * K, libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL),
        raw_eventfd(),
    );
    assert!(matches!(r, Err(RingError::Growable)), "{r:?}");
    let r = RingConsumer::open(
        raw_memfd(128 * K, libc::F_SEAL_GROW | libc::F_SEAL_SEAL),
        raw_eventfd(),
    );
    assert!(matches!(r, Err(RingError::Shrinkable)), "{r:?}");
}

#[test]
fn size_lie_is_refused() {
    let (_p, memfd, wake) = RingProducer::create(DEFAULT_RING_BYTES).unwrap();
    let r = RingConsumer::open_sized(memfd, wake, 2 * DEFAULT_RING_BYTES);
    assert!(
        matches!(r, Err(RingError::SizeMismatch { declared, actual })
            if declared == 2 * DEFAULT_RING_BYTES as u64 && actual == DEFAULT_RING_BYTES as u64),
        "{r:?}"
    );
    let (_p, memfd, wake) = RingProducer::create(DEFAULT_RING_BYTES).unwrap();
    assert!(RingConsumer::open_sized(memfd, wake, DEFAULT_RING_BYTES).is_ok());
    // A size that is not a power of two is refused whatever is declared.
    let r = RingConsumer::open(raw_memfd(200 * K, SEALED), raw_eventfd());
    assert!(matches!(r, Err(RingError::BadSize(_))), "{r:?}");
}

#[test]
fn a_hugetlb_memfd_is_refused() {
    // SAFETY: the name is a valid NUL-terminated string; the result is
    // checked before it is owned.
    let fd = unsafe {
        libc::memfd_create(
            c"pap-ring-huge".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING | libc::MFD_HUGETLB,
        )
    };
    if fd < 0 {
        eprintln!(
            "skipped: no hugetlb memfd here ({})",
            std::io::Error::last_os_error()
        );
        return;
    }
    // SAFETY: `fd` is a fresh descriptor nothing else owns.
    let f = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    // 2 MiB: an allowed ring size and a whole huge page.
    if let Err(e) = f.set_len(2 * K as u64 * K as u64) {
        eprintln!("skipped: can't size a hugetlb memfd here ({e})");
        return;
    }
    // SAFETY: plain fcntl on a descriptor we own.
    if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_ADD_SEALS, SEALED) } != 0 {
        eprintln!("skipped: can't seal a hugetlb memfd here");
        return;
    }
    let r = RingConsumer::open(OwnedFd::from(f), raw_eventfd());
    assert!(matches!(r, Err(RingError::NotShmem)), "{r:?}");
}

#[test]
fn wrong_layout_version_is_refused() {
    let fd = raw_memfd(128 * K, SEALED);
    let view = File::from(fd.try_clone().unwrap());
    put_u32(&view, layout::VERSION, 99);
    let r = RingConsumer::open(fd, raw_eventfd());
    assert!(matches!(r, Err(RingError::BadVersion(99))), "{r:?}");
}

#[test]
fn a_wake_that_is_not_an_eventfd_is_refused() {
    let (_p, memfd, _wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
    // A plain file (here another memfd) in place of the eventfd.
    let r = RingConsumer::open(memfd, raw_memfd(128 * K, SEALED));
    assert!(matches!(r, Err(RingError::NotEventfd)), "{r:?}");
}

#[test]
fn a_write_wakes_the_consumer() {
    let (mut p, memfd, wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
    let mut probe = File::from(wake.try_clone().unwrap());
    let mut c = RingConsumer::open(memfd, wake).unwrap();
    assert_eq!(p.write(&frame(1, 10)), WriteOutcome::Written);
    let mut n = [0u8; 8];
    probe.read_exact(&mut n).expect("the eventfd was signalled");
    assert!(u64::from_ne_bytes(n) >= 1);
    assert_eq!(c.read().len(), 1);
}

#[test]
fn bad_frames_are_never_written() {
    let (mut p, mut c, _view) = pair(MIN_RING_BYTES);
    assert_eq!(p.write(&[]), WriteOutcome::Dropped);
    assert!(c.read().is_empty());
    assert!(c.take_resync());
    // Shorter than a header: not a frame.
    assert_eq!(p.write_part(&[1u8; HEADER_LEN - 1]), WriteOutcome::Dropped);
    assert!(c.read().is_empty());
    assert!(c.take_resync());
    let too_big = vec![0u8; MAX_FRAME_BYTES + 1];
    assert_eq!(p.write_part(&too_big), WriteOutcome::Dropped);
    assert!(c.read().is_empty());
    assert!(c.take_resync());
}

/// The consumer keeps its own tail; what the producer writes there is ignored.
#[test]
fn a_scribbled_tail_is_ignored() {
    let (mut p, mut c, view) = pair(MIN_RING_BYTES);
    let f = frame(1, 100);
    assert_eq!(p.write(&f), WriteOutcome::Written);
    put_u64(&view, layout::TAIL, 12_345);
    assert_eq!(c.read(), vec![f]);
    assert!(!c.take_resync());
}

/// Head behind the tail, unaligned, or more than the ring ahead.
#[test]
fn a_bad_head_resyncs() {
    let cap = (MIN_RING_BYTES - layout::DATA) as u64;
    let (mut p, mut c, view) = pair(MIN_RING_BYTES);
    for _ in 0..3 {
        assert_eq!(p.write(&frame(1, 1_000)), WriteOutcome::Written);
    }
    let real = get_u64(&view, layout::HEAD);
    assert_eq!(c.read().len(), 3);
    for bad in [real - 8, real + 4, real + cap + 8, u64::MAX] {
        put_u64(&view, layout::HEAD, bad);
        assert!(c.read().is_empty(), "head {bad}");
        assert!(c.take_resync(), "head {bad}");
        put_u64(&view, layout::HEAD, real);
        let _ = c.read();
        let _ = c.take_resync();
    }
}

/// A head a whole lap ahead would make the consumer read the same records
/// twice: refused, so a drain never reads more than the data area.
#[test]
fn a_head_a_lap_ahead_resyncs() {
    let cap = MIN_RING_BYTES - layout::DATA;
    let (mut p, mut c, view) = pair(MIN_RING_BYTES);
    let half = frame(1, cap / 2 - 4 - HEADER_LEN);
    assert_eq!(p.write(&half), WriteOutcome::Written);
    assert_eq!(p.write(&half), WriteOutcome::Written);
    assert_eq!(get_u64(&view, layout::HEAD), cap as u64);
    put_u64(&view, layout::HEAD, 2 * cap as u64);
    assert!(c.read().is_empty());
    assert!(c.take_resync());
}

/// After a corrupt record the consumer drops what is in the ring and starts
/// again at the producer's head.
fn assert_recovers(p: &mut RingProducer, c: &mut RingConsumer) {
    let f = frame(77, 300);
    assert_eq!(p.write(&f), WriteOutcome::Written);
    assert_eq!(c.read(), vec![f]);
    assert!(!c.take_resync());
}

#[test]
fn a_zero_or_huge_length_resyncs() {
    for bad in [
        0,
        (HEADER_LEN - 1) as u32,
        (MAX_FRAME_BYTES + 1) as u32,
        u32::MAX - 1,
        // Fits the limit but runs past the head.
        5_000,
        // A pad marker that runs past the head.
        u32::MAX,
    ] {
        let (mut p, mut c, view) = pair(MIN_RING_BYTES);
        assert_eq!(p.write(&frame(1, 100)), WriteOutcome::Written);
        put_u32(&view, layout::DATA, bad.to_le());
        assert!(c.read().is_empty(), "len {bad}");
        assert!(c.take_resync(), "len {bad}");
        assert_recovers(&mut p, &mut c);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// A torn or forged length at the record the consumer reads next: it
    /// never panics, never returns a frame over the limit, and once the
    /// length is not the true one it either resyncs or stops exactly at the
    /// head. Either way it picks up the producer's next frame.
    #[test]
    fn torn_length_is_treated_as_corrupt_and_resyncs(
        frames in prop::collection::vec(1usize..3_000, 1..6),
        len in any::<u32>(),
        ctl in prop::collection::vec(any::<u8>(), layout::CONTROL),
        scribble_ctl in any::<bool>(),
    ) {
        let (mut p, mut c, view) = pair(MIN_RING_BYTES);
        for (i, n) in frames.iter().enumerate() {
            prop_assert_eq!(p.write(&frame(i as u64, *n)), WriteOutcome::Written);
        }
        let real_head = get_u64(&view, layout::HEAD);
        put_u32(&view, layout::DATA, len.to_le());
        if scribble_ctl {
            view.write_all_at(&ctl, 0).unwrap();
        }
        let got = c.read();
        let cap = MIN_RING_BYTES - layout::DATA;
        prop_assert!(got.iter().all(|f| !f.is_empty() && f.len() <= MAX_FRAME_BYTES));
        prop_assert!(got.iter().map(Vec::len).sum::<usize>() <= cap);
        let true_len = (HEADER_LEN + frames[0]) as u32;
        if !scribble_ctl && ((len as usize) < HEADER_LEN || len as usize > MAX_FRAME_BYTES) {
            prop_assert!(got.is_empty());
            prop_assert!(c.take_resync());
        }
        if !scribble_ctl && len == true_len {
            prop_assert_eq!(got.len(), frames.len());
            prop_assert!(!c.take_resync());
        }
        // Put a sane head back (a scribbled one may sit anywhere) and check
        // the ring still carries frames.
        let _ = c.take_resync();
        put_u64(&view, layout::HEAD, real_head);
        let _ = c.read();
        let _ = c.take_resync();
        if !scribble_ctl {
            assert_recovers(&mut p, &mut c);
        }
    }

    /// A producer that writes random bytes anywhere, at any time, between
    /// its own writes and the consumer's drains.
    #[test]
    fn hostile_producer_never_panics(
        steps in prop::collection::vec(
            (0u8..4, any::<u64>(), any::<u32>(), 1usize..9_000),
            1..40,
        ),
    ) {
        let (mut p, mut c, view) = pair(MIN_RING_BYTES);
        let cap = MIN_RING_BYTES - layout::DATA;
        for (op, a, b, n) in steps {
            match op {
                0 => { let _ = p.write(&frame(a, n)); }
                1 => {
                    // A u64 anywhere in the control block.
                    put_u64(&view, (a as usize % (layout::CONTROL / 8)) * 8, b as u64 | (a << 32));
                }
                2 => {
                    // A u32 anywhere in the data area.
                    let at = layout::DATA + (a as usize % (cap / 4)) * 4;
                    put_u32(&view, at, b);
                }
                _ => {
                    let got = c.read();
                    prop_assert!(got.iter().all(|f| !f.is_empty() && f.len() <= MAX_FRAME_BYTES));
                    prop_assert!(got.iter().map(Vec::len).sum::<usize>() <= cap);
                    let _ = c.take_resync();
                }
            }
        }
        let got = c.read();
        prop_assert!(got.iter().all(|f| !f.is_empty() && f.len() <= MAX_FRAME_BYTES));
    }
}

/// The producer shares the wake's open file description: it clears
/// `O_NONBLOCK` on its copy (so on the consumer's too) and drains the
/// counter after the wake. The consumer's drain must still return at once,
/// with the frame, and leave the counter reset when there is one to reset.
#[test]
fn a_producer_cannot_make_the_wake_block() {
    use std::sync::mpsc;
    use std::time::Duration;

    let (mut p, memfd, wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
    let mut theirs = File::from(wake.try_clone().unwrap());
    let c = RingConsumer::open(memfd, wake).unwrap();

    // SAFETY: plain fcntl calls on a descriptor the test owns.
    let fl = unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_GETFL) };
    assert!(fl >= 0);
    // SAFETY: as above.
    assert_eq!(
        unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_SETFL, fl & !libc::O_NONBLOCK) },
        0
    );
    // SAFETY: as above, on the consumer's own copy.
    let ours = unsafe { libc::fcntl(c.wake_fd().as_raw_fd(), libc::F_GETFL) };
    assert_eq!(
        ours & libc::O_NONBLOCK,
        0,
        "the flags are shared, so the consumer's fd blocks now"
    );

    // The producer wakes, then drains the counter itself (it is 1, so this
    // blocking read returns at once).
    assert_eq!(p.write(&frame(1, 10)), WriteOutcome::Written);
    let mut n = [0u8; 8];
    theirs.read_exact(&mut n).unwrap();

    // The consumer drains on another thread; a blocked read would never send.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut c = c;
        let frames = c.read();
        tx.send((frames.len(), c)).ok();
    });
    let (got, mut c) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the consumer's drain blocked on the wake fd");
    assert_eq!(got, 1);

    // A wake that is there is still reset: after a drain the fd is quiet.
    assert_eq!(p.write(&frame(2, 10)), WriteOutcome::Written);
    assert_eq!(c.read().len(), 1);
    let mut pfd = libc::pollfd {
        fd: c.wake_fd().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` is one valid pollfd.
    assert_eq!(
        unsafe { libc::poll(&mut pfd, 1, 0) },
        0,
        "the drain reset the wake counter"
    );
}

/// A semaphore-mode eventfd gives back 1 per read, so the producer could
/// keep the wake readable for good. Refused when `/proc` shows the mode
/// (fdinfo's `eventfd-semaphore:` line, Linux 6.4 and later).
#[test]
fn a_semaphore_wake_is_refused() {
    let (_p, memfd, _wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
    // SAFETY: eventfd takes no pointers; the result is checked before use.
    let fd = unsafe {
        libc::eventfd(
            0,
            libc::EFD_CLOEXEC | libc::EFD_NONBLOCK | libc::EFD_SEMAPHORE,
        )
    };
    assert!(fd >= 0);
    // SAFETY: `fd` is a fresh descriptor nothing else owns.
    let sem = unsafe { OwnedFd::from_raw_fd(fd) };
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).unwrap_or_default();
    let shown = info.lines().any(|l| l.starts_with("eventfd-semaphore:"));
    let r = RingConsumer::open(memfd, sem);
    if shown {
        assert!(matches!(r, Err(RingError::SemaphoreWake)), "{:?}", r.err());
    } else {
        // An older kernel: accepted, and edge-triggered waiting holds.
        eprintln!("this kernel's fdinfo hides the eventfd mode; nothing to check");
        assert!(r.is_ok(), "{:?}", r.err());
    }
}

/// The plain eventfd the producer makes is neither semaphore nor refused by
/// the RWF_NOWAIT check, and open takes at most one pending wake: a drain
/// right after open finds the frame written before it.
#[test]
fn open_checks_the_wake_and_a_first_drain_finds_earlier_frames() {
    let (mut p, memfd, wake) = RingProducer::create(MIN_RING_BYTES).unwrap();
    assert_eq!(p.write(&frame(1, 10)), WriteOutcome::Written);
    let mut c = RingConsumer::open(memfd, wake).expect("a plain eventfd passes");
    assert_eq!(c.read().len(), 1);
}
