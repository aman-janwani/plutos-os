//! The pause latch (Task 22, R6): when a person uses a real key, button or
//! the pointer while Pikko is working, Pikko pauses itself at once.
//!
//! `PauseLatch` is the pure part: it knows the last bar state the helper
//! sent, and what a `hardware_input` event does in each. `Activity` (Linux)
//! watches `pikko_input_activity_v1` on its own thread and feeds it.
//!
//! The helper never swallows the event: it only listens (the protocol reports
//! and consumes nothing), so the first Esc of an Esc-Esc reaches the focused
//! app and the second reaches the bar, which holds the keyboard while paused.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use pikko_agent::computer::{BarState, HelperEvent};

use super::breakflag::BreakFlag;
use super::elements::ShellGuard;
use super::shellbus::PAUSED_BY_INPUT;
use crate::logic::EventQueue;

/// The bar state the helper last sent, reduced to what the latch needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// Hidden, or nothing sent yet.
    Hidden,
    Looking,
    /// Working, Paused or NeedsYou: a session is on the screen.
    Session,
}

#[derive(Default)]
struct Inner {
    shown: Option<Shown>,
    latched: bool,
    /// When the last hardware event arrived (or was seeded from `get_last`).
    last_hw: Option<Instant>,
    /// The recent ones, oldest first (at most [`KEEP_HEARD`]), for a wait
    /// that asks about the span around a press (Task 29), and for `since`.
    heard: VecDeque<Heard>,
    /// A wait for the student's own press is under way ([`PauseLatch::expect_press`]).
    expect: Option<Expect>,
    /// Whether the activity feed is connected. Until it is, nothing is known.
    watching: bool,
    /// This session is a lesson (ADR-0040): every input is the person's
    /// work, expected, never latched or counted.
    lesson: bool,
    queue: EventQueue,
}

/// The wall clock in ms, for the rig's trace lines (test-hooks builds).
pub fn wall_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// How many hardware events the latch remembers the times of. The
/// compositor folds events into at most one per 10 ms, so this covers about
/// 5 s of steady input, more than a wait looks back (twice
/// `WaitLimits::press_input_within`).
const KEEP_HEARD: usize = 512;

/// `hardware_input`'s kind for a key (`pikko-input-activity-v1.xml`).
pub const KIND_KEY: u32 = 1;
/// A kind the latch can't tell (the compositor's `last`, a test's input).
pub const KIND_UNKNOWN: u32 = 0;

/// One hardware event, when the helper heard it.
#[derive(Debug, Clone, Copy)]
struct Heard {
    t: Instant,
    /// A key into the window of the press a wait expects: neither latched
    /// nor counted by `since` while it stands as that press's.
    expected: bool,
}

/// A wait for the student's press, as the latch knows it.
#[derive(Debug, Clone, Copy, Default)]
struct Expect {
    /// Keys go to the window of the node to press (it has the focus).
    keys: bool,
}

pub struct PauseLatch {
    inner: Mutex<Inner>,
    breaks: BreakFlag,
    /// Event received to `Bar` returned, in ms; `u64::MAX` before the first.
    latency_ms: AtomicU64,
}

impl PauseLatch {
    pub fn new(breaks: BreakFlag) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            breaks,
            latency_ms: AtomicU64::new(u64::MAX),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The activity feed is connected (or lost).
    pub fn set_watching(&self, on: bool) {
        self.lock().watching = on;
    }

    /// A lesson begins (or a session that isn't one, or the session ends):
    /// while it is on, the person's clicks and typing are expected, so
    /// none of them latches, queues a Pause or counts for `since`. The bar's
    /// own Pause and Stop work as ever. Nothing the assistant does is
    /// excused by it: in a lesson the helper refuses all of its input.
    pub fn set_lesson(&self, on: bool) {
        self.lock().lesson = on;
    }

    /// Whether this session is a lesson.
    pub fn lesson(&self) -> bool {
        self.lock().lesson
    }

    /// The compositor's `last` answer: how long ago the last hardware input was.
    pub fn seed_last(&self, now: Instant, age: Option<std::time::Duration>) {
        if let Some(t) = age.and_then(|a| now.checked_sub(a)) {
            let mut i = self.lock();
            if i.last_hw.is_none_or(|l| l < t) {
                i.last_hw = Some(t);
            }
            i.hear(t, false);
        }
    }

    /// Was there hardware input after `t`? None when the feed isn't connected.
    pub fn since(&self, t: Instant) -> Option<bool> {
        let i = self.lock();
        if !i.watching {
            return None;
        }
        // A key that stands as the press a wait asked for isn't counted.
        Some(i.heard.iter().any(|h| h.t > t && !h.expected))
    }

    /// Was there hardware input from `from` to `to` (both included)? None
    /// when the feed isn't connected. Times are when the helper heard it.
    pub fn input_between(&self, from: Instant, to: Instant) -> Option<bool> {
        let i = self.lock();
        if !i.watching {
            return None;
        }
        Some(i.heard.iter().any(|h| h.t >= from && h.t <= to))
    }

    /// A wait for the student's own press begins (Task 29, fix round 1).
    /// Only a key into the window of the node to press is expected, and
    /// only while [`PauseLatch::keys_expected`] says keys go there: the
    /// input monitor can't tell where pointer input goes, so any pointer
    /// input, and any key while another window has the focus, latches as
    /// ever. [`PauseLatch::press_over`] ends it.
    pub fn expect_press(&self) {
        self.lock().expect = Some(Expect::default());
    }

    /// Whether keys go to the window of the node to press now.
    pub fn keys_expected(&self, on: bool) {
        if let Some(e) = self.lock().expect.as_mut() {
            e.keys = on;
        }
    }

    /// The wait for a press is over. The keys expected meanwhile stand as
    /// the press only within `within` of a press the wait believed (at
    /// `press`); every other one counts again for `since`, so the session
    /// pauses for it.
    pub fn press_over(&self, press: Option<Instant>, within: std::time::Duration) {
        let mut i = self.lock();
        i.expect = None;
        if i.lesson {
            return; // in a lesson all of it was theirs, and stays so
        }
        for h in i.heard.iter_mut().filter(|h| h.expected) {
            let near = press.is_some_and(|p| {
                h.t <= p + within && p.checked_sub(within).is_none_or(|from| h.t >= from)
            });
            h.expected = near;
        }
    }

    pub fn latched(&self) -> bool {
        self.lock().latched
    }

    /// The helper's own queued events (a `Pause` from the latch), taken once.
    pub fn take_events(&self) -> Vec<HelperEvent> {
        self.lock().queue.drain()
    }

    /// The last measured pause latency, if there has been one.
    pub fn pause_latency_ms(&self) -> Option<u64> {
        match self.latency_ms.load(Ordering::SeqCst) {
            u64::MAX => None,
            n => Some(n),
        }
    }

    /// Called with every bar state before it is sent. `Working` clears the
    /// latch; `Hidden` and `Looking` clear it and the queued `Pause` too.
    pub fn bar_sent(&self, state: &BarState) {
        let mut i = self.lock();
        match state {
            BarState::Working => {
                i.latched = false;
                i.shown = Some(Shown::Session);
            }
            BarState::Paused | BarState::NeedsYou(_) => i.shown = Some(Shown::Session),
            BarState::Hidden | BarState::Looking => {
                i.latched = false;
                let kept: Vec<HelperEvent> = i
                    .queue
                    .drain()
                    .into_iter()
                    .filter(|e| *e != HelperEvent::Pause)
                    .collect();
                for e in kept {
                    i.queue.push(e);
                }
                i.shown = Some(if *state == BarState::Looking {
                    Shown::Looking
                } else {
                    Shown::Hidden
                });
            }
        }
    }

    /// A hardware event arrived. Returns true when the shell must now be told
    /// `Bar(paused, ...)`: the latch is set, the running input loop stopped
    /// and a `Pause` queued, all before this returns. A burst latches once.
    pub fn note(&self, now: Instant) -> bool {
        self.note_kind(now, KIND_UNKNOWN)
    }

    /// [`PauseLatch::note`] for an event of `kind`: a key into the window of
    /// the press a wait expects is heard, and neither latches nor counts.
    pub fn note_kind(&self, now: Instant, kind: u32) -> bool {
        #[cfg(feature = "test-hooks")]
        eprintln!("wait-trace {}: input heard, kind {kind}", wall_ms());
        let mut i = self.lock();
        i.last_hw = Some(now);
        let expected = i.lesson || (kind == KIND_KEY && i.expect.is_some_and(|e| e.keys));
        i.hear(now, expected);
        if expected {
            return false; // the press a wait asked the student for, or a lesson's
        }
        if i.shown != Some(Shown::Session) || i.latched {
            return false; // a look only reads; hidden is nobody's session; already paused
        }
        i.latched = true;
        i.queue.push(HelperEvent::Pause);
        self.breaks.trip();
        true
    }

    /// Tells the shell, and keeps how long it took from `received`.
    pub async fn tell_shell(&self, received: Instant, shell: &dyn ShellGuard) {
        let _ = shell.bar_with_text(BarState::Paused, PAUSED_BY_INPUT).await;
        let ms = received.elapsed().as_millis() as u64;
        self.latency_ms.store(ms, Ordering::SeqCst);
        #[cfg(feature = "test-hooks")]
        eprintln!("pause_latency_ms={ms}");
    }

    /// `note` and, when it latched, `tell_shell`.
    pub async fn on_hardware_input(&self, received: Instant, shell: &dyn ShellGuard) {
        if self.note(received) {
            self.tell_shell(received, shell).await;
        }
    }
}

impl Inner {
    /// Keeps `t` among the recent input times, in order.
    fn hear(&mut self, t: Instant, expected: bool) {
        let at = self.heard.partition_point(|h| h.t <= t);
        self.heard.insert(at, Heard { t, expected });
        while self.heard.len() > KEEP_HEARD {
            self.heard.pop_front();
        }
    }
}

#[cfg(target_os = "linux")]
pub use watcher::Activity;

#[cfg(target_os = "linux")]
mod watcher {
    use std::io::{Read, Write};
    use std::os::fd::{AsFd, AsRawFd, RawFd};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use pikko_wl_protocols::input_activity::client::pikko_input_activity_manager_v1::{
        self, PikkoInputActivityManagerV1,
    };
    use pikko_wl_protocols::input_activity::client::pikko_input_activity_v1::{
        self, PikkoInputActivityV1,
    };
    use wayland_client::backend::WaylandError;
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry;
    use wayland_client::{Connection, Dispatch, QueueHandle};

    use super::PauseLatch;
    use crate::pikko::elements::ShellGuard;

    /// The watching thread's handle. Dropping it ends the thread.
    pub struct Activity {
        alive: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        /// A byte here wakes the thread out of its wait (to stop).
        wake: UnixStream,
    }

    impl Activity {
        /// Connects to the trusted display and starts the thread. `None` when
        /// the compositor has no such protocol or can't be reached: activity
        /// is then unknown, which counts as active.
        pub fn start(
            display: &Path,
            latch: Arc<PauseLatch>,
            shell: Arc<dyn ShellGuard>,
            rt: tokio::runtime::Handle,
        ) -> Option<Self> {
            let stream = UnixStream::connect(display).ok()?;
            let conn = Connection::from_socket(stream).ok()?;
            let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
            let qh = queue.handle();
            let manager: PikkoInputActivityManagerV1 = globals.bind(&qh, 1..=1, ()).ok()?;
            let activity = manager.get_activity(&qh, ());
            let mut state = State {
                latch: latch.clone(),
                shell,
                rt,
            };
            activity.get_last();
            queue.roundtrip(&mut state).ok()?;
            let (wake, mut woken) = UnixStream::pair().ok()?;
            let _ = woken.set_nonblocking(true);
            latch.set_watching(true);
            let alive = Arc::new(AtomicBool::new(true));
            let stop = Arc::new(AtomicBool::new(false));
            let (a2, s2) = (alive.clone(), stop.clone());
            let spawned = std::thread::Builder::new()
                .name("pikko-activity".into())
                .spawn(move || {
                    while !s2.load(Ordering::SeqCst) {
                        if pump(&conn, &mut queue, &mut state, woken.as_raw_fd()).is_err() {
                            break;
                        }
                        let mut buf = [0u8; 16];
                        while matches!(woken.read(&mut buf), Ok(n) if n > 0) {}
                    }
                    state.latch.set_watching(false);
                    a2.store(false, Ordering::SeqCst);
                });
            if spawned.is_err() {
                latch.set_watching(false);
                return None;
            }
            Some(Self { alive, stop, wake })
        }

        pub fn alive(&self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }
    }

    impl Drop for Activity {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wakes the thread, which then sees `stop`. A full buffer
            // already holds a byte.
            let _ = (&self.wake).write(&[1]);
        }
    }

    struct State {
        latch: Arc<PauseLatch>,
        shell: Arc<dyn ShellGuard>,
        rt: tokio::runtime::Handle,
    }

    /// Waits, with no timeout, until `fd` (the compositor's socket) or
    /// `wake` has something to read, and says which. An idle helper sleeps
    /// here until input comes or it is told to stop: no timer wakes it
    /// (it polled every 200 ms, 5 wakeups a second, in Task 8's bench).
    pub(crate) fn wait_readable(fd: RawFd, wake: RawFd) -> (bool, bool) {
        let mut fds = [
            libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready =
            |p: &libc::pollfd| p.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0;
        loop {
            // SAFETY: `fds` is a live array of two pollfd structs.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if n > 0 {
                return (ready(&fds[0]), ready(&fds[1]));
            }
            if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                // A poll that can't wait reads as both ready: the caller
                // reads, fails, and the thread ends.
                return (true, true);
            }
        }
    }

    /// Waits for events, or for `wake` (a drop), and handles them.
    fn pump(
        conn: &Connection,
        queue: &mut wayland_client::EventQueue<State>,
        state: &mut State,
        wake: RawFd,
    ) -> Result<(), String> {
        queue.dispatch_pending(state).map_err(|e| e.to_string())?;
        match conn.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.to_string()),
        }
        let Some(guard) = conn.prepare_read() else {
            return Ok(());
        };
        let (events, _) = wait_readable(guard.connection_fd().as_fd().as_raw_fd(), wake);
        if events {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.to_string()),
            }
        } else {
            drop(guard);
        }
        queue.dispatch_pending(state).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn join_ms(hi: u32, lo: u32) -> u64 {
        (u64::from(hi) << 32) | u64::from(lo)
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<PikkoInputActivityManagerV1, ()> for State {
        fn event(
            _: &mut Self,
            _: &PikkoInputActivityManagerV1,
            _: pikko_input_activity_manager_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<PikkoInputActivityV1, ()> for State {
        fn event(
            state: &mut Self,
            _: &PikkoInputActivityV1,
            event: pikko_input_activity_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                pikko_input_activity_v1::Event::Last {
                    time_hi,
                    time_lo,
                    now_hi,
                    now_lo,
                } => {
                    let (time, now) = (join_ms(time_hi, time_lo), join_ms(now_hi, now_lo));
                    if time != 0 && now >= time {
                        state
                            .latch
                            .seed_last(Instant::now(), Some(Duration::from_millis(now - time)));
                    }
                }
                pikko_input_activity_v1::Event::HardwareInput { kind, .. } => {
                    let received = Instant::now();
                    // The latch is set and the running action stopped here, on
                    // this thread; only the call to the shell is async.
                    if state.latch.note_kind(received, kind) {
                        let (latch, shell) = (state.latch.clone(), state.shell.clone());
                        state
                            .rt
                            .spawn(async move { latch.tell_shell(received, &*shell).await });
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::pikko::elements::FakeGuard;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn latch() -> (PauseLatch, BreakFlag) {
        let flag = BreakFlag::new();
        let l = PauseLatch::new(flag.clone());
        l.set_watching(true);
        (l, flag)
    }

    fn hw(l: &PauseLatch, g: &FakeGuard) {
        rt().block_on(l.on_hardware_input(Instant::now(), g));
    }

    /// ADR-0040: in a lesson the person's clicks and typing are expected
    /// all session: none latches, queues a Pause or counts for `since`,
    /// and a press wait's end gives none of them back. Outside a lesson,
    /// input pauses as ever.
    #[test]
    fn a_lesson_expects_the_persons_input_all_session() {
        let ms = Duration::from_millis;
        let (l, flag) = latch();
        l.bar_sent(&BarState::Working);
        assert!(!l.lesson());
        l.set_lesson(true);
        assert!(l.lesson());
        let t0 = Instant::now();
        assert!(
            !l.note_kind(t0 + ms(10), KIND_UNKNOWN),
            "a click doesn't pause"
        );
        assert!(!l.note_kind(t0 + ms(20), KIND_KEY), "nor typing");
        assert!(!l.latched());
        assert!(!flag.is_tripped());
        assert!(l.take_events().is_empty());
        assert_eq!(l.since(t0), Some(false));
        // It is still heard, so a press is believed.
        assert_eq!(l.input_between(t0, t0 + ms(30)), Some(true));
        // A wait for a press, and its end: still theirs.
        l.expect_press();
        l.note_kind(t0 + ms(40), KIND_UNKNOWN);
        l.press_over(None, ms(1000));
        assert_eq!(l.since(t0), Some(false));
        // The lesson is over: input pauses again.
        l.set_lesson(false);
        assert!(l.note_kind(t0 + ms(50), KIND_UNKNOWN));
        assert_eq!(l.take_events(), vec![HelperEvent::Pause]);
    }

    /// The watcher waits with no timer (Task 8: an idle helper woke 5 times
    /// a second, a 200 ms poll): nothing to read, nothing wakes it; a byte
    /// on the wake socket (a drop) does.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_watcher_waits_with_no_timer() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;
        let (_display, theirs) = UnixStream::pair().unwrap();
        let (mut wake, woken) = UnixStream::pair().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            let got = super::watcher::wait_readable(theirs.as_raw_fd(), woken.as_raw_fd());
            let _ = tx.send(got);
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(700)).is_err(),
            "it woke with nothing to read"
        );
        wake.write_all(&[1]).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            (false, true)
        );
        t.join().unwrap();
    }

    #[test]
    fn hardware_input_latches_and_queues_pause() {
        let (l, _) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Working);
        hw(&l, &g);
        assert!(l.latched());
        assert_eq!(l.take_events(), vec![HelperEvent::Pause]);
        assert_eq!(g.bars(), vec![BarState::Paused], "the shell is told once");
        assert!(l.pause_latency_ms().is_some());
    }

    #[test]
    fn it_latches_in_paused_and_needs_you_too() {
        for s in [BarState::Paused, BarState::NeedsYou("Pick".into())] {
            let (l, _) = latch();
            let g = FakeGuard::default();
            l.bar_sent(&s);
            hw(&l, &g);
            assert!(l.latched(), "{s:?}");
            assert_eq!(l.take_events(), vec![HelperEvent::Pause]);
        }
    }

    #[test]
    fn hardware_input_while_looking_is_ignored() {
        let (l, flag) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Looking);
        hw(&l, &g);
        assert!(!l.latched() && !flag.is_tripped());
        assert!(l.take_events().is_empty());
        assert!(g.bars().is_empty());
    }

    #[test]
    fn hardware_input_while_hidden_is_ignored() {
        let (l, flag) = latch();
        let g = FakeGuard::default();
        hw(&l, &g); // nothing sent yet counts as hidden
        l.bar_sent(&BarState::Hidden);
        hw(&l, &g);
        assert!(!l.latched() && !flag.is_tripped());
        assert!(l.take_events().is_empty());
        assert!(g.bars().is_empty());
    }

    #[test]
    fn latch_clears_on_bar_working() {
        let (l, _) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Working);
        hw(&l, &g);
        assert!(l.latched());
        l.bar_sent(&BarState::Working);
        assert!(!l.latched());
        hw(&l, &g);
        assert!(l.latched(), "and it can latch again");
    }

    #[test]
    fn latch_and_queued_pause_clear_on_hidden_and_on_looking() {
        for clear in [BarState::Hidden, BarState::Looking] {
            let (l, _) = latch();
            let g = FakeGuard::default();
            l.bar_sent(&BarState::Working);
            hw(&l, &g);
            assert!(l.latched());
            l.bar_sent(&clear);
            assert!(!l.latched(), "{clear:?}");
            assert!(
                l.take_events().is_empty(),
                "{clear:?}: the queued Pause is gone"
            );
        }
    }

    #[test]
    fn clearing_the_queued_pause_keeps_a_queued_stop() {
        let (l, _) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Working);
        hw(&l, &g);
        l.lock().queue.push(HelperEvent::Stop);
        l.bar_sent(&BarState::Hidden);
        assert_eq!(l.take_events(), vec![HelperEvent::Stop]);
    }

    #[test]
    fn a_burst_of_events_queues_one_pause() {
        let (l, _) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Working);
        for _ in 0..5 {
            hw(&l, &g);
        }
        assert_eq!(l.take_events(), vec![HelperEvent::Pause]);
        assert_eq!(
            g.bars(),
            vec![BarState::Paused],
            "one Bar call for the burst"
        );
    }

    #[test]
    fn the_first_event_is_not_swallowed() {
        // The latch only listens: a hardware event costs exactly one Bar call
        // and nothing else on the guard (no grab, no open, no events taken).
        let (l, _) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Working);
        hw(&l, &g);
        assert_eq!(g.bars(), vec![BarState::Paused]);
        assert!(g.opened().is_empty());
    }

    #[test]
    fn unknown_activity_counts_as_active() {
        let l = PauseLatch::new(BreakFlag::new()); // never connected
        assert_eq!(l.since(Instant::now()), None);
        l.set_watching(true);
        l.set_watching(false);
        assert_eq!(
            l.since(Instant::now()),
            None,
            "a lost feed is unknown again"
        );
    }

    #[test]
    fn user_active_since_true_when_event_after_t_false_when_before() {
        let (l, _) = latch();
        let t0 = Instant::now();
        assert_eq!(l.since(t0), Some(false), "no input yet");
        std::thread::sleep(Duration::from_millis(5));
        let t1 = Instant::now();
        std::thread::sleep(Duration::from_millis(5));
        l.note(Instant::now());
        assert_eq!(l.since(t0), Some(true), "an event after t0");
        assert_eq!(l.since(t1), Some(true));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(
            l.since(Instant::now()),
            Some(false),
            "the event was before this t"
        );
    }

    #[test]
    fn the_compositors_last_answer_seeds_the_last_time() {
        let (l, _) = latch();
        let now = Instant::now();
        l.seed_last(now, Some(Duration::from_millis(50)));
        assert_eq!(l.since(now - Duration::from_millis(100)), Some(true));
        assert_eq!(l.since(now), Some(false));
        l.seed_last(now, None); // never: nothing changes
        assert_eq!(l.since(now - Duration::from_millis(100)), Some(true));
    }

    #[test]
    fn latch_trips_the_break_flag() {
        let (l, flag) = latch();
        let g = FakeGuard::default();
        l.bar_sent(&BarState::Working);
        assert!(!flag.is_tripped());
        hw(&l, &g);
        assert!(flag.is_tripped());
    }

    /// Task 29: a wait asks about input in one span (around a press), not
    /// up to now.
    #[test]
    fn input_between_counts_only_its_span() {
        let (l, _) = latch();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        l.note(t0 + ms(10));
        l.note(t0 + ms(500));
        assert_eq!(l.input_between(t0, t0 + ms(5)), Some(false));
        assert_eq!(l.input_between(t0, t0 + ms(10)), Some(true));
        assert_eq!(l.input_between(t0 + ms(20), t0 + ms(400)), Some(false));
        assert_eq!(l.input_between(t0 + ms(20), t0 + ms(600)), Some(true));
        // The compositor's answer counts as input heard then.
        let (l, _) = latch();
        l.seed_last(t0 + ms(100), Some(ms(50)));
        assert_eq!(l.input_between(t0 + ms(40), t0 + ms(60)), Some(true));
        assert_eq!(l.input_between(t0 + ms(60), t0 + ms(100)), Some(false));
        // Not watching: unknown.
        let l = PauseLatch::new(BreakFlag::new());
        assert_eq!(l.input_between(t0, t0 + ms(10)), None);
    }

    /// Task 29 fix round 1: during a wait for the student's press, only a
    /// key into the window of the node to press is expected. Pointer input
    /// (its window can't be told) and keys into another window pause as
    /// ever.
    #[test]
    fn only_a_key_into_the_targets_window_is_expected() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        for bar in [BarState::Working, BarState::NeedsYou("Press Save".into())] {
            let (l, flag) = latch();
            l.bar_sent(&bar);
            l.expect_press();
            l.keys_expected(true);
            assert!(!l.note_kind(t0 + ms(10), KIND_KEY), "{bar:?}");
            assert!(!l.latched() && !flag.is_tripped(), "{bar:?}");
            assert!(l.take_events().is_empty());
            assert_eq!(
                l.since(t0),
                Some(false),
                "the press's own key isn't counted"
            );
            assert_eq!(
                l.input_between(t0, t0 + ms(20)),
                Some(true),
                "but it is heard"
            );
            // The pointer: where it went can't be told.
            assert!(l.note_kind(t0 + ms(30), 3), "{bar:?}");
            assert!(l.latched());
            assert_eq!(l.take_events(), vec![HelperEvent::Pause]);
            assert_eq!(l.since(t0 + ms(20)), Some(true));
        }
        // A key while another window has the focus.
        let (l, _) = latch();
        l.bar_sent(&BarState::Working);
        l.expect_press();
        l.keys_expected(false);
        assert!(l.note_kind(t0, KIND_KEY));
        // No wait: a key pauses.
        let (l, _) = latch();
        l.bar_sent(&BarState::Working);
        assert!(l.note_kind(t0, KIND_KEY));
    }

    /// Keys expected during the wait stand as the press only near a press
    /// the wait believed; the rest count again, and with no press all do.
    #[test]
    fn press_over_counts_what_isnt_the_press() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let within = ms(1000);
        let keys = |at: &[u64]| {
            let (l, _) = latch();
            l.bar_sent(&BarState::Working);
            l.expect_press();
            l.keys_expected(true);
            for a in at {
                l.note_kind(t0 + ms(*a), KIND_KEY);
            }
            l
        };
        let l = keys(&[1900, 2100, 2300]);
        l.press_over(Some(t0 + ms(2000)), within);
        assert_eq!(l.since(t0), Some(false), "the press's key and its release");
        let l = keys(&[2100, 3500]);
        l.press_over(Some(t0 + ms(2000)), within);
        assert_eq!(l.since(t0), Some(true), "typing after the press");
        assert_eq!(l.since(t0 + ms(3000)), Some(true));
        let l = keys(&[100]);
        l.press_over(None, within);
        assert_eq!(l.since(t0), Some(true), "no press: every key counts");
        // After it, a key pauses.
        assert!(l.note_kind(t0 + ms(200), KIND_KEY));
    }
}
