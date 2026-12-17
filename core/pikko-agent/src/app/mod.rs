//! The Mac app's part of agentd: answers `Request::App`. On when agentd says
//! so ([`Service::with_app`]), and then `app` is listed as a feature.

mod folders;
mod runs;
mod search;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

use uuid::Uuid;

use crate::ipc::{AppJob, AppProblem, AppReply, AppRequest, AppState, Folder, Response};
use crate::service::Service;
use folders::Folders;
pub use runs::{APP_RUN, AppJobs, RunGuard, RunHandle, Runs};
pub use search::{Found, NameIndex};

/// How long `State` waits to hear whether a cloud key is saved. The app asks
/// for `State` as its bar opens, so a stuck key store must not hold it up.
const KEY_WAIT: Duration = Duration::from_millis(300);

/// How many files a search shows.
const RESULTS: usize = 8;
/// Names read longer ago than this are read again when the bar opens.
const NAMES_FRESH: Duration = Duration::from_secs(5);

pub struct AppPart {
    folders: Arc<Folders>,
    names: Arc<Names>,
    runs: Runs,
    jobs: Arc<dyn AppJobs>,
}

/// The names in the allowed folders, read again in the background.
#[derive(Default)]
struct Names {
    index: NameIndex,
    /// A reading is going on.
    busy: AtomicBool,
    /// The folders changed during a reading, so it must be done again.
    again: AtomicBool,
}

impl AppPart {
    /// `home` is where Downloads, Documents and Desktop are; the choice of
    /// folders is kept in `config/app.json`.
    pub fn new(home: PathBuf, config: PathBuf) -> AppPart {
        let pretend = runs::Pretend::read(cfg!(debug_assertions), &|name| std::env::var_os(name));
        AppPart {
            folders: Arc::new(Folders::load(home, config.join("app.json"))),
            names: Arc::default(),
            runs: Runs::default(),
            jobs: match pretend {
                Some(pretend) => Arc::new(pretend),
                None => Arc::new(runs::NotYet),
            },
        }
    }

    /// Does the app's jobs with `jobs`.
    pub fn with_jobs(mut self, jobs: Arc<dyn AppJobs>) -> AppPart {
        self.jobs = jobs;
        self
    }

    /// Tells every run to stop, as when the app has gone.
    pub fn stop_all(&self) {
        self.runs.stop_all();
    }

    /// The folders the person allowed, and where they are.
    pub fn allowed(&self) -> Vec<(Folder, PathBuf)> {
        self.folders.allowed()
    }

    /// The answer to `request`. An `Ask`'s steps go to `progress` first.
    pub(crate) async fn answer(
        &self,
        service: &Service,
        request: AppRequest,
        progress: &(dyn Fn(Response) + Send + Sync),
    ) -> AppReply {
        match request {
            AppRequest::State => {
                self.read_names(false);
                AppReply::State(self.state(service).await)
            }
            AppRequest::SetFolders { folders } => match self.folders.choose(&folders) {
                Ok(()) => {
                    self.read_names(true);
                    AppReply::Ok
                }
                Err(_) => problem(
                    None,
                    AppProblem::SaveFailed,
                    "I couldn't save which folders I may use, so nothing has changed.",
                ),
            },
            AppRequest::Cancel { id } if self.runs.cancel(id) => AppReply::Ok,
            AppRequest::Cancel { id } => problem(
                Some(id),
                AppProblem::NotHere,
                "That isn't running, so there is nothing to stop.",
            ),
            // No job asks for a yes yet, so no question is waiting.
            AppRequest::Approve { id, .. } => problem(Some(id), AppProblem::ListExpired, NO_LIST),
            AppRequest::List { .. } => problem(None, AppProblem::ListExpired, NO_LIST),
            AppRequest::Search { seq, query } => self.search(seq, query).await,
            AppRequest::Ask { id, job } => self.ask(service, id, job, progress).await,
            AppRequest::RemoveData => problem(
                None,
                AppProblem::Other,
                "I can't remove Plutos's data yet, so it is all still here.",
            ),
        }
    }

    /// Runs `job` as run `id`, one that changes things at a time.
    async fn ask(
        &self,
        service: &Service,
        id: Uuid,
        job: AppJob,
        progress: &(dyn Fn(Response) + Send + Sync),
    ) -> AppReply {
        let changes = !matches!(job, AppJob::Question { .. });
        let run = match self.runs.begin(id, changes) {
            Ok(run) => run,
            Err(AppProblem::Busy) => return problem(Some(id), AppProblem::Busy, BUSY),
            Err(why) => return problem(Some(id), why, ALREADY_DONE),
        };
        let handle = run.handle().clone();
        if handle.stopped() {
            return AppReply::Stopped {
                id,
                message: STOPPED_FIRST.into(),
                change_id: None,
            };
        }
        let on_step = |step: AppReply| progress(Response::App(step));
        run.run(self.jobs.run(service, job, &handle), &on_step)
            .await
    }

    /// Files whose names have the words of `query`, from the names read
    /// last. Only folders allowed now are shown, even when the names were
    /// read while more were allowed. All of it runs off the async thread
    /// (agentd has one), so a search never holds up another request.
    async fn search(&self, seq: u64, query: String) -> AppReply {
        // Reading again is for `State`, as the bar opens, not for every
        // letter typed; this only covers an app that never asked for it.
        if self.names.index.age().is_none() {
            self.read_names(false);
        }
        let (names, folders) = (self.names.clone(), self.folders.clone());
        let found = tokio::task::spawn_blocking(move || {
            let allowed: Vec<Folder> = folders.allowed().into_iter().map(|(f, _)| f).collect();
            let mut found = names
                .index
                .find_where(&query, RESULTS, |f| allowed.contains(&f));
            found.refused.retain(|f| allowed.contains(f));
            found
        })
        .await;
        // Only if the search itself broke: the app shows "still looking".
        let Found {
            files,
            ready,
            refused,
        } = found.unwrap_or(Found {
            files: vec![],
            ready: false,
            refused: vec![],
        });
        AppReply::Found {
            seq,
            files,
            ready,
            refused,
            ask: None,
        }
    }

    /// Starts reading the names again, without waiting for it: when they
    /// are older than [`NAMES_FRESH`], or with `now` because the folders
    /// changed. One reading at a time, and each takes the allowed folders
    /// as they are when it starts.
    fn read_names(&self, now: bool) {
        let names = &self.names;
        if !now && names.index.age().is_some_and(|age| age < NAMES_FRESH) {
            return;
        }
        // Said before looking whether one is going on: that one either sees
        // it when it ends, or has ended and this starts the next.
        if now {
            names.again.store(true, SeqCst);
        }
        let Some(reading) = Reading::start(&self.names) else {
            return;
        };
        let folders = self.folders.clone();
        tokio::task::spawn_blocking(move || reading.run(|| folders.allowed()));
    }

    async fn state(&self, service: &Service) -> AppState {
        AppState {
            folders: self.folders.chosen(),
            // Where a question or a document would be made isn't known before
            // those jobs exist (they bring `app_question` and `app_write`),
            // so nothing is claimed, not even a reason.
            question: None,
            write: None,
            write_problem: None,
            device_only: service.chooser.is_device_only(),
            cloud_key: service.chooser.has_cloud_key(KEY_WAIT).await,
            // JSON can't carry an endless limit; the app gets a huge one.
            cap_usd_per_month: service.chooser.spend().cap().min(f64::MAX),
            running: self.runs.running(),
        }
    }
}

/// The one reading going on. However it ends, even by a panic or by never
/// being run, the next one can start.
struct Reading {
    names: Arc<Names>,
    /// Whether this still holds `busy`.
    holds: bool,
}

impl Reading {
    /// `None` when a reading is going on already.
    fn start(names: &Arc<Names>) -> Option<Reading> {
        (!names.busy.swap(true, SeqCst)).then(|| Reading {
            names: names.clone(),
            holds: true,
        })
    }

    /// Reads, and again for as long as the folders changed meanwhile.
    fn run(mut self, allowed: impl Fn() -> Vec<(Folder, PathBuf)>) {
        let names = self.names.clone();
        loop {
            names.again.store(false, SeqCst);
            names.index.refresh(allowed());
            names.busy.store(false, SeqCst);
            self.holds = false;
            if !names.again.load(SeqCst) || names.busy.swap(true, SeqCst) {
                break;
            }
            self.holds = true;
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        if self.holds {
            self.names.busy.store(false, SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_that_breaks_lets_the_next_one_start() {
        let names = Arc::new(Names::default());
        let reading = Reading::start(&names).unwrap();
        assert!(Reading::start(&names).is_none(), "one at a time");
        let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            reading.run(|| panic!("the disk went away"))
        }));
        assert!(broke.is_err());
        assert!(Reading::start(&names).is_some());
    }

    #[test]
    fn a_reading_never_run_lets_the_next_one_start() {
        let names = Arc::new(Names::default());
        drop(Reading::start(&names).unwrap());
        let next = Reading::start(&names).unwrap();
        next.run(Vec::new);
        assert!(names.index.age().is_some());
        assert!(Reading::start(&names).is_some(), "it let go when done");
    }
}

const NO_LIST: &str = "That list isn't waiting for an answer any more.";
const BUSY: &str = "I'm still working on the last thing. Stop it first, or wait.";
const ALREADY_DONE: &str = "That was done already, so I didn't do it again.";
const STOPPED_FIRST: &str = "Stopped before it started. Nothing was changed.";

fn problem(id: Option<Uuid>, problem: AppProblem, message: &str) -> AppReply {
    AppReply::Problem {
        id,
        problem,
        message: message.into(),
        folder: None,
    }
}

/// What keeps a practice copy of the app away from the person's own files and
/// key. Debug builds only: a released agentd never looks at these variables.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Practice {
    /// `PIKKO_FILES_HOME`: where Downloads, Documents and Desktop are, and
    /// where documents are saved. `HOME` stays, because the Keychain needs it.
    pub files_home: Option<PathBuf>,
    /// `PIKKO_KEYCHAIN_SERVICE`: the Keychain name the cloud key is kept under.
    pub keychain_service: Option<String>,
}

impl Practice {
    /// `debug_build` is `cfg!(debug_assertions)` of the program asking.
    pub fn read(debug_build: bool, env: &dyn Fn(&str) -> Option<OsString>) -> Practice {
        let var = |name| env(name).filter(|v| debug_build && !v.is_empty());
        Practice {
            files_home: var("PIKKO_FILES_HOME").map(PathBuf::from),
            keychain_service: var("PIKKO_KEYCHAIN_SERVICE")
                .map(|v| v.to_string_lossy().into_owned()),
        }
    }
}
