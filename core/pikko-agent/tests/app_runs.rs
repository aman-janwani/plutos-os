//! Runs the Mac app starts: request ids, Stop, steps, and one run that
//! changes things at a time. Everything runs on one thread, as in agentd.

use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use pikko_agent::app::{APP_RUN, AppJobs, AppPart, RunHandle, Runs};
use pikko_agent::ipc::{
    AppJob, AppProblem, AppReply, AppRequest, AppState, Folder, Request, Response, Where,
};
use pikko_agent::lock::LockWatch;
use pikko_agent::model::{ChatClient, ModelChooser, ModelError, Msg, Reply, SpendTracker};
use pikko_agent::secrets::MemoryStore;
use pikko_agent::service::Service;
use pikko_agent::standing::stop_requested;
use pikko_agent::undo::FallbackUndo;
use pikko_agent::{Executor, Policy, Registry};
use serde_json::Value;
use uuid::Uuid;

const BUSY: &str = "I'm still working on the last thing. Stop it first, or wait.";

struct NoModel;

#[async_trait]
impl ChatClient for NoModel {
    async fn chat(&self, _: &[Msg], _: &[Value]) -> Result<Reply, ModelError> {
        Err(ModelError::Unreachable)
    }
}

struct Unlocked;

impl LockWatch for Unlocked {
    fn locked(&self) -> bool {
        false
    }
}

/// What a pretend job does once it has started.
#[derive(Clone, Copy)]
enum Act {
    /// One step, then waits until it is stopped.
    UntilStopped,
    /// One step, then waits this long and is done.
    Wait(Duration),
    /// A step every 10 ms for half a second, the last being "49".
    Burst,
    /// Steps and checks Stop from a blocking thread, as slow tools must.
    Blocking,
}

/// A job that counts how often it was started.
struct Pretend {
    act: Act,
    started: AtomicUsize,
}

impl Pretend {
    fn new(act: Act) -> Arc<Pretend> {
        Arc::new(Pretend {
            act,
            started: AtomicUsize::new(0),
        })
    }
}

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| i.to_string()).collect()
}

fn stopped(id: Uuid) -> AppReply {
    AppReply::Stopped {
        id,
        message: "Stopped.".into(),
        change_id: None,
    }
}

fn done(id: Uuid) -> AppReply {
    AppReply::Done {
        id,
        message: "Done.".into(),
        detail: String::new(),
        change_id: None,
        files: vec![],
        place: Where::Device,
    }
}

#[async_trait]
impl AppJobs for Pretend {
    async fn run(&self, _: &Service, _: AppJob, run: &RunHandle) -> AppReply {
        self.started.fetch_add(1, SeqCst);
        // What runs inside the job sees its run.
        assert_eq!(APP_RUN.with(|r| r.id), run.id);
        let id = run.id;
        match self.act {
            Act::UntilStopped => {
                run.step(&names(2), 0, Where::Device);
                run.until_stopped().await;
                assert!(run.stopped() && stop_requested());
                stopped(id)
            }
            Act::Wait(d) => {
                run.step(&names(2), 0, Where::Device);
                tokio::time::sleep(d).await;
                done(id)
            }
            Act::Burst => {
                for now in 0..50 {
                    run.step(&names(50), now, Where::Device);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                done(id)
            }
            Act::Blocking => {
                let handle = run.clone();
                let finished = tokio::task::spawn_blocking(move || {
                    for now in 0..1_000 {
                        if handle.stopped() {
                            return false;
                        }
                        handle.step(&names(1_000), now, Where::Device);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    true
                })
                .await
                .unwrap();
                if finished { done(id) } else { stopped(id) }
            }
        }
    }
}

fn with_jobs(dir: &Path, jobs: Arc<dyn AppJobs>) -> Service {
    let chooser = ModelChooser::new(
        Arc::new(NoModel),
        "http://127.0.0.1:1/v1".into(),
        "m".into(),
        Arc::new(MemoryStore::default()),
        Arc::new(SpendTracker::new(5.0)),
    );
    let undo = FallbackUndo::new(dir.join("staging"));
    Service::new(
        Executor::new(Policy::defaults(), Registry::default(), Box::new(undo)),
        chooser,
        Arc::new(Unlocked),
    )
    .with_app(AppPart::new(dir.join("home"), dir.join("config")).with_jobs(jobs))
}

fn tidy(id: Uuid) -> AppRequest {
    AppRequest::Ask {
        id,
        job: AppJob::Tidy {
            folder: Folder::Downloads,
        },
    }
}

fn question(id: Uuid) -> AppRequest {
    AppRequest::Ask {
        id,
        job: AppJob::Question {
            text: "When is the street party?".into(),
            place: Where::Device,
        },
    }
}

async fn app(svc: &Service, op: AppRequest) -> AppReply {
    match svc.handle(Request::App(op)).await {
        Response::App(reply) => reply,
        other => panic!("not an app reply: {other:?}"),
    }
}

/// An `Ask` as agentd's connection makes it: every line, the steps first.
async fn ask_lines(svc: &Service, op: AppRequest) -> Vec<(Instant, AppReply)> {
    let lines = Mutex::new(Vec::new());
    let progress = |r: Response| match r {
        Response::App(reply) => lines.lock().unwrap().push((Instant::now(), reply)),
        other => panic!("not an app reply: {other:?}"),
    };
    let last = match svc.handle_with(Request::App(op), &progress).await {
        Response::App(reply) => reply,
        other => panic!("not an app reply: {other:?}"),
    };
    let mut lines = lines.into_inner().unwrap();
    lines.push((Instant::now(), last));
    lines
}

async fn state(svc: &Service) -> AppState {
    match app(svc, AppRequest::State).await {
        AppReply::State(s) => s,
        other => panic!("not a state: {other:?}"),
    }
}

fn is_busy(reply: &AppReply, run: Uuid) -> bool {
    matches!(reply, AppReply::Problem { id, problem: AppProblem::Busy, message, folder: None }
        if *id == Some(run) && message == BUSY)
}

/// Lets the other side of a `join!` get going.
async fn soon() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn cancel_reaches_a_running_job() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_jobs(dir.path(), Pretend::new(Act::UntilStopped));
    let id = Uuid::new_v4();
    let (last, cancelled) = tokio::join!(app(&svc, tidy(id)), async {
        soon().await;
        app(&svc, AppRequest::Cancel { id }).await
    });
    assert_eq!(cancelled, AppReply::Ok);
    assert_eq!(last, stopped(id));
    assert_eq!(state(&svc).await.running, None);
}

#[tokio::test]
async fn stop_is_heard_while_a_blocking_thread_works() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_jobs(dir.path(), Pretend::new(Act::Blocking));
    let id = Uuid::new_v4();
    let started = Instant::now();
    let (lines, cancelled) = tokio::join!(ask_lines(&svc, tidy(id)), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        app(&svc, AppRequest::Cancel { id }).await
    });
    assert_eq!(cancelled, AppReply::Ok);
    assert_eq!(lines.last().unwrap().1, stopped(id));
    assert!(started.elapsed() < Duration::from_secs(3), "5 s of work");
    // Steps from the blocking thread arrived too.
    assert!(lines.len() >= 3, "{lines:?}");
}

#[tokio::test]
async fn cancel_of_an_unknown_or_finished_id_is_false_and_harmless() {
    let runs = Runs::default();
    assert!(!runs.cancel(Uuid::new_v4()));
    let id = Uuid::new_v4();
    drop(runs.begin(id, true).unwrap());
    assert!(!runs.cancel(id), "it has finished");
    let next = runs.begin(Uuid::new_v4(), true).unwrap();
    assert!(!next.handle().stopped(), "another run isn't touched");

    let dir = tempfile::tempdir().unwrap();
    let svc = with_jobs(dir.path(), Pretend::new(Act::Wait(Duration::ZERO)));
    let id = Uuid::new_v4();
    assert_eq!(app(&svc, tidy(id)).await, done(id));
    for id in [id, Uuid::new_v4()] {
        match app(&svc, AppRequest::Cancel { id }).await {
            AppReply::Problem {
                id: run,
                problem: AppProblem::NotHere,
                ..
            } => assert_eq!(run, Some(id)),
            other => panic!("{other:?}"),
        }
    }
    let other = Uuid::new_v4();
    assert_eq!(app(&svc, tidy(other)).await, done(other));
}

#[tokio::test]
async fn a_cancel_before_the_ask_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let job = Pretend::new(Act::UntilStopped);
    let svc = with_jobs(dir.path(), job.clone());
    let id = Uuid::new_v4();
    app(&svc, AppRequest::Cancel { id }).await;
    let started = Instant::now();
    match app(&svc, tidy(id)).await {
        AppReply::Stopped {
            id: run, change_id, ..
        } => assert_eq!((run, change_id), (id, None)),
        other => panic!("{other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(job.started.load(SeqCst), 0, "never started");

    // The last 16 are remembered; the 17th before is forgotten.
    let runs = Runs::default();
    let ids: Vec<Uuid> = (0..17).map(|_| Uuid::new_v4()).collect();
    for id in &ids {
        assert!(!runs.cancel(*id));
    }
    assert!(!runs.begin(ids[0], false).unwrap().handle().stopped());
    for id in &ids[1..] {
        assert!(runs.begin(*id, false).unwrap().handle().stopped());
    }
}

#[tokio::test]
async fn the_same_id_twice_runs_once() {
    let dir = tempfile::tempdir().unwrap();
    let job = Pretend::new(Act::Wait(Duration::from_millis(300)));
    let svc = with_jobs(dir.path(), job.clone());
    for ask in [tidy, question] {
        let id = Uuid::new_v4();
        let (first, second) = tokio::join!(app(&svc, ask(id)), async {
            soon().await;
            app(&svc, ask(id)).await
        });
        assert_eq!(first, done(id));
        assert!(is_busy(&second, id), "{second:?}");
        // Asked again after it finished: still not run again.
        match app(&svc, ask(id)).await {
            AppReply::Problem {
                id: run, problem, ..
            } => assert_eq!((run, problem), (Some(id), AppProblem::Other)),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(job.started.load(SeqCst), 2, "once for each id");
}

#[tokio::test]
async fn a_second_changing_run_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let job = Pretend::new(Act::Wait(Duration::from_millis(400)));
    let svc = with_jobs(dir.path(), job.clone());
    let (first, second, asked) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (a, b, q) = tokio::join!(
        app(&svc, tidy(first)),
        async {
            soon().await;
            app(&svc, tidy(second)).await
        },
        async {
            soon().await;
            app(&svc, question(asked)).await
        },
    );
    assert_eq!(a, done(first));
    assert!(is_busy(&b, second), "{b:?}");
    assert_eq!(q, done(asked), "a question runs beside it");
    assert_eq!(job.started.load(SeqCst), 2);
    // Once it has finished, the next one runs.
    let third = Uuid::new_v4();
    assert_eq!(app(&svc, tidy(third)).await, done(third));
}

#[tokio::test]
async fn steps_arrive_before_the_answer_and_only_there() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_jobs(dir.path(), Pretend::new(Act::Burst));
    let mut events = svc.events.subscribe();
    let id = Uuid::new_v4();
    let lines = ask_lines(&svc, tidy(id)).await;
    let (last, steps) = lines.split_last().unwrap();
    assert_eq!(last.1, done(id));
    let nows: Vec<u32> = steps
        .iter()
        .map(|(_, s)| match s {
            AppReply::Step {
                id: run,
                steps,
                now,
                place,
            } => {
                assert_eq!((*run, steps.len(), *place), (id, 50, Where::Device));
                *now
            }
            other => panic!("only steps come before the answer: {other:?}"),
        })
        .collect();
    // At most 10 a second, always including the last.
    let took = steps.last().unwrap().0 - steps[0].0;
    let most = took.as_millis() / 100 + 2;
    assert!(
        nows.len() >= 2 && nows.len() as u128 <= most,
        "{nows:?} in {took:?}"
    );
    assert_eq!(nows.last(), Some(&49), "{nows:?}");
    assert!(nows.windows(2).all(|w| w[0] < w[1]), "{nows:?}");
    for pair in steps[..steps.len() - 1].windows(2) {
        let gap = pair[1].0 - pair[0].0;
        assert!(gap >= Duration::from_millis(95), "{gap:?}");
    }
    // Nothing of it reached anyone listening for events.
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn while_a_run_goes_on_state_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_jobs(
        dir.path(),
        Pretend::new(Act::Wait(Duration::from_millis(300))),
    );
    let (first, asked) = (Uuid::new_v4(), Uuid::new_v4());
    let (_, _, during) = tokio::join!(
        app(&svc, question(asked)),
        async {
            soon().await;
            app(&svc, tidy(first)).await
        },
        async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            state(&svc).await.running
        },
    );
    assert_eq!(during, Some(first), "the run that changes things first");
    assert_eq!(state(&svc).await.running, None);
}

#[tokio::test]
async fn stop_all_stops_every_run() {
    let runs = Runs::default();
    let a = runs.begin(Uuid::new_v4(), true).unwrap();
    let b = runs.begin(Uuid::new_v4(), false).unwrap();
    let waiting = b.handle().clone();
    let (_, heard) = tokio::join!(
        async {
            soon().await;
            runs.stop_all();
        },
        tokio::time::timeout(Duration::from_secs(2), waiting.until_stopped()),
    );
    assert!(heard.is_ok(), "until_stopped wakes");
    assert!(a.handle().stopped() && b.handle().stopped());
}
