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
    /// This session is a lesson (Task 33, ADR-0040): the helper expects the
    /// person's clicks and typing all session (they end a step's wait, and
    /// never pause it), and refuses every `Perform` and `PapInvoke` itself.
    /// It lasts the session: `pap_end` clears it, and so does a helper
    /// restart. Left out when false, so an older helper reads the line as
    /// before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lesson: bool,
    /// `[pap] browser_addon` (ADR-0043): the helper opens the browser
    /// add-on's socket only with it on; off (the default), web pages are
    /// read through the accessibility bridge. Left out when false, so an
    /// older agentd's line reads as off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub browser_addon: bool,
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
            lesson: false,
            browser_addon: false,
        }
    }
}

/// What a helper without named actions answers `pap_invoke` with.
pub const CANT_INVOKE: &str = "This helper can't use apps' named actions.";

/// What a helper answers the assistant's own input during a lesson
/// (ADR-0040): a lesson only points; the person does each step.
pub const LESSON_REFUSES: &str = "This is a lesson, so I don't use the screen myself.";

/// A helper that doesn't confirm a lesson's config (an older one): it
/// wouldn't refuse the assistant's input or expect the person's, so no
/// lesson starts.
pub const NO_LESSON_HERE: &str =
    "This screen helper can't run a lesson. Update Plutos and try again.";

/// What the helper answers when the node, its verb or its risk is no
/// longer what was judged in the tree `pap_seq` names.
pub const CHANGED: &str = "It changed since you saw it, so I didn't do it.";

/// What the helper answers when something else is on top of a web page's
/// button where it would be pressed (Task 44f): it is never pressed through.
pub const COVERED: &str = "Something else on the page is on top of it, so I didn't press it.";

/// What the helper answers when it couldn't check what is on top of a web
/// page's button before a press (Task 44f): agentd then asks first, and
/// a yes sends the press again with `press_unchecked`.
pub const CANT_CHECK_TOP: &str = "I couldn't check that nothing on the page is on top of it.";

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
    /// The person said yes to pressing a web page's button though nothing
    /// could check what is on top of it ([`CANT_CHECK_TOP`]). Left off the
    /// wire when false, so the pinned shape stays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub press_unchecked: bool,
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

/// What a helper without teaching marks answers `pap_teach` with (an old
/// helper, the Mac helper, a test stand-in) (Task 32).
pub const CANT_TEACH: &str = "This helper can't show teaching marks.";

/// What a helper that can't picture one canvas on its own answers
/// `pap_canvas` with (an old helper, the Mac helper, a test stand-in)
/// (Task 35). The step then goes on without a picture.
pub const CANT_CROP: &str = "This helper can't show a drawing area on its own.";

/// What the helper answers `pap_canvas` with for a node it may not
/// picture: not a canvas it sent, gone, under a hidden or secure node, or
/// in a window whose app isn't decided with `see`, `see text` and `pixels`
/// (or is unproven) (Task 35). Nothing is copied.
pub const NO_CANVAS_PIXELS: &str = "I may not look at that drawing area.";

/// The most marks shown at once, counting each step of a `steps` mark and a
/// canvas point's note (the shell draws at most this many).
pub const MAX_MARKS: usize = 32;
/// The most nodes one `steps` mark numbers (the shell numbers 1 to 99).
pub const MAX_STEPS: usize = 99;
/// The longest note, in characters.
pub const MAX_NOTE_CHARS: usize = 200;

/// One teaching mark, pinned to a node of the desktop tree (Task 32). The
/// helper draws it where its node is now, on every frame, and not at all
/// while the node is gone or offscreen, or its app doesn't allow teaching
/// marks. `N` names the node: a desktop node id (`u64`, what the helper is
/// sent), or a ref as the model gave it (`String`, `ComputerAction`).
///
/// - `Arrow`, `Highlight`: at the node.
/// - `Note`: words near the node, shown only as text.
/// - `Steps`: a numbered path, one mark per node, numbered from 1 in order.
/// - `CanvasPoint`: a point inside a canvas node, `x` and `y` points from
///   its top-left corner: an arrow there, and a note too when it has text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mark<N = u64> {
    Arrow {
        node: N,
    },
    Highlight {
        node: N,
    },
    Note {
        node: N,
        text: String,
    },
    Steps {
        nodes: Vec<N>,
    },
    CanvasPoint {
        node: N,
        x: i32,
        y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
}

impl<N> Mark<N> {
    /// The same mark with each node named through `f`; the first node `f`
    /// can't name stops it.
    pub fn try_map<M, E>(self, mut f: impl FnMut(N) -> Result<M, E>) -> Result<Mark<M>, E> {
        Ok(match self {
            Mark::Arrow { node } => Mark::Arrow { node: f(node)? },
            Mark::Highlight { node } => Mark::Highlight { node: f(node)? },
            Mark::Note { node, text } => Mark::Note {
                node: f(node)?,
                text,
            },
            Mark::Steps { nodes } => Mark::Steps {
                nodes: nodes
                    .into_iter()
                    .map(&mut f)
                    .collect::<Result<Vec<M>, E>>()?,
            },
            Mark::CanvasPoint { node, x, y, text } => Mark::CanvasPoint {
                node: f(node)?,
                x,
                y,
                text,
            },
        })
    }

    /// The nodes it names, in order.
    pub fn nodes(&self) -> Vec<&N> {
        match self {
            Mark::Arrow { node }
            | Mark::Highlight { node }
            | Mark::Note { node, .. }
            | Mark::CanvasPoint { node, .. } => vec![node],
            Mark::Steps { nodes } => nodes.iter().collect(),
        }
    }

    /// How many marks the shell draws for it at most.
    pub fn drawn(&self) -> usize {
        match self {
            Mark::Steps { nodes } => nodes.len(),
            Mark::CanvasPoint { text: Some(_), .. } => 2,
            _ => 1,
        }
    }
}

/// Whether a note's text has anything to show: the shell shows control
/// characters as spaces, and a note of spaces only is refused.
pub fn has_words(text: &str) -> bool {
    text.chars().any(|c| !c.is_control() && !c.is_whitespace())
}

/// What is wrong with `marks` as one `pap_teach`, in plain words; None when
/// nothing is. An empty list is fine: it takes the marks away.
pub fn marks_problem<N>(marks: &[Mark<N>]) -> Option<String> {
    if marks.iter().map(Mark::drawn).sum::<usize>() > MAX_MARKS {
        return Some(format!(
            "That's too many teaching marks at once ({MAX_MARKS} at most)."
        ));
    }
    for (i, m) in marks.iter().enumerate() {
        let n = i + 1;
        let words = match m {
            Mark::Note { text, .. } if !has_words(text) => "is a note with no words.",
            Mark::Note { text, .. }
            | Mark::CanvasPoint {
                text: Some(text), ..
            } if text.chars().count() > MAX_NOTE_CHARS => {
                return Some(format!(
                    "Mark {n} has too many words ({MAX_NOTE_CHARS} characters at most)."
                ));
            }
            Mark::Steps { nodes } if nodes.is_empty() => "has no steps.",
            Mark::Steps { nodes } if nodes.len() > MAX_STEPS => "has more than 99 steps.",
            _ => continue,
        };
        return Some(format!("Mark {n} {words}"));
    }
    None
}
