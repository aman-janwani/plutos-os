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

use std::time::{Duration, Instant};

use pap::interim::{
    InvokeError, MAX_RING_INVOKE, NativeSource, Refusal, Sources, SurfaceName, window_sources,
};
use pap::scene::{SceneStream, Unanswered};
use pap_schema::{Body, StringTable, encode_frame, encode_parts, pb};
use pap_tree::{Mirror, Node, NodeValue, Role, diff};
use pikko::config::RingLimits;
use pikko::windows::CompWindow;
use pikko_agent::computer::Rect;
use tokio::sync::mpsc;

const NOTES: &str = "org.pikkoos.Notes";

fn source() -> (NativeSource, mpsc::Receiver<pb::Invoke>) {
    let (tx, rx) = mpsc::channel(8);
    (NativeSource::from_ring(7, NOTES.into(), 0b11111, tx), rx)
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
    st.committed(&mut s, p.seq, now);
    assert_eq!(s.mirror.seq(), p.seq);
    (st, s, p)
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
    st.committed(&mut s, at_a, now);
    assert_eq!(names(&s), ["Save", "Open"], "only what was drawn");
    st.committed(&mut s, p.seq, now);
    assert_eq!(names(&s), ["Save", "Open", "Close"]);
    assert_eq!(st.waiting(), 0);
    // A commit that came first: the frame applies as it arrives.
    st.committed(&mut s, p.seq + 1, now);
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
    st.committed(&mut s, p.seq, now);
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
    st.committed(&mut s, p.seq, now);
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
        st.committed(&mut s, p.seq, now);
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
        st.committed(&mut s, p.seq, now);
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
    st.committed(&mut s, p.seq, now);
    st.frame(&mut s, next, now);
    assert_eq!(names(&s), ["Save"]);
    assert!(st.ask(now));
    st.frame(&mut s, after, now);
    assert_eq!(names(&s), ["Save"], "only a snapshot applies now");
    for f in p.snapshot() {
        st.frame(&mut s, f, now);
    }
    st.committed(&mut s, p.seq, now);
    assert_eq!(names(&s), ["Nothing"]);
}

#[test]
fn the_ring_resync_flag_waits_for_the_apps_own_snapshot_first() {
    let now = Instant::now();
    let l = limits();
    let (mut st, mut s, mut p) = started(&["Save"], now);
    st.committed(&mut s, 1000, now);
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
    let mut odd = p.frame(Body::Settle(pb::Settle { busy: false }));
    odd[6..8].copy_from_slice(&99u16.to_le_bytes());
    let next = p.change(&["Open"]);
    st.frame(&mut s, odd, now);
    st.frame(&mut s, next, now);
    st.committed(&mut s, p.seq, now);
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
        s.take(&pap::interim::frame_of(&f).unwrap());
    }
    s
}

#[test]
fn a_ring_is_matched_by_window_id_and_wins() {
    let windows = [
        window(7, 50, NOTES, "Notes"),
        window(8, 50, NOTES, "Homework"),
    ];
    let mut all = Sources::default();
    // By the compositor's id alone: not the pid, the xdg app id or a title.
    assert_eq!(all.add_ring(1, with_tree(source().0), &limits()), Ok(()));
    let ring = (pap::interim::RING_PID, 1);
    assert_eq!(window_sources(&all, &windows)[&7], ring);
    // The app's interim surface claims the same window: the ring wins.
    let (tx, _rx) = mpsc::channel(1);
    let old = with_tree(NativeSource::new(50, SurfaceName::App(NOTES.into()), tx));
    assert!(all.add(50, 1, old));
    let m = window_sources(&all, &windows[..1]);
    assert_eq!((m.len(), m[&7]), (1, ring));
    // A ring with no tree yet claims nothing: the interim tree is used.
    all.get_mut(ring.0, ring.1).unwrap().mirror = Mirror::new();
    assert_eq!(window_sources(&all, &windows[..1])[&7], (50, 1));
    // Its window isn't listed (minimised, another workspace): no match.
    all.remove(50, 1);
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
        NativeSource::from_ring(9, "org.example.Other".into(), 1, tx)
    };
    let mut all = Sources::default();
    assert!(all.add_ring(1, source().0, &l).is_ok());
    assert!(all.add_ring(2, source().0, &l).is_ok());
    assert!(all.add_ring(3, source().0, &l).is_err(), "its share");
    assert!(all.add_ring(4, other(), &l).is_ok());
    assert!(all.add_ring(5, other(), &l).is_err(), "full");
    let (tx, _rx) = mpsc::channel(1);
    assert!(
        all.add(
            50,
            1,
            NativeSource::new(50, SurfaceName::App(NOTES.into()), tx)
        ),
        "the interim carrier's places aren't the rings'"
    );
    // One that isn't read is still known: its window's rights count.
    assert_eq!(all.rings().count(), 5);
    assert_eq!(all.rings().filter(|r| r.unread).count(), 2);
    all.remove(pap::interim::RING_PID, 1);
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
