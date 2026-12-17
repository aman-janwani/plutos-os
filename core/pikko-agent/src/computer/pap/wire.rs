//! What agentd asks the helper for, and what it gets back (Task 4).
//!
//! The frames travel inside the helper's JSON-lines channel
//! (`Request::PapRead` → `Response::PapFrames`), each frame as base64 text,
//! or, for a helper started with fd 4, on that stream (`stream`, Task 22).

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// What a helper without PAP answers `pap_read` and `pap_config` with (an
/// old helper, the Mac helper, a test stand-in).
pub const CANT_READ_TREES: &str = "This helper can't read app trees.";

pub(crate) fn keep_by_default() -> bool {
    true
}

pub(crate) fn is_true(b: &bool) -> bool {
    *b
}

/// One read of the merged desktop tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PapRead {
    /// The seq of the last frame of an earlier answer that agentd's mirror
    /// is at. The answer is one diff from it if the helper still keeps that
    /// tree, else a snapshot (in parts). `None` asks for a snapshot.
    #[serde(default)]
    pub since: Option<u64>,
    pub scope: PapScope,
    /// False for a pure look (`pikko pap dump`): the helper answers a
    /// snapshot and keeps nothing, takes no frame seqs and ages no ids, so
    /// it never evicts a tree or a ref a running session relies on. Left
    /// out of the JSON when true, so old lines are byte-identical.
    #[serde(default = "keep_by_default", skip_serializing_if = "is_true")]
    pub keep: bool,
    /// What part of each tree to send. The helper applies `viewport_only`;
    /// the rest shapes agentd's outline.
    #[serde(default)]
    pub shape: pap_tree::Shape,
}

/// Which windows a read covers. Protected Plutos surfaces are always in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PapScope {
    /// The focused window (the front window if none has focus).
    Focused,
    /// Every on-screen window of the app with this app id.
    App(String),
    /// Every on-screen window.
    All,
    /// What a settle compares (F28): the focused window read as in
    /// `Focused`, and every other on-screen window as its bare window node
    /// (its id, nothing else; nothing is asked of its app). The shell's
    /// surfaces are left out. Sent as a look (`keep` false), so no id ages.
    Settle,
}

/// The helper's answer: frames of the merged desktop tree.
///
/// On fd 3 each answer is self-contained (F5): its string table starts
/// empty, and its frames' `new_strings` carry every string it uses. So the
/// reader clears its table (`pap_tree::Mirror::clear_strings`) before
/// applying the first frame of each answer, and a second reader (`pikko pap
/// dump`) never disturbs a session's reads. On fd 4 the table lasts until
/// the next snapshot (`lasting`). `apply_to` does either.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PapUpdate {
    /// Whole frames (28-byte header plus body), in order: snapshot parts
    /// (base_seq 0 first), or one diff.
    pub frames: Vec<Vec<u8>>,
    /// The frames go on from the strings of the answers before them (fd 4).
    pub lasting: bool,
}

impl PapUpdate {
    /// The frames as base64 text, for the JSON-lines channel.
    pub fn to_base64(&self) -> Vec<String> {
        self.frames.iter().map(|f| STANDARD.encode(f)).collect()
    }

    /// Frames from base64 text; `None` if any of them isn't base64.
    pub fn from_base64(frames: &[String]) -> Option<PapUpdate> {
        let frames = frames
            .iter()
            .map(|f| STANDARD.decode(f).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(PapUpdate {
            frames,
            lasting: false,
        })
    }
}

/// agentd's `[pap]` values the helper needs, sent once at session start
/// (`Request::PapConfig`, F28). Tune values are config, never constants in
/// logic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PapConfig {
    pub invoke_timeout_ms: u32,
    pub settle_ms: u32,
    pub canvas_fps: u8,
    pub thin_min_nodes: u16,
    pub tile_px: u16,
}

impl Default for PapConfig {
    /// The `[pap]` defaults.
    fn default() -> Self {
        PapConfig {
            invoke_timeout_ms: 2000,
            settle_ms: 150,
            canvas_fps: 5,
            thin_min_nodes: 5,
            tile_px: 64,
        }
    }
}

/// What a helper without named actions answers `pap_invoke` with.
pub const CANT_INVOKE: &str = "This helper can't use apps' named actions.";

/// What the helper answers when the node, its verb or its risk is no
/// longer what was judged in the tree `pap_seq` names.
pub const CHANGED: &str = "It changed since you saw it, so I didn't do it.";

/// What the helper answers when the app itself was asked and said no. Every
/// other [`PapInvokeOutcome::Refused`] is the helper's (or the compositor's)
/// own: the app never heard of it.
pub const APP_REFUSED: &str = "The app didn't do it.";

/// The longest an app may be given to answer an invoke (`timeout_ms`).
pub const MAX_INVOKE_TIMEOUT_MS: u32 = 10_000;
/// The helper starts no input for an invoke (a shortcut or a press in its
/// place) later than this after it got it, so it never acts after agentd
/// has stopped waiting ([`INVOKE_ANSWER_WITHIN`]).
pub const INVOKE_INPUT_BY: std::time::Duration = std::time::Duration::from_secs(12);
/// How long agentd waits for an invoke's answer: the longest wait for the
/// app, then the helper's checks, then a press that began just in time.
pub const INVOKE_ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);

/// One named action on the desktop tree (Task 17): `action` on `node`.
///
/// - `node` is a desktop node id from the tree the model saw; an app verb
///   may name its window instead, or no node when one window has it.
/// - `action` is a standard verb (`press`, `set_value`, …) or an app
///   verb's id (`notes.new`).
/// - `pap_seq` is the seq of the tree that was judged (and the student
///   said yes to), and `risk` the risk judged there. The helper does it
///   only while the node is still what that tree showed: the same name,
///   the same verb, and no higher a risk.
/// - `wait_for` is the helper's to check once the action is done; it is
///   never sent to the app.
/// - `timeout_ms` is how long the app has to answer (at most
///   [`MAX_INVOKE_TIMEOUT_MS`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PapInvoke {
    pub node: Option<u64>,
    pub action: String,
    #[serde(default)]
    pub params: serde_json::Value,
    pub change_id: uuid::Uuid,
    pub pap_seq: u64,
    pub risk: pap_tree::Risk,
    #[serde(default)]
    pub wait_for: Option<String>,
    pub timeout_ms: u32,
}

/// What came of a [`PapInvoke`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PapInvokeOutcome {
    /// The app did it. Every desktop tree read with a seq at or past
    /// `result_seq` shows the result (the helper turns the app's own seq
    /// into the desktop's); 0 when the app's tree hadn't shown it by its
    /// deadline, so no read is known to.
    Done {
        result_seq: u64,
        undo_token: Option<Vec<u8>>,
    },
    /// Not done, and nothing happened (the app or the helper said no).
    Refused(String),
    /// It went wrong, or may or may not have happened.
    Failed(String),
    /// The app didn't do it, so the helper did it with input.
    FellBack(crate::computer::bench::Fallback),
    /// Only the student may finish this.
    HandOver(String),
    /// The student used the mouse or keyboard, so nothing was done.
    Paused,
    /// The node isn't there any more (MOVED: look again).
    Gone,
}

/// What a helper that can't say which files a window has open answers
/// `pap_files` with (an old helper, the Mac helper).
pub const CANT_NAME_FILES: &str = "This helper can't say which files an app has open.";

/// Which files a named action may change (Task 17a), asked before it runs
/// so agentd can keep a copy to undo with.
///
/// - `node` is a desktop node id in the tree `pap_seq` names (the node the
///   action is on, or the window holding an app verb).
/// - `tokens` are the file-token params the action carries, as the model
///   gave them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PapFilesQuery {
    pub node: u64,
    pub pap_seq: u64,
    #[serde(default)]
    pub tokens: Vec<String>,
}

/// The answer to a [`PapFilesQuery`]: the paths of the documents open in
/// the node's window (its app's `Snapshot.documents`), and each token's
/// path, in order, or `None` where it can't be told. Paths go to agentd
/// only, never to a model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PapFiles {
    #[serde(default)]
    pub documents: Vec<String>,
    /// The node is in one tab of a window with several (Office's): nothing
    /// says which of `documents` that tab has open, or that it has any.
    #[serde(default)]
    pub shared: bool,
    #[serde(default)]
    pub tokens: Vec<Option<String>>,
}

/// What a helper that can't wait for a condition answers `pap_wait` with
/// (an old helper, the Mac helper, a test stand-in) (Task 28).
pub const CANT_WAIT_HERE: &str = "This helper can't wait for the screen.";

/// The longest one `pap_wait` lasts: agentd asks for at most this, and the
/// helper waits no longer whoever asks (Task 28). Config's `settle_max_ms`
/// is at most this too.
pub const MAX_WAIT_MS: u32 = 10_000;

/// The longest a wait for the student's own press (`pressed …`) lasts: it
/// waits for a person, not the screen (Task 29 fix round 1). Config's
/// `press_wait_ms` is at most this.
pub const MAX_PRESS_WAIT_MS: u32 = 300_000;
