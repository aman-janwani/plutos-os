//! The Mac app's part of agentd: answers `Request::App`. On when agentd says
//! so ([`Service::with_app`]), and then `app` is listed as a feature.

mod folders;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use uuid::Uuid;

use crate::ipc::{AppJob, AppProblem, AppReply, AppRequest, AppState, Folder};
use crate::service::Service;
use folders::Folders;

/// How long `State` waits to hear whether a cloud key is saved. The app asks
/// for `State` as its bar opens, so a stuck key store must not hold it up.
const KEY_WAIT: Duration = Duration::from_millis(300);

pub struct AppPart {
    folders: Folders,
}

impl AppPart {
    /// `home` is where Downloads, Documents and Desktop are; the choice of
    /// folders is kept in `config/app.json`.
    pub fn new(home: PathBuf, config: PathBuf) -> AppPart {
        AppPart {
            folders: Folders::load(home, config.join("app.json")),
        }
    }

    /// The folders the person allowed, and where they are.
    pub fn allowed(&self) -> Vec<(Folder, PathBuf)> {
        self.folders.allowed()
    }

    pub(crate) async fn answer(&self, service: &Service, request: AppRequest) -> AppReply {
        match request {
            AppRequest::State => AppReply::State(self.state(service).await),
            AppRequest::SetFolders { folders } => match self.folders.choose(&folders) {
                Ok(()) => AppReply::Ok,
                Err(_) => problem(
                    None,
                    AppProblem::SaveFailed,
                    "I couldn't save which folders I may use, so nothing has changed.",
                ),
            },
            // No run can be started yet, so there is none to stop and no
            // question waiting for a yes.
            AppRequest::Cancel { id } => problem(
                Some(id),
                AppProblem::NotHere,
                "That isn't running, so there is nothing to stop.",
            ),
            AppRequest::Approve { id, .. } => problem(Some(id), AppProblem::ListExpired, NO_LIST),
            AppRequest::List { .. } => problem(None, AppProblem::ListExpired, NO_LIST),
            AppRequest::Search { .. } => {
                problem(None, AppProblem::Other, "I can't find files for you yet.")
            }
            AppRequest::Ask { id, job } => problem(
                Some(id),
                AppProblem::Other,
                match job {
                    AppJob::Tidy { .. } => "I can't tidy folders yet, so nothing was moved.",
                    AppJob::Write { .. } => "I can't write documents yet, so nothing was added.",
                    AppJob::Question { .. } => {
                        "I can't answer questions here yet, so nothing was sent."
                    }
                },
            ),
            AppRequest::RemoveData => problem(
                None,
                AppProblem::Other,
                "I can't remove Plutos's data yet, so it is all still here.",
            ),
        }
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
            // Nothing can be started yet.
            running: None,
        }
    }
}

const NO_LIST: &str = "That list isn't waiting for an answer any more.";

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
