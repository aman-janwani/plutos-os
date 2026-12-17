//! Undo for named actions (Task 17a).
//!
//! - Every named action of risk change or higher gets a change id (the
//!   one its invoke carries) and a line in the history, under the app's
//!   own label ("Insert row in Marks.xlsx").
//! - An app whose verb said `undo: app` returns an undo token; undo sends
//!   it back as `<namespace>.undo` in that app's window, or in the tab of
//!   it that made the change ([`AppUndo`]).
//! - Each task (one session) keeps one copy of the files its steps touch,
//!   taken before the first such step and added to by later ones
//!   ([`ScreenChanges::cover`]). A step whose token can't be used, or that
//!   has none, is put back from that copy, but only when every file it
//!   may change is in it ([`ScreenStep::covered`]). Otherwise it has no
//!   undo but its token, and none at all without one: undo never says it
//!   put back what it didn't.
//!
//! Trust: an app's `Done` answer to `<namespace>.undo` is taken as the
//! change being taken back. Plutos can't check what an app did inside its
//! own document; the app is trusted here as it is for the change itself.
//! The file copy is only used when the app says it couldn't.

use async_trait::async_trait;
use uuid::Uuid;

use crate::undo::UndoError;

/// Takes back one change an app made, with the undo token it returned.
///
/// The app is trusted: its `Done` to `<namespace>.undo` is taken as the
/// change taken back, and nothing on disk is checked.
#[async_trait]
pub trait AppUndo: Send + Sync {
    /// Invokes `<namespace>.undo` with the token where `to` says. `Ok` only
    /// when the app said it was done.
    async fn undo(&self, to: &ScreenToken) -> Result<(), UndoError>;
}

/// The token a step's app returned, and where to send it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenToken {
    /// The app id (`org.pikkoos.Notes`).
    pub app: String,
    /// The verb's namespace (`notes`): its undo verb is `<namespace>.undo`.
    pub namespace: String,
    /// The window's key (`window.<app id>`).
    pub window_key: String,
    /// The tab of that window the change was made in (`tab.<n>`, Office's).
    /// A page keeps its number while it is open, but a later page may have
    /// the same one: it says where to ask first, and the token alone says
    /// which page made the change.
    pub tab: Option<String>,
    pub token: Vec<u8>,
}

/// One step of a task, done, for the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenStep {
    /// The id the invoke carried.
    pub change_id: Uuid,
    /// The app's own words for it, with the document it was in ("Insert
    /// row in Marks.xlsx"), for the history.
    pub label: String,
    /// The app's words alone ("Insert row"), for events, which never name
    /// files.
    pub app_label: String,
    pub token: Option<ScreenToken>,
    /// The task's file copy, if one was kept.
    pub task: Option<String>,
    /// Every file the step may change is in the task copy: it named some,
    /// each of them was found, and all were copied. Without this the copy
    /// is never its undo.
    pub covered: bool,
    /// The files it may change (paths): the window's documents, then the
    /// files behind its file tokens.
    pub files: Vec<String>,
}

/// What [`ScreenChanges::cover`] managed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cover {
    /// The task's file copy (its id), once there is one.
    pub task: Option<String>,
    /// Why some of the files have no copy, in plain words. `None` when
    /// every file asked for is covered.
    pub limited: Option<String>,
}

/// Where a session's changes are kept: the task's one file copy and the
/// history the student undoes from.
#[async_trait]
pub trait ScreenChanges: Send + Sync {
    /// Makes sure the task's copy holds `documents` (the paths of the files
    /// the step's window has open) and `targets` (the paths behind its file
    /// tokens, whose folders are watched for new names too). With no
    /// `task` yet it is taken now; files already in it are not copied
    /// again, so its id never changes.
    async fn cover(
        &self,
        task: Option<&str>,
        documents: &[String],
        targets: &[String],
        goal: &str,
    ) -> Cover;
    /// Adds a done step to the history, and notes how the files it
    /// touched are now. Returns its change id when it can be put back.
    async fn record(&self, step: ScreenStep) -> Option<Uuid>;
}

/// What a session has when nothing keeps its changes: nothing is copied
/// and nothing can be put back.
pub struct NoChanges;

/// What the log and the history say for a change that has no undo.
pub const CANT_UNDO_THIS: &str = "I can't undo this one.";

/// What [`NoChanges`] says it couldn't do.
pub const NO_UNDO_HERE: &str = "I can't keep a copy of the files to undo with here.";

#[async_trait]
impl ScreenChanges for NoChanges {
    async fn cover(
        &self,
        _task: Option<&str>,
        documents: &[String],
        targets: &[String],
        _goal: &str,
    ) -> Cover {
        let any = !documents.is_empty() || !targets.is_empty();
        Cover {
            task: None,
            limited: any.then(|| NO_UNDO_HERE.to_string()),
        }
    }
    async fn record(&self, _step: ScreenStep) -> Option<Uuid> {
        None
    }
}
