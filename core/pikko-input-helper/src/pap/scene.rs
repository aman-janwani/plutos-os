//! One ring's stream, from the frames a drain gives to the helper's copy of
//! the app's tree (Task 22). Pure: the fds, the compositor and the clock are
//! `consumer`'s, so every platform tests it.
//!
//! - **The picture decides.** A frame waits until the compositor says its
//!   seq is on screen (`scene_committed`). Only a snapshot's parts but the
//!   last go to the copy as they come, because a snapshot may be bigger than
//!   the ring and the app waits for room: the copy holds them apart from the
//!   tree it shows until the last part, which waits like any frame. An
//!   invoke's result is heard at once; only its place in the chain waits.
//! - **Out of step** (the ring says a frame was dropped, a frame doesn't
//!   follow the one before, can't be read, or too much waits): what waits is
//!   dropped, and everything is skipped until a snapshot starts (a part with
//!   base 0). After a drop the app writes one by itself, so it is asked for
//!   only if none has come after a while; otherwise it is asked for at once.
//!   Asking again and again gets slower, up to a limit.
//! - The last good tree is kept meanwhile, but not for ever: after
//!   `stale_after` it goes, and the bridge reads the window. That counts
//!   until the new tree is on screen. A snapshot whose picture never comes
//!   (the window was minimised) waits on without the old tree, and is the
//!   tree when it does.
//! - A ring that takes more than its app's share of time (`pace`) is out of
//!   step too, and rests before it is read again, longer each time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use pap_schema::{Body, FrameKind, Header};
use pap_tree::Mirror;

use super::sources::{NativeSource, Taken, frame_of};
use crate::pikko::config::RingLimits;

/// See the module docs.
pub struct SceneStream {
    limits: RingLimits,
    /// The newest seq that is on screen.
    committed: u64,
    /// Frames whose picture isn't on screen yet, as they came.
    waiting: VecDeque<(u64, Vec<u8>)>,
    waiting_bytes: usize,
    /// Only a snapshot's first part is taken.
    skipping: bool,
    /// The last part of a snapshot hasn't come; when the newest one did.
    open: Option<Instant>,
    /// Since when the tree isn't known to be the app's.
    off_since: Option<Instant>,
    /// When to ask for a snapshot, if none starts.
    ask_due: Option<Instant>,
    asked: Option<Instant>,
    /// How often in a row asking brought no tree.
    asks: u32,
    /// It isn't read before this ([`Self::overworked`]).
    rest_until: Option<Instant>,
    /// How often in a row it had to rest.
    rests: u32,
}

impl SceneStream {
    /// A ring just opened and subscribed to: the app writes a snapshot.
    pub fn new(limits: RingLimits, now: Instant) -> SceneStream {
        let mut s = SceneStream {
            limits,
            committed: 0,
            waiting: VecDeque::new(),
            waiting_bytes: 0,
            skipping: true,
            open: None,
            off_since: None,
            ask_due: None,
            asked: None,
            asks: 0,
            rest_until: None,
            rests: 0,
        };
        s.resync(now);
        s
    }

    /// Frames waiting for their picture.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub fn waiting_bytes(&self) -> usize {
        self.waiting_bytes
    }

    /// The ring lost a frame. The app writes a snapshot next.
    pub fn resync(&mut self, now: Instant) {
        self.out_of_step(now, now + self.limits.own_snapshot_within);
    }

    /// One frame of a drain, in order.
    pub fn frame(&mut self, s: &mut NativeSource, f: Vec<u8>, now: Instant) {
        let Ok(h) = Header::decode(&f) else {
            return self.out_of_step(now, now);
        };
        hear(s, &f);
        if h.kind == FrameKind::Snapshot as u16 {
            return self.snapshot_part(s, h, f, now);
        }
        if self.skipping {
            return;
        }
        if self.open.is_some() {
            // Inside a snapshot (a long value's text): with its parts.
            self.open = Some(now);
            return self.apply(s, &f, now);
        }
        self.when_drawn(s, h.seq, f, now);
    }

    fn snapshot_part(&mut self, s: &mut NativeSource, h: Header, f: Vec<u8>, now: Instant) {
        if h.base_seq == 0 {
            // It replaces everything before it, drawn or not.
            self.drop_waiting();
            self.skipping = false;
            self.ask_due = None;
            self.off_since.get_or_insert(now);
            self.open = Some(now);
        } else if self.skipping {
            return;
        }
        let Some(Body::Snapshot(p)) = frame_of(&f).map(|f| f.body) else {
            return self.out_of_step(now, now);
        };
        if p.more {
            self.open = Some(now);
            self.apply(s, &f, now);
        } else {
            self.open = None;
            self.when_drawn(s, h.seq, f, now);
        }
    }

    /// The compositor shows the picture of `seq`: what waited for it can be
    /// applied ([`Self::apply_next`]).
    pub fn committed(&mut self, seq: u64) {
        self.committed = self.committed.max(seq);
    }

    /// Whether `s` has the tree of the newest picture, or no tree that will
    /// become it.
    pub fn caught_up(&self, s: &NativeSource) -> bool {
        self.skipping || s.mirror.seq() >= self.committed
    }

    /// Applies the oldest waiting frame if its picture is on screen; false
    /// when there is none. One at a time, so the caller can stop between.
    pub fn apply_next(&mut self, s: &mut NativeSource, now: Instant) -> bool {
        if self
            .waiting
            .front()
            .is_none_or(|(seq, _)| *seq > self.committed)
        {
            return false;
        }
        let Some((_, f)) = self.waiting.pop_front() else {
            return false;
        };
        self.waiting_bytes -= f.len();
        self.apply(s, &f, now);
        true
    }

    /// The ring took more than its app's share of time: what waits is
    /// dropped, and it isn't read before the time returned. Then it starts
    /// again at a whole snapshot.
    pub fn overworked(&mut self, now: Instant) -> Instant {
        // A good while without: it starts small again.
        if self
            .rest_until
            .is_some_and(|t| now >= t + self.limits.snapshot_at_most_every)
        {
            self.rests = 0;
        }
        let until = now + self.slower(self.rests);
        self.rests += 1;
        self.rest_until = Some(until);
        self.out_of_step(now, until);
        until
    }

    /// `snapshot_every`, doubled `times` times up to the slowest.
    fn slower(&self, times: u32) -> Duration {
        self.limits
            .snapshot_every
            .saturating_mul(1 << times.min(16))
            .min(self.limits.snapshot_at_most_every)
    }

    fn when_drawn(&mut self, s: &mut NativeSource, seq: u64, f: Vec<u8>, now: Instant) {
        if self.waiting.is_empty() && seq <= self.committed {
            return self.apply(s, &f, now);
        }
        if self.waiting.len() >= self.limits.waiting_frames
            || self.waiting_bytes + f.len() > self.limits.waiting_bytes
        {
            return self.out_of_step(now, now);
        }
        self.waiting_bytes += f.len();
        self.waiting.push_back((seq, f));
    }

    fn apply(&mut self, s: &mut NativeSource, f: &[u8], now: Instant) {
        let Some(frame) = frame_of(f) else {
            return self.out_of_step(now, now);
        };
        match s.take(&frame) {
            Taken::Applied(a) if a.complete => {
                self.off_since = None;
                self.asks = 0;
            }
            Taken::Applied(_) => {}
            Taken::OutOfStep(_) => self.out_of_step(now, now),
        }
    }

    fn drop_waiting(&mut self) {
        self.waiting.clear();
        self.waiting_bytes = 0;
    }

    fn out_of_step(&mut self, now: Instant, ask: Instant) {
        self.drop_waiting();
        self.open = None;
        self.skipping = true;
        self.off_since.get_or_insert(now);
        self.ask_due = Some(self.ask_due.map_or(ask, |d| d.min(ask)));
    }

    /// The time `ask` next says yes, if nothing comes.
    fn ask_at(&self) -> Option<Instant> {
        let due = self.ask_due.filter(|_| self.skipping)?;
        let due = self.rest_until.map_or(due, |t| due.max(t));
        let gap = self.slower(self.asks.saturating_sub(1));
        Some(self.asked.map_or(due, |a| due.max(a + gap)))
    }

    /// Whether to ask the app for a fresh snapshot now. A yes counts as
    /// asked.
    pub fn ask(&mut self, now: Instant) -> bool {
        if self.ask_at().is_none_or(|at| at > now) {
            return false;
        }
        self.asked = Some(now);
        self.asks += 1;
        true
    }

    /// What time alone changes: a snapshot whose parts stopped coming is
    /// given up, and a tree out of step for too long goes.
    pub fn tick(&mut self, s: &mut NativeSource, now: Instant) {
        if self
            .open
            .is_some_and(|t| now >= t + self.limits.stale_after)
        {
            self.out_of_step(now, now);
        }
        self.drop_stale(s, now);
    }

    /// The part of [`Self::tick`] that holds whatever of the ring hasn't been
    /// looked at yet: a tree out of step for too long goes.
    pub fn drop_stale(&mut self, s: &mut NativeSource, now: Instant) {
        if self.stale_at().is_none_or(|t| now < t) {
            return;
        }
        if self.skipping {
            // Nothing that came can become a tree any more.
            if s.mirror.memory() > 0 {
                s.mirror = Mirror::new();
            }
        } else if !s.mirror.is_empty() {
            s.mirror.forget_tree();
        }
    }

    /// When to call [`Self::drop_stale`] again.
    pub fn stale_after(&self, now: Instant) -> Option<Instant> {
        self.stale_at().filter(|t| *t > now)
    }

    fn stale_at(&self) -> Option<Instant> {
        self.off_since.map(|t| t + self.limits.stale_after)
    }

    /// When to call `tick` and `ask` again if nothing comes before.
    pub fn wake_at(&self, now: Instant) -> Option<Instant> {
        let given_up = self.open.map(|t| t + self.limits.stale_after);
        [self.ask_at(), given_up, self.stale_after(now)]
            .into_iter()
            .flatten()
            .min()
    }
}

/// Whoever waits for the invoke that `f` answers hears it; other frames are
/// left alone.
pub fn hear(s: &mut NativeSource, f: &[u8]) {
    if Header::decode(f).is_ok_and(|h| h.kind == FrameKind::InvokeResult as u16)
        && let Some(Body::InvokeResult(r)) = frame_of(f).map(|f| f.body)
    {
        s.answered(&r);
    }
}

/// One scene's invokes the compositor may still refuse, oldest first. It
/// refuses while it handles the request, so the refusal comes before the
/// answer to a `wl_display.sync` sent right after that invoke
/// (`t_pap_consumer.sh` shows it), and belongs to the oldest one whose sync
/// hasn't been answered.
#[derive(Debug, Default)]
pub struct Unanswered(VecDeque<u64>);

impl Unanswered {
    /// Invoke `id` was sent, and then a sync.
    pub fn sent(&mut self, id: u64) {
        self.0.push_back(id);
    }

    /// The sync after invoke `id` was answered: it wasn't refused.
    pub fn passed(&mut self, id: u64) {
        if let Some(at) = self.0.iter().position(|i| *i == id) {
            self.0.drain(..=at);
        }
    }

    /// The invoke a refusal is for.
    pub fn refused(&mut self) -> Option<u64> {
        self.0.pop_front()
    }
}
