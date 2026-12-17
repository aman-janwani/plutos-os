//! The runs the Mac app starts: each under an id the app chose, which a
//! `Cancel` on another connection can stop, and whose steps go to the
//! connection that asked, and nowhere else.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;
use uuid::Uuid;

use crate::ipc::{AppJob, AppProblem, AppReply, Where};
use crate::service::Service;
use crate::standing::{STOP, StopFlag};

/// Steps go out at most this often; the last one always goes.
const STEP_GAP: Duration = Duration::from_millis(100);
/// How many cancelled ids that hadn't started yet, and finished ids, are
/// remembered.
const REMEMBERED: usize = 16;

tokio::task_local! {
    /// The run this task is part of. A blocking thread doesn't have it:
    /// give that a clone of the [`RunHandle`].
    pub static APP_RUN: RunHandle;
}

/// What a job knows of its run: whether it was told to stop, and where its
/// steps go. Clones are the same run.
#[derive(Clone)]
pub struct RunHandle {
    pub id: Uuid,
    stop: Arc<Stopper>,
    steps: StepSender,
}

impl RunHandle {
    pub fn stopped(&self) -> bool {
        self.stop.flag.is_stopped()
    }

    /// Ready once the run is told to stop.
    pub async fn until_stopped(&self) {
        loop {
            let woken = self.stop.woken.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            if self.stopped() {
                return;
            }
            woken.await;
        }
    }

    /// Where the run is: `steps`, of which `now` is being worked on. Only
    /// the newest is kept until it can go, so calling this often is cheap.
    pub fn step(&self, steps: &[String], now: u32, place: Where) {
        self.steps.0.send_replace(Some(AppReply::Step {
            id: self.id,
            steps: steps.to_vec(),
            now,
            place,
        }));
    }
}

#[derive(Default)]
struct Stopper {
    /// Also what [`crate::standing::stop_requested`] reads inside the run.
    flag: Arc<StopFlag>,
    woken: Notify,
}

impl Stopper {
    fn stop(&self) {
        self.flag.stop();
        self.woken.notify_waiters();
    }
}

#[derive(Clone)]
struct StepSender(Arc<watch::Sender<Option<AppReply>>>);

/// The runs going on, and the ids remembered.
#[derive(Default)]
pub struct Runs {
    book: Arc<Mutex<Book>>,
}

#[derive(Default)]
struct Book {
    live: Vec<Live>,
    /// Cancels that came before their `Ask`.
    cancelled: VecDeque<Uuid>,
    ended: VecDeque<Uuid>,
}

struct Live {
    id: Uuid,
    changes: bool,
    stop: Arc<Stopper>,
}

fn remember(list: &mut VecDeque<Uuid>, id: Uuid) {
    if list.len() == REMEMBERED {
        list.pop_front();
    }
    list.push_back(id);
}

impl Runs {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts run `id`; `changes` when it may change files. Refused with
    /// `Busy` while `id` runs, or while another run that changes things
    /// does; questions run beside anything. An id that has finished is
    /// refused with `Other`: it is never run twice. A run whose cancel came
    /// first starts stopped.
    pub fn begin(&self, id: Uuid, changes: bool) -> Result<RunGuard, AppProblem> {
        let mut book = self.book();
        if book
            .live
            .iter()
            .any(|r| r.id == id || (changes && r.changes))
        {
            return Err(AppProblem::Busy);
        }
        if book.ended.contains(&id) {
            return Err(AppProblem::Other);
        }
        let stop = Arc::new(Stopper::default());
        if let Some(at) = book.cancelled.iter().position(|c| *c == id) {
            book.cancelled.remove(at);
            stop.stop();
        }
        book.live.push(Live {
            id,
            changes,
            stop: stop.clone(),
        });
        let (tx, rx) = watch::channel(None);
        Ok(RunGuard {
            book: self.book.clone(),
            handle: RunHandle {
                id,
                stop,
                steps: StepSender(Arc::new(tx)),
            },
            steps: rx,
        })
    }

    /// Tells run `id` to stop; false when it isn't running. An id never
    /// seen is remembered, in case its `Ask` is still on its way.
    pub fn cancel(&self, id: Uuid) -> bool {
        let mut book = self.book();
        if let Some(run) = book.live.iter().find(|r| r.id == id) {
            run.stop.stop();
            return true;
        }
        if !book.ended.contains(&id) && !book.cancelled.contains(&id) {
            remember(&mut book.cancelled, id);
        }
        false
    }

    /// Tells every run to stop.
    pub fn stop_all(&self) {
        for run in &self.book().live {
            run.stop.stop();
        }
    }

    /// The run that changes things, otherwise the oldest question.
    pub fn running(&self) -> Option<Uuid> {
        let book = self.book();
        book.live
            .iter()
            .find(|r| r.changes)
            .or(book.live.first())
            .map(|r| r.id)
    }
}

/// A run going on; it has ended when this is dropped.
pub struct RunGuard {
    book: Arc<Mutex<Book>>,
    handle: RunHandle,
    steps: watch::Receiver<Option<AppReply>>,
}

impl RunGuard {
    pub fn handle(&self) -> &RunHandle {
        &self.handle
    }

    /// Does `job` as this run, with [`APP_RUN`] and the standing jobs' stop
    /// flag set, and hands its steps to `on_step` as they come: at most 10
    /// a second, and the last one always, before this returns.
    pub async fn run<T>(
        mut self,
        job: impl Future<Output = T>,
        on_step: &(dyn Fn(AppReply) + Send + Sync),
    ) -> T {
        let flag = self.handle.stop.flag.clone();
        let job = APP_RUN.scope(self.handle.clone(), STOP.scope(flag, job));
        tokio::pin!(job);
        let mut sent: Option<Instant> = None;
        // A step has come that hasn't gone yet.
        let mut held = false;
        let out = loop {
            let next = sent.map_or_else(Instant::now, |t| t + STEP_GAP);
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(next), if held => {
                    held = false;
                    sent = Some(Instant::now());
                    self.pass_on(on_step);
                }
                // `self` holds a sender, so this never ends in an error.
                changed = self.steps.changed(), if !held => held = changed.is_ok(),
                out = &mut job => break out,
            }
        };
        if held || self.steps.has_changed().unwrap_or(false) {
            self.pass_on(on_step);
        }
        out
    }

    fn pass_on(&mut self, on_step: &(dyn Fn(AppReply) + Send + Sync)) {
        let step = self.steps.borrow_and_update().clone();
        if let Some(step) = step {
            on_step(step);
        }
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut book = self.book.lock().unwrap_or_else(|e| e.into_inner());
        book.live.retain(|r| r.id != self.handle.id);
        remember(&mut book.ended, self.handle.id);
    }
}

/// The app's jobs. Each runs as [`APP_RUN`] and answers with its last
/// reply: `Done`, `Answer`, `Stopped` or `Problem`, after any steps.
#[async_trait]
pub trait AppJobs: Send + Sync {
    async fn run(&self, service: &Service, job: AppJob, run: &RunHandle) -> AppReply;
}

/// The jobs today: none is built yet, and each says so.
pub(super) struct NotYet;

#[async_trait]
impl AppJobs for NotYet {
    async fn run(&self, _: &Service, job: AppJob, run: &RunHandle) -> AppReply {
        super::problem(
            Some(run.id),
            AppProblem::Other,
            match job {
                AppJob::Tidy { .. } => "I can't tidy folders yet, so nothing was moved.",
                AppJob::Write { .. } => "I can't write documents yet, so nothing was added.",
                AppJob::Question { .. } => {
                    "I can't answer questions here yet, so nothing was sent."
                }
            },
        )
    }
}

/// For tests of the real agentd (debug builds): three steps of `step`
/// each, then done; changes nothing.
pub(super) struct Pretend {
    pub step: Duration,
}

impl Pretend {
    /// `PIKKO_TEST_APP_STEP_MS`, in debug builds only.
    pub fn read(
        debug_build: bool,
        env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Option<Pretend> {
        let ms = env("PIKKO_TEST_APP_STEP_MS").filter(|_| debug_build)?;
        let ms: u64 = ms.to_str()?.parse().ok()?;
        Some(Pretend {
            step: Duration::from_millis(ms),
        })
    }
}

#[async_trait]
impl AppJobs for Pretend {
    async fn run(&self, _: &Service, job: AppJob, run: &RunHandle) -> AppReply {
        let steps: Vec<String> = ["Looking", "Working", "Finishing"].map(String::from).into();
        for now in 0..steps.len() as u32 {
            run.step(&steps, now, Where::Device);
            tokio::select! {
                _ = run.until_stopped() => {
                    return AppReply::Stopped {
                        id: run.id,
                        message: "Stopped. Nothing was changed.".into(),
                        change_id: None,
                    };
                }
                _ = tokio::time::sleep(self.step) => {}
            }
        }
        match job {
            AppJob::Question { .. } => AppReply::Answer {
                id: run.id,
                text: "(pretend answer)".into(),
                place: Where::Device,
            },
            _ => AppReply::Done {
                id: run.id,
                message: "Done.".into(),
                detail: String::new(),
                change_id: None,
                files: vec![],
                place: Where::Device,
            },
        }
    }
}
