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
    /// Whether the activity feed is connected. Until it is, nothing is known.
    watching: bool,
    queue: EventQueue,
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

    /// The compositor's `last` answer: how long ago the last hardware input was.
    pub fn seed_last(&self, now: Instant, age: Option<std::time::Duration>) {
        if let Some(t) = age.and_then(|a| now.checked_sub(a)) {
            let mut i = self.lock();
            if i.last_hw.is_none_or(|l| l < t) {
                i.last_hw = Some(t);
            }
        }
    }

    /// Was there hardware input after `t`? None when the feed isn't connected.
    pub fn since(&self, t: Instant) -> Option<bool> {
        let i = self.lock();
        if !i.watching {
            return None;
        }
        Some(i.last_hw.is_some_and(|l| l > t))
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
        let mut i = self.lock();
        i.last_hw = Some(now);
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
                pikko_input_activity_v1::Event::HardwareInput { .. } => {
                    let received = Instant::now();
                    // The latch is set and the running action stopped here, on
                    // this thread; only the call to the shell is async.
                    if state.latch.note(received) {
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
}
