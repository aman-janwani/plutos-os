//! One ring's frames, from the drain to the helper's copy of the app's tree
//! (Task 22): frames wait for the picture they belong to, a stream out of
//! step starts again at a fresh snapshot, and nothing a provider sends makes
//! the helper hold more than its limits or ask more often than it may. Pure
//! logic: the Wayland side (`pap/consumer.rs`) is tested in the rig.
#![allow(dead_code, unused_imports)]

#[path = "../src/logic.rs"]
mod logic;
#[path = "../src/pap/mod.rs"]
mod pap;
#[path = "support/pikko_mods.rs"]
mod pikko;
#[path = "../src/walk.rs"]
mod walk;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pap::pace::{Ask, Feed, Share, Shown, Turns, Worked};
use pap::scene::{SceneStream, Unanswered};
use pap::sources::{
    InvokeError, LOG_EVERY, LogGate, MAX_RING_INVOKE, NativeSource, Refusal, SharedSources,
    Sources, Taken, frame_of, shell_sources, window_sources,
};
use pap_schema::{Body, StringTable, encode_frame, encode_parts, pb};
use pap_tree::{Mirror, Node, NodeValue, RectI, Role, diff};
use pikko::config::RingLimits;
use pikko::windows::CompWindow;
use pikko_agent::computer::Rect;
use tokio::sync::{mpsc, watch};

const NOTES: &str = "org.pikkoos.Notes";

fn source() -> (NativeSource, mpsc::Receiver<pb::Invoke>) {
    let (tx, rx) = mpsc::channel(8);
    (NativeSource::window(7, NOTES.into(), 0b11111, tx), rx)
}

fn tree(names: &[String]) -> Mirror {
    let ids: Vec<u64> = (2..2 + names.len() as u64).collect();
    let mut nodes = vec![Node {
        name: "Notes".into(),
        children: ids.clone(),
        ..Node::new(1, Role::Window)
    }];
    nodes.extend(ids.iter().zip(names).map(|(id, n)| Node {
        name: n.clone(),
        ..Node::new(*id, Role::Button)
    }));
    Mirror::from_tree(0, 1, nodes, None)
}

/// An app: its tree, its string table and its seqs.
struct Provider {
    seq: u64,
    tree: Mirror,
    strings: StringTable,
}

impl Provider {
    fn new(names: &[&str]) -> Provider {
        Provider {
            seq: 0,
            tree: tree(&owned(names)),
            strings: StringTable::default(),
        }
    }
    fn snapshot(&mut self) -> Vec<Vec<u8>> {
        let parts = self.tree.to_snapshot(&mut self.strings);
        let frames = encode_parts(self.seq + 1, &parts);
        self.seq += frames.len() as u64;
        frames
    }
    fn change(&mut self, names: &[&str]) -> Vec<u8> {
        let next = tree(&owned(names));
        let d = diff(&self.tree, &next, &mut self.strings);
        self.tree = next;
        self.frame(Body::Diff(d))
    }
    fn frame(&mut self, b: Body) -> Vec<u8> {
        self.seq += 1;
        encode_frame(self.seq, self.seq - 1, &b)
    }
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

fn names(s: &NativeSource) -> Vec<String> {
    s.mirror.iter().skip(1).map(|n| n.name.clone()).collect()
}

fn limits() -> RingLimits {
    RingLimits::default()
}

/// A stream whose first snapshot (seq 1, `names`) is in and on screen.
fn started(names: &[&str], now: Instant) -> (SceneStream, NativeSource, Provider) {
    let (mut s, rx) = source();
    // Its invokes still have somewhere to go.
    std::mem::forget(rx);
    let mut p = Provider::new(names);
    let mut st = SceneStream::new(limits(), now);
    for f in p.snapshot() {
        st.frame(&mut s, f, now);
    }
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(s.mirror.seq(), p.seq);
    (st, s, p)
}

/// The compositor says `seq` is on screen, and all that waited for it is
/// applied.
fn shown(st: &mut SceneStream, s: &mut NativeSource, seq: u64, now: Instant) {
    st.committed(seq);
    while st.apply_next(s, now) {}
}

const MS: Duration = Duration::from_millis(1);

// ---- the picture decides ------------------------------------------------------

#[test]
fn frames_after_commit_seq_wait_for_commit() {
    let now = Instant::now();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    let a = p.change(&["Save", "Open"]);
    let b = p.change(&["Save", "Open", "Close"]);
    let at_a = p.seq - 1;
    st.frame(&mut s, a, now);
    st.frame(&mut s, b, now);
    assert_eq!(names(&s), ["Save"], "neither is on screen yet");
    assert_eq!(st.waiting(), 2);
    shown(&mut st, &mut s, at_a, now);
    assert_eq!(names(&s), ["Save", "Open"], "only what was drawn");
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(names(&s), ["Save", "Open", "Close"]);
    assert_eq!(st.waiting(), 0);
    // A commit that came first: the frame applies as it arrives.
    shown(&mut st, &mut s, p.seq + 1, now);
    let c = p.change(&["Save"]);
    st.frame(&mut s, c, now);
    assert_eq!(names(&s), ["Save"]);
    assert!(!st.ask(now), "nothing went wrong");
}

#[test]
fn an_invoke_result_is_heard_before_its_picture() {
    let now = Instant::now();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    let mut answer = s
        .send_invoke(pb::Invoke {
            request_id: 70_000,
            action: 1,
            ..Default::default()
        })
        .unwrap();
    let change = p.change(&["Saved"]);
    let result = p.frame(Body::InvokeResult(pb::InvokeResult {
        request_id: 70_000,
        status: pb::InvokeStatus::Done as i32,
        result_seq: 2,
        ..Default::default()
    }));
    st.frame(&mut s, change, now);
    st.frame(&mut s, result, now);
    assert_eq!(answer.try_recv().unwrap().request_id, 70_000);
    assert_eq!(names(&s), ["Save"], "the tree waits for the picture");
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(names(&s), ["Saved"]);
    assert_eq!(s.mirror.seq(), p.seq, "its place in the chain is kept");
}

#[test]
fn a_snapshot_bigger_than_the_wait_is_taken_in_parts_but_shown_whole() {
    let now = Instant::now();
    let l = RingLimits {
        waiting_bytes: 100 * 1024,
        waiting_frames: 4,
        ..limits()
    };
    let (mut s, _rx) = source();
    let many: Vec<String> = (0..9000)
        .map(|i| format!("row {i} {}", "x".repeat(60)))
        .collect();
    let mut p = Provider::new(&[]);
    p.tree = tree(&many);
    let frames = p.snapshot();
    assert!(frames.len() > 8, "{} parts", frames.len());
    let mut st = SceneStream::new(l, now);
    for f in frames {
        st.frame(&mut s, f, now);
        assert!(s.mirror.is_empty(), "nothing shows before the picture");
        assert!(st.waiting() <= 1, "only the last part waits");
    }
    assert!(!st.ask(now));
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(s.mirror.len(), 9001);
}

#[test]
fn what_waits_is_bounded() {
    let now = Instant::now();
    for l in [
        RingLimits {
            waiting_frames: 5,
            ..limits()
        },
        RingLimits {
            waiting_bytes: 2000,
            ..limits()
        },
    ] {
        let (mut s, _rx) = source();
        let mut p = Provider::new(&["Save"]);
        let mut st = SceneStream::new(l.clone(), now);
        for f in p.snapshot() {
            st.frame(&mut s, f, now);
        }
        shown(&mut st, &mut s, p.seq, now);
        let long = "y".repeat(300);
        for i in 0..50 {
            let f = p.change(&[&format!("{i} {long}")]);
            st.frame(&mut s, f, now);
            assert!(st.waiting() <= l.waiting_frames && st.waiting_bytes() <= l.waiting_bytes);
        }
        assert!(st.ask(now), "over the bound: a fresh snapshot");
        assert_eq!(names(&s), ["Save"], "the last good tree, for now");
        // The rest of the old stream is passed over; the snapshot restarts it.
        for f in p.snapshot() {
            st.frame(&mut s, f, now);
        }
        shown(&mut st, &mut s, p.seq, now);
        assert_eq!(s.mirror.seq(), p.seq);
        assert!(!st.ask(now + Duration::from_secs(3600)));
    }
}

// ---- out of step --------------------------------------------------------------

#[test]
fn a_frame_on_another_base_starts_again_from_a_snapshot() {
    let now = Instant::now();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    let _lost = p.change(&["Save", "Open"]);
    let next = p.change(&["Save", "Open", "Close"]);
    let after = p.change(&["Nothing"]);
    shown(&mut st, &mut s, p.seq, now);
    st.frame(&mut s, next, now);
    assert_eq!(names(&s), ["Save"]);
    assert!(st.ask(now));
    st.frame(&mut s, after, now);
    assert_eq!(names(&s), ["Save"], "only a snapshot applies now");
    for f in p.snapshot() {
        st.frame(&mut s, f, now);
    }
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(names(&s), ["Nothing"]);
}

#[test]
fn the_ring_resync_flag_waits_for_the_apps_own_snapshot_first() {
    let now = Instant::now();
    let l = limits();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    shown(&mut st, &mut s, 1000, now);
    st.resync(now);
    // What follows the drop and isn't a snapshot's first part is skipped,
    // a later part of one included.
    let d = p.change(&["Open"]);
    st.frame(&mut s, d, now);
    let part = p.frame(Body::Snapshot(pb::Snapshot {
        root: 1,
        ..Default::default()
    }));
    st.frame(&mut s, part, now);
    assert_eq!(names(&s), ["Save"]);
    assert!(!st.ask(now), "the app writes one by itself");
    for f in p.snapshot() {
        st.frame(&mut s, f, now);
    }
    assert_eq!(names(&s), ["Open"]);
    assert!(!st.ask(now + Duration::from_secs(60)));
    // It doesn't: then it is asked.
    st.resync(now);
    assert_eq!(st.wake_at(now), Some(now + l.own_snapshot_within));
    assert!(st.ask(now + l.own_snapshot_within));
}

#[test]
fn a_broken_app_is_asked_at_a_bounded_rate() {
    let mut now = Instant::now();
    let l = limits();
    let (mut st, mut s, _p) = started(&["Save"], now);
    let (end, mut asked) = (now + Duration::from_secs(60), Vec::new());
    while now < end {
        st.frame(&mut s, b"not a frame at all, ever. really.".to_vec(), now);
        if st.ask(now) {
            asked.push(now);
        }
        now += 5 * MS;
    }
    for w in asked.windows(2) {
        assert!(w[1] - w[0] >= l.snapshot_every, "{:?}", w[1] - w[0]);
    }
    assert!((3..20).contains(&asked.len()), "{} times", asked.len());
}

#[test]
fn a_tree_out_of_step_too_long_is_dropped() {
    let now = Instant::now();
    let l = limits();
    let (mut st, mut s, _p) = started(&["Save"], now);
    st.resync(now);
    st.tick(&mut s, now + l.stale_after - MS);
    assert_eq!(names(&s), ["Save"]);
    st.tick(&mut s, now + l.stale_after);
    assert!(s.mirror.is_empty(), "the bridge reads the window now");
    // A stream in step is never dropped, however long it is quiet.
    let (mut st, mut s, _p) = started(&["Save"], now);
    st.tick(&mut s, now + Duration::from_secs(3600));
    assert_eq!(names(&s), ["Save"]);
}

/// An app that lost frames and is then minimised: its snapshot came, but
/// its picture never does.
#[test]
fn a_stale_tree_goes_even_while_the_snapshot_waits_for_its_picture() {
    let now = Instant::now();
    let l = limits();
    for rows in [2, 9000] {
        let (mut st, mut s, mut p) = started(&["Save"], now);
        st.resync(now);
        p.tree = tree(&(0..rows).map(|i| format!("row {i}")).collect::<Vec<_>>());
        for f in p.snapshot() {
            st.frame(&mut s, f, now);
        }
        assert_eq!(names(&s), ["Save"], "the old tree meanwhile");
        let late = now + l.stale_after;
        assert_eq!(st.wake_at(now), Some(late), "looked at again by itself");
        st.tick(&mut s, late);
        assert!(s.mirror.is_empty(), "the bridge reads the window now");
        assert_eq!(st.wake_at(late), None);
        // The window is shown again: the snapshot that waited is its tree.
        shown(&mut st, &mut s, p.seq, late + l.stale_after);
        assert_eq!(s.mirror.len(), rows + 1);
        assert_eq!(s.mirror.seq(), p.seq);
        st.tick(&mut s, late + Duration::from_secs(3600));
        assert_eq!(s.mirror.len(), rows + 1, "in step again");
    }
}

#[test]
fn a_snapshot_that_stops_half_way_is_asked_for_again() {
    let now = Instant::now();
    let l = limits();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    p.tree = tree(&(0..3000).map(|i| format!("row {i}")).collect::<Vec<_>>());
    let first = p.snapshot().remove(0);
    st.frame(&mut s, first, now);
    let late = now + l.stale_after;
    assert_eq!(st.wake_at(now), Some(late), "looked at again by itself");
    assert_eq!(names(&s), ["Save"], "the old tree meanwhile");
    st.tick(&mut s, late);
    assert!(st.ask(late));
    assert!(s.mirror.is_empty(), "out of step for that long: it goes");
}

#[test]
fn an_unknown_kind_is_skipped_and_the_stream_goes_on() {
    let now = Instant::now();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    let mut odd = p.frame(Body::Settle(pb::Settle {
        busy: false,
        test_sent_unix_us: None,
    }));
    odd[6..8].copy_from_slice(&99u16.to_le_bytes());
    let next = p.change(&["Open"]);
    st.frame(&mut s, odd, now);
    st.frame(&mut s, next, now);
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(names(&s), ["Open"]);
    assert!(!st.ask(now));
}

// ---- whose window, and what the compositor said -------------------------------

fn window(id: u32, pid: i32, app: &str, title: &str) -> CompWindow {
    CompWindow {
        id,
        pid,
        app_id: app.into(),
        title: title.into(),
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        },
        output: "HDMI-A-1".into(),
        stacking: id,
        state: 0,
    }
}

fn with_tree(mut s: NativeSource) -> NativeSource {
    for f in Provider::new(&["New note"]).snapshot() {
        s.take(&frame_of(&f).unwrap());
    }
    s
}

#[test]
fn a_ring_is_matched_by_window_id() {
    let windows = [
        window(7, 50, NOTES, "Notes"),
        window(8, 50, NOTES, "Homework"),
    ];
    let mut all = Sources::default();
    // By the compositor's id alone: not the pid, the xdg app id or a title.
    assert_eq!(all.add_ring(1, with_tree(source().0), &limits()), Ok(()));
    assert_eq!(window_sources(&all, &windows), [(7, 1)].into());
    // With no tree yet it claims nothing: the bridge reads the window.
    all.get_mut(1).unwrap().mirror = Mirror::new();
    assert!(window_sources(&all, &windows).is_empty());
    // Its window isn't listed (minimised, another workspace): no match.
    let mut far = with_tree(source().0);
    far.window_id = Some(99);
    assert_eq!(all.add_ring(2, far, &limits()), Ok(()));
    assert!(window_sources(&all, &windows).is_empty());
}

#[test]
fn rings_have_their_own_places_and_one_app_cant_take_them_all() {
    let l = RingLimits {
        max_scenes: 3,
        max_scenes_per_app: 2,
        ..limits()
    };
    let other = || {
        let (tx, _rx) = mpsc::channel(1);
        NativeSource::window(9, "org.example.Other".into(), 1, tx)
    };
    let mut all = Sources::default();
    assert!(all.add_ring(1, source().0, &l).is_ok());
    assert!(all.add_ring(2, source().0, &l).is_ok());
    assert!(all.add_ring(3, source().0, &l).is_err(), "its share");
    assert!(all.add_ring(4, other(), &l).is_ok());
    assert!(all.add_ring(5, other(), &l).is_err(), "full");
    // One that isn't read is still known: its window's rights count.
    assert_eq!(all.len(), 5);
    assert_eq!(all.iter().filter(|(_, r)| r.unread).count(), 2);
    all.remove(1);
    assert!(all.add_ring(6, source().0, &l).is_ok(), "a place again");
}

// ---- invokes ------------------------------------------------------------------

#[test]
fn an_invoke_over_the_compositors_limit_is_never_sent() {
    let (mut s, mut rx) = source();
    let inv = |text: usize| pb::Invoke {
        request_id: 70_001,
        action: 1,
        params: vec![pb::ParamValue {
            name: "value".into(),
            value: Some(pb::param_value::Value::Text("z".repeat(text))),
        }],
        ..Default::default()
    };
    assert_eq!(
        s.send_invoke(inv(MAX_RING_INVOKE)).unwrap_err(),
        InvokeError::TooLong
    );
    assert!(s.pending.is_empty() && rx.try_recv().is_err());
    assert!(s.send_invoke(inv(3900)).is_ok());
    assert!(rx.try_recv().is_ok());
}

#[test]
fn a_refusal_ends_the_invoke_it_belongs_to() {
    let (mut s, _rx) = source();
    let inv = |id| pb::Invoke {
        request_id: id,
        action: 1,
        ..Default::default()
    };
    let mut a = s.send_invoke(inv(70_001)).unwrap();
    let mut b = s.send_invoke(inv(70_002)).unwrap();
    // The compositor answers in order: a refusal comes before the sync
    // sent right after the invoke it refuses.
    let mut sent = Unanswered::default();
    sent.sent(70_001);
    sent.sent(70_002);
    sent.passed(70_001);
    let id = sent.refused().unwrap();
    s.refuse(id, Refusal::Gone);
    assert_eq!(id, 70_002);
    assert!(a.try_recv().is_err(), "the first is still the app's");
    assert_eq!(
        b.try_recv().unwrap().status,
        pb::InvokeStatus::Refused as i32,
        "not sent, so nothing happened"
    );
    assert_eq!(s.take_refusal(70_002), Some(Refusal::Gone));
    assert_eq!(s.take_refusal(70_002), None);
    sent.passed(70_002);
    assert_eq!(sent.refused(), None, "a refusal nothing was sent for");
}

/// What was sent is asked of the app only while somebody still waits for it.
#[test]
fn an_invoke_nobody_waits_for_any_more_is_not_wanted() {
    let (mut s, mut rx) = source();
    let inv = |id| pb::Invoke {
        request_id: id,
        action: 1,
        ..Default::default()
    };
    let waits = s.send_invoke(inv(1)).unwrap();
    let gave_up = s.send_invoke(inv(2)).unwrap();
    drop(gave_up);
    assert!(rx.try_recv().is_ok() && rx.try_recv().is_ok());
    assert!(s.awaits(1));
    assert!(!s.awaits(2), "its asker timed out (and may have pressed)");
    assert!(!s.awaits(3), "never asked");
    s.refuse(1, Refusal::Gone);
    assert!(!s.awaits(1));
    drop(waits);
}

// ---- one app can't have all the time, or all the memory -----------------------

/// A window of `n` rows, whose first row's two parts change places.
struct Big {
    first: Vec<Vec<u8>>,
    seq: u64,
}

impl Big {
    fn new(n: u64) -> Big {
        let mut nodes = vec![Node {
            children: (0..n).map(|i| 2 + 3 * i).collect(),
            ..Node::new(1, Role::Window)
        }];
        for i in 0..n {
            let id = 2 + 3 * i;
            nodes.push(Node {
                children: vec![id + 1, id + 2],
                ..Node::new(id, Role::Pane)
            });
            nodes.push(Node::new(id + 1, Role::Button));
            nodes.push(Node::new(id + 2, Role::Button));
        }
        let m = Mirror::from_tree(0, 1, nodes, None);
        let first = encode_parts(1, &m.to_snapshot(&mut StringTable::default()));
        let seq = first.len() as u64;
        Big { first, seq }
    }

    /// `n` small diffs, each of which has the whole tree looked through.
    fn swaps(&mut self, n: u64) -> Vec<Vec<u8>> {
        (0..n)
            .map(|i| {
                self.seq += 1;
                let ids = if i % 2 == 0 { vec![4, 3] } else { vec![3, 4] };
                let d = pb::Diff {
                    upserts: vec![pb::Node {
                        id: 2,
                        children: Some(pb::IdList { ids }),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                encode_frame(self.seq, self.seq - 1, &Body::Diff(d))
            })
            .collect()
    }
}

/// The picture of `seq` is on screen.
fn seen(seq: u64) -> Shown {
    Shown { seq, place: None }
}

fn shared() -> SharedSources {
    SharedSources::default()
}

/// Tag `tag`'s ring, of `app`, in `all`.
fn ring_feed(
    all: &SharedSources,
    tag: u32,
    app: &str,
    turns: &Arc<Turns>,
    l: &RingLimits,
) -> (Feed, watch::Sender<Shown>, mpsc::UnboundedReceiver<Ask>) {
    let (tx, rx) = mpsc::channel(8);
    std::mem::forget(rx);
    let s = NativeSource::window(u64::from(tag), app.into(), 3, tx);
    all.lock().unwrap().add_ring(tag, s, l).unwrap();
    let (committed, commits) = watch::channel(Shown::default());
    let (asks, asked) = mpsc::unbounded_channel();
    let f = Feed::new(
        tag,
        app.into(),
        all.clone(),
        turns.clone(),
        commits,
        asks,
        l.clone(),
    );
    (f, committed, asked)
}

fn seq_of(all: &SharedSources, tag: u32) -> u64 {
    all.lock().unwrap().get(tag).map_or(0, |s| s.mirror.seq())
}

/// All the share there is: these tests are about the turns.
fn no_share() -> RingLimits {
    RingLimits {
        app_burst: Duration::from_secs(3600),
        ..limits()
    }
}

/// One thread, so anything else runs only when the flood lets it: counted in
/// frames, not in time.
#[tokio::test]
async fn a_flood_of_small_diffs_on_a_big_tree_lets_other_work_through() {
    const N: u64 = 400;
    // Either the frames come when their pictures are on screen, or they all
    // wait and one commit shows them.
    for waiting in [false, true] {
        let l = RingLimits {
            waiting_frames: 2 * N as usize,
            ..no_share()
        };
        let all = shared();
        let turns = Arc::new(Turns::new(l.clone()));
        let (mut big, committed, _asked) = ring_feed(&all, 1, NOTES, &turns, &l);
        let mut app = Big::new(7000);
        let start = app.seq;
        committed.send_replace(seen(start));
        let first = std::mem::take(&mut app.first);
        assert!(matches!(big.work(|| (first, false)).await, Worked::Done));
        assert_eq!(seq_of(&all, 1), start);

        let mut swaps = app.swaps(N);
        if waiting {
            let held = std::mem::take(&mut swaps);
            assert!(matches!(big.work(|| (held, false)).await, Worked::Done));
            assert_eq!(seq_of(&all, 1), start, "none is on screen yet");
        }
        committed.send_replace(seen(start + N));
        let flood = tokio::spawn(async move { big.work(|| (swaps, false)).await });

        // It is under way before anybody else comes.
        while seq_of(&all, 1) == start {
            tokio::task::yield_now().await;
        }

        // Another app's change, and a read.
        let (mut small, shown, _asked) = ring_feed(&all, 2, "org.example.Other", &turns, &l);
        let mut p = Provider::new(&["Save"]);
        shown.send_replace(seen(1));
        let f = p.snapshot();
        assert!(matches!(small.work(|| (f, false)).await, Worked::Done));
        assert_eq!(seq_of(&all, 2), 1);
        let at = seq_of(&all, 1) - start;
        assert!(at < N / 4, "{at} of {N} went first (waiting: {waiting})");

        // The student says no: it counts at once, and the flood ends there.
        all.lock().unwrap().get_mut(1).unwrap().stop_reading();
        assert!(matches!(flood.await.unwrap(), Worked::Gone));
        assert_eq!(seq_of(&all, 1), 0, "nothing of it is left");
    }
}

#[tokio::test]
async fn an_app_over_its_share_of_time_is_dropped_and_rests() {
    let l = RingLimits {
        app_burst: Duration::from_millis(500),
        app_share: 1_000_000,
        ..limits()
    };
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let (mut f, committed, _asked) = ring_feed(&all, 1, NOTES, &turns, &l);
    let mut app = Big::new(2000);
    let start = app.seq;
    committed.send_replace(seen(u64::MAX));
    let first = std::mem::take(&mut app.first);
    assert!(matches!(f.work(|| (first, false)).await, Worked::Done));
    let swaps = app.swaps(20_000);
    let before = Instant::now();
    let Worked::RestUntil(until) = f.work(|| (swaps, false)).await else {
        panic!("it was let go on");
    };
    assert!(until >= before + l.snapshot_every);
    let at = seq_of(&all, 1) - start;
    assert!(at < 20_000, "it stopped part way: {at}");
    let all = all.lock().unwrap();
    let s = all.get(1).unwrap();
    assert!(!s.mirror.is_empty(), "the last good tree, for now");
    assert_eq!(s.queued, 0, "the rest is dropped");
}

#[test]
fn an_apps_share_fills_up_again_with_time() {
    let l = RingLimits {
        app_burst: Duration::from_millis(100),
        app_share: 4,
        ..limits()
    };
    let now = Instant::now();
    let mut s = Share::new(&l, now);
    assert!(s.spend(90 * MS, now, &l));
    assert!(!s.spend(20 * MS, now, &l), "used up");
    assert!(
        s.spend(20 * MS, now + 100 * MS, &l),
        "a quarter of the time"
    );
    // A quarter of the time, for ever, is fine.
    let (mut s, mut t) = (Share::new(&l, now), now);
    for _ in 0..1000 {
        t += 40 * MS;
        assert!(s.spend(10 * MS, t, &l));
    }
    // Half of it isn't.
    assert!((0..100).any(|_| {
        t += 40 * MS;
        !s.spend(20 * MS, t, &l)
    }));
}

#[test]
fn a_ring_that_overworked_rests_longer_each_time() {
    let mut now = Instant::now();
    let l = limits();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    let mut rests = Vec::new();
    for _ in 0..8 {
        let until = st.overworked(now);
        rests.push(until - now);
        st.resync(now);
        assert!(!st.ask(until - MS), "not asked while it rests");
        now = until;
    }
    assert_eq!(rests[0], l.snapshot_every);
    assert!(rests.windows(2).all(|w| w[1] >= w[0]));
    assert_eq!(*rests.last().unwrap(), l.snapshot_at_most_every);
    // Its next whole snapshot is taken as ever.
    for f in p.snapshot() {
        st.frame(&mut s, f, now);
    }
    shown(&mut st, &mut s, p.seq, now);
    assert_eq!(s.mirror.seq(), p.seq);
    // After a good while it starts small again.
    now += 2 * l.snapshot_at_most_every;
    assert_eq!(st.overworked(now) - now, l.snapshot_every);
}

/// The largest tree Plutos's own apps send (`MAX_TREE_NODES` in
/// desktop/ui's observe.ts), with 60 letters a node and a long essay.
fn largest_built_in() -> Mirror {
    const PAGE: u64 = 500;
    let mut nodes = vec![Node {
        children: (2..=50_000).step_by(PAGE as usize).collect(),
        ..Node::new(1, Role::Window)
    }];
    nodes.extend((2..=50_000).map(|id| Node {
        name: format!("{id:05} {}", "w".repeat(54)),
        value: (id == 3).then(|| NodeValue::Text("e".repeat(300_000))),
        children: if id % PAGE == 2 {
            (id + 1..(id + PAGE).min(50_001)).collect()
        } else {
            vec![]
        },
        ..Node::new(id, Role::Paragraph)
    }));
    Mirror::from_tree(0, 1, nodes, None)
}

#[test]
fn the_largest_built_in_document_fits_the_budget_even_while_it_is_sent_again() {
    let l = limits();
    let mut all = Sources::default();
    assert!(all.add_ring(1, source().0, &l).is_ok());
    let mut p = Provider::new(&[]);
    p.tree = largest_built_in();
    let mut most = 0;
    for _ in 0..2 {
        for f in p.snapshot() {
            let s = all.get_mut(1).unwrap();
            assert!(matches!(s.take(&frame_of(&f).unwrap()), Taken::Applied(_)));
            assert!(all.keep_within(&l).is_empty());
            most = most.max(all.get(1).unwrap().memory());
        }
    }
    assert_eq!(all.get(1).unwrap().mirror.len(), 50_000);
    println!("the most it took: {most} of {}", l.app_bytes);
}

#[test]
fn over_a_budget_the_biggest_goes_unread() {
    let (tx, _rx) = mpsc::channel(1);
    let add = |all: &mut Sources, tag: u32, app: &str, rows: usize, l: &RingLimits| {
        let mut s = NativeSource::window(u64::from(tag), app.into(), 3, tx.clone());
        let mut p = Provider::new(&[]);
        p.tree = tree(&(0..rows).map(|i| format!("{i}")).collect::<Vec<_>>());
        for f in p.snapshot() {
            s.take(&frame_of(&f).unwrap());
        }
        all.add_ring(tag, s, l).unwrap();
    };
    let l = RingLimits {
        app_bytes: 1_000_000,
        total_bytes: 1_500_000,
        ..limits()
    };
    let mut all = Sources::default();
    add(&mut all, 1, "org.a.A", 1000, &l); // about 400 kB
    add(&mut all, 2, "org.b.B", 500, &l);
    assert!(all.keep_within(&l).is_empty());
    // One app's windows together: its biggest goes, the other app's stay.
    add(&mut all, 3, "org.a.A", 2000, &l);
    assert_eq!(all.keep_within(&l), [3]);
    let s = all.get(3).unwrap();
    assert!(s.unread && s.mirror.is_empty());
    assert!(!all.get(1).unwrap().unread);
    // Everybody together: the app that takes the most pays.
    add(&mut all, 4, "org.c.C", 2000, &l);
    assert!(all.keep_within(&l).is_empty());
    add(&mut all, 5, "org.d.D", 900, &l);
    assert_eq!(all.keep_within(&l), [4]);
    // What waits to be taken counts too.
    all.get_mut(2).unwrap().queued = 2_000_000;
    assert_eq!(all.keep_within(&l), [2]);
    assert_eq!(all.get(2).unwrap().queued, 0);
}

/// Found over while its frames come in: the ring ends, and the connection's
/// task is told to unsubscribe.
#[tokio::test]
async fn a_ring_over_its_budget_is_stopped() {
    let l = RingLimits {
        app_bytes: 300_000,
        ..limits()
    };
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let (mut f, committed, mut asked) = ring_feed(&all, 9, NOTES, &turns, &l);
    committed.send_replace(seen(u64::MAX));
    let first = Big::new(2000).first;
    assert!(matches!(f.work(|| (first, false)).await, Worked::Gone));
    assert!(all.lock().unwrap().get(9).unwrap().unread);
    assert!(matches!(asked.try_recv(), Ok(Ask::Stop(9))));
}

/// The student takes an app's sight away while it is being asked something:
/// the asker hears nothing more, and the app nothing new.
#[test]
fn a_ring_that_isnt_read_any_more_answers_and_takes_no_invoke() {
    let (s, rx) = source();
    let mut s = with_tree(s);
    let inv = |id| pb::Invoke {
        request_id: id,
        action: 1,
        ..Default::default()
    };
    let mut asked = s.send_invoke(inv(1)).unwrap();
    s.stop_reading();
    assert!(s.mirror.is_empty() && s.unread);
    assert!(matches!(
        asked.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
    assert!(matches!(s.send_invoke(inv(2)), Err(InvokeError::Gone)));
    assert!(!s.awaits(1) && !s.awaits(2));
    drop(rx);
}

/// Where one of the shell's surfaces is changes with the tree of the same
/// picture: never before it, and never after.
#[tokio::test]
async fn a_shell_surfaces_place_goes_with_its_picture() {
    let l = limits();
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let at = |y| {
        Some(RectI {
            x: 0,
            y,
            w: 800,
            h: 60,
        })
    };
    let (tx, _invokes) = mpsc::channel(8);
    let s = NativeSource::shell("dock".into(), at(0).unwrap(), 3, tx);
    assert!(s.window_id.is_none());
    all.lock().unwrap().add_ring(1, s, &l).unwrap();
    let (shown, now) = watch::channel(Shown {
        seq: 0,
        place: at(0),
    });
    let (asks, _asked) = mpsc::unbounded_channel();
    let mut f = Feed::new(1, "shell.dock".into(), all.clone(), turns, now, asks, l);
    let place = || all.lock().unwrap().get(1).unwrap().place;
    let mut p = Provider::new(&["Files"]);
    let first = p.snapshot();
    shown.send_replace(Shown {
        seq: p.seq,
        place: at(0),
    });
    f.work(|| (first, false)).await;
    assert_eq!(place(), at(0));

    // The dock moves, and its next frame's tree is still in the ring.
    let next = p.change(&["Files", "Notes"]);
    shown.send_replace(Shown {
        seq: p.seq,
        place: at(700),
    });
    f.work(|| (Vec::new(), false)).await;
    assert_eq!(place(), at(0), "the old tree is at the old place");
    f.work(|| (vec![next], false)).await;
    assert_eq!(seq_of(&all, 1), p.seq);
    assert_eq!(place(), at(700), "the new one at the new place");

    // A move with no change in the tree counts at once, and one for a
    // stream that has no tree to go with it too.
    shown.send_replace(Shown {
        seq: p.seq,
        place: at(720),
    });
    f.work(|| (Vec::new(), false)).await;
    assert_eq!(place(), at(720));
    f.work(|| (Vec::new(), true)).await;
    shown.send_replace(Shown {
        seq: p.seq + 5,
        place: at(740),
    });
    f.work(|| (Vec::new(), false)).await;
    assert_eq!(place(), at(740));
}

// ---- what time changes, whoever has the turn --------------------------------

/// A snapshot that stopped half way, for a stream that gave it up: its parts
/// can't become a tree any more, so nothing of them is kept.
#[test]
fn a_snapshot_given_up_takes_no_memory() {
    let now = Instant::now();
    let l = limits();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    p.tree = tree(&(0..9000).map(|i| format!("row {i}")).collect::<Vec<_>>());
    let mut parts = p.snapshot();
    assert!(parts.len() > 1, "more than one part");
    parts.pop();
    for f in parts {
        st.frame(&mut s, f, now);
    }
    let held = s.mirror.memory();
    st.tick(&mut s, now + l.stale_after);
    assert!(s.mirror.is_empty());
    let left = s.mirror.memory();
    assert!(left <= Mirror::new().memory(), "{left} of {held} is kept");
}

/// Waits (a second at most) until `yes`, letting everything else run.
async fn soon(mut yes: impl FnMut() -> bool) -> bool {
    for _ in 0..200 {
        if yes() {
            return true;
        }
        tokio::time::sleep(5 * MS).await;
    }
    false
}

/// Reading takes long enough for the turn to be over after it, and then
/// the rest is longer than any of these tests.
fn long_rests() -> RingLimits {
    RingLimits {
        turn_time: 20 * MS,
        turn_rest: 1000,
        ..no_share()
    }
}

fn slowly(frames: Vec<Vec<u8>>) -> impl FnOnce() -> (Vec<Vec<u8>>, bool) {
    move || {
        std::thread::sleep(25 * MS);
        (frames, false)
    }
}

#[tokio::test]
async fn a_stale_tree_goes_while_its_ring_waits_for_a_turn() {
    let l = RingLimits {
        stale_after: 100 * MS,
        ..long_rests()
    };
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let (mut a, shown, _asked_a) = ring_feed(&all, 1, NOTES, &turns, &l);
    let first = Provider::new(&["Save"]).snapshot();
    shown.send_replace(seen(1));
    assert!(matches!(a.work(|| (first, false)).await, Worked::Done));
    assert!(matches!(a.work(|| (Vec::new(), true)).await, Worked::Done));
    let empty = || {
        let all = all.lock().unwrap();
        all.get(1).unwrap().mirror.is_empty()
    };
    assert!(!empty(), "the last good tree, for now");

    // Another ring has the turn, and rests.
    let (mut b, _shown_b, _asked_b) = ring_feed(&all, 2, "org.example.Other", &turns, &l);
    let (read, mut was_read) = tokio::sync::oneshot::channel();
    let other = tokio::spawn(async move {
        b.work(|| {
            let _ = read.send(());
            slowly(Vec::new())()
        })
        .await
    });
    assert!(soon(|| was_read.try_recv().is_ok()).await);
    let mine = tokio::spawn(async move { a.work(|| (Vec::new(), false)).await });
    assert!(soon(empty).await, "it stays while its ring is in line");
    assert!(!other.is_finished() && !mine.is_finished());
    other.abort();
    mine.abort();
}

#[tokio::test]
async fn a_stale_tree_goes_while_its_ring_is_worked_through() {
    let l = RingLimits {
        stale_after: 10 * MS,
        turn_time: Duration::from_secs(3600),
        ..no_share()
    };
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let (mut f, shown, _asked) = ring_feed(&all, 1, NOTES, &turns, &l);
    let mut p = Provider::new(&["Save"]);
    let first = p.snapshot();
    shown.send_replace(seen(u64::MAX));
    assert!(matches!(f.work(|| (first, false)).await, Worked::Done));
    let late = p.change(&["Open"]);
    let read = || {
        let (frames, _) = slowly(vec![late])();
        (frames, true)
    };
    assert!(matches!(f.work(read).await, Worked::Done));
    // `resync` counts from the start of the read, 25 ms ago.
    let all = all.lock().unwrap();
    assert!(all.get(1).unwrap().mirror.is_empty());
}

/// What was read counts before the rest that may come right after it.
#[tokio::test]
async fn what_was_read_counts_at_once() {
    let l = RingLimits {
        app_bytes: 300_000,
        ..long_rests()
    };
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let (mut f, _shown, mut asked) = ring_feed(&all, 9, NOTES, &turns, &l);
    let frames = vec![vec![0; 200_000]; 2];
    let work = tokio::spawn(async move { f.work(slowly(frames)).await });
    let stopped = soon(|| matches!(asked.try_recv(), Ok(Ask::Stop(9)))).await;
    assert!(stopped, "it is let hold too much for the length of a rest");
    assert!(all.lock().unwrap().get(9).unwrap().unread);
    work.abort();
}

/// The app did what it was asked and said so, in the very read that used up
/// its share: whoever asked hears it, whatever else of it is dropped.
#[tokio::test]
async fn an_answer_is_heard_from_an_app_over_its_share() {
    let l = RingLimits {
        app_burst: 5 * MS,
        app_share: 1_000_000,
        ..limits()
    };
    let all = shared();
    let turns = Arc::new(Turns::new(l.clone()));
    let (mut f, _shown, _asked) = ring_feed(&all, 1, NOTES, &turns, &l);
    let mut heard = {
        let mut all = all.lock().unwrap();
        let s = all.get_mut(1).unwrap();
        let inv = pb::Invoke {
            request_id: 5,
            action: 1,
            ..Default::default()
        };
        s.send_invoke(inv).unwrap()
    };
    let mut p = Provider::new(&["Save"]);
    let mut frames = p.snapshot();
    frames.push(p.frame(Body::InvokeResult(pb::InvokeResult {
        request_id: 5,
        ..Default::default()
    })));
    let worked = f.work(slowly(frames)).await;
    assert!(matches!(worked, Worked::RestUntil(_)));
    assert_eq!(heard.try_recv().map(|r| r.request_id), Ok(5));
}

#[test]
fn a_window_two_rings_claim_is_the_bridges() {
    let mut all = Sources::default();
    for tag in [1, 2] {
        assert!(all.add_ring(tag, with_tree(source().0), &limits()).is_ok());
    }
    let windows = [window(7, 50, NOTES, "Notes")];
    assert!(window_sources(&all, &windows).is_empty());
}

#[test]
fn a_shell_source_is_keyed_by_its_surface_and_has_no_window() {
    let (tx, _rx) = mpsc::channel(1);
    let place = RectI {
        x: 0,
        y: 0,
        w: 800,
        h: 60,
    };
    let dock = with_tree(NativeSource::shell("dock".into(), place, 3, tx));
    let mut all = Sources::default();
    all.add_ring(1, dock, &limits()).unwrap();
    assert_eq!(shell_sources(&all), [("shell.dock".to_owned(), 1)]);
    assert!(window_sources(&all, &[window(0, 50, "", "Dock")]).is_empty());
}

#[test]
fn the_same_is_logged_once_a_minute() {
    let gate = LogGate::default();
    let t = std::time::Instant::now();
    let py = std::path::Path::new("/usr/bin/python3");
    assert!(gate.allow(py, t));
    assert!(!gate.allow(py, t + Duration::from_secs(5)));
    assert!(gate.allow(
        std::path::Path::new("/tmp/other"),
        t + Duration::from_secs(5)
    ));
    assert!(!gate.allow(py, t + LOG_EVERY - Duration::from_millis(1)));
    assert!(gate.allow(py, t + LOG_EVERY));
}

/// An invoke asked of one observation never reaches the next (Task 26, fix
/// round 2): one still on its way to the compositor when the source is
/// observed again is answered "gone" (it never ran); one already passed on
/// may have run, so its asker hears nothing more and says so.
#[tokio::test]
async fn an_invoke_asked_before_a_reobserve_never_reaches_the_new_one() {
    let (tx, mut out) = mpsc::channel(4);
    let mut s = with_tree(NativeSource::window(7, NOTES.into(), 7, tx));
    let inv = |id| pb::Invoke {
        request_id: id,
        node: Some(2),
        action: 1,
        ..Default::default()
    };
    // 5 reaches the compositor before the re-observe.
    let mut passed = s.send_invoke(inv(5)).unwrap();
    assert_eq!(out.recv().await.unwrap().request_id, 5);
    assert!(s.pass(5));
    // 6 is still in the queue when the source is observed again.
    let mut queued = s.send_invoke(inv(6)).unwrap();
    assert_eq!(out.recv().await.unwrap().request_id, 6);
    s.reobserve();
    assert!(!s.pass(6), "it never reaches the new observation");
    let r = queued.try_recv().expect("answered at once");
    assert_eq!(r.status, pb::InvokeStatus::Refused as i32);
    assert_eq!(s.take_refusal(6), Some(Refusal::Gone));
    assert!(matches!(
        passed.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
    assert!(s.pending.is_empty());

    // The same when the tree is taken again by a snapshot of the app's own
    // (an overflow, or the first of a new observation): a new serial.
    let mut late = s.send_invoke(inv(7)).unwrap();
    assert_eq!(out.recv().await.unwrap().request_id, 7);
    for f in Provider::new(&["Delete"]).snapshot() {
        s.take(&frame_of(&f).unwrap());
    }
    assert!(!s.pass(7));
    assert_eq!(
        late.try_recv().unwrap().status,
        pb::InvokeStatus::Refused as i32
    );
    assert_eq!(s.take_refusal(7), Some(Refusal::Gone));
}

#[tokio::test]
async fn invoke_result_resolves_pending() {
    let (tx, mut out) = mpsc::channel(4);
    let mut s = with_tree(NativeSource::window(7, NOTES.into(), 7, tx));
    let inv = |id| pb::Invoke {
        request_id: id,
        action: 1,
        ..Default::default()
    };
    let mut r7 = s.send_invoke(inv(7)).unwrap();
    let mut r8 = s.send_invoke(inv(8)).unwrap();
    assert_eq!(out.recv().await.unwrap().request_id, 7);
    assert_eq!(out.recv().await.unwrap().request_id, 8);
    // An id that is waiting is never sent again.
    assert_eq!(s.send_invoke(inv(7)).unwrap_err(), InvokeError::Again);

    let result = |seq, id| {
        encode_frame(
            seq,
            seq - 1,
            &Body::InvokeResult(pb::InvokeResult {
                request_id: id,
                status: pb::InvokeStatus::Done as i32,
                result_seq: 1,
                ..Default::default()
            }),
        )
    };
    let seq = s.mirror.seq();
    assert!(matches!(
        s.take(&frame_of(&result(seq + 1, 7)).unwrap()),
        Taken::Applied(_)
    ));
    assert_eq!(r7.try_recv().unwrap().request_id, 7);
    assert!(
        matches!(
            r8.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ),
        "8 is still waiting"
    );
    // A second answer for 7, and one for an id never sent, change nothing.
    s.take(&frame_of(&result(seq + 2, 7)).unwrap());
    s.take(&frame_of(&result(seq + 3, 99)).unwrap());
    assert_eq!(s.pending.len(), 1);
    assert!(s.pending.contains_key(&8));
    assert!(matches!(
        r8.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));

    // When the source goes, what still waits ends unanswered.
    drop(s);
    assert!(matches!(
        r8.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}
