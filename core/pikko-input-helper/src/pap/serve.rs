//! `PapRead` answered with frames of the merged desktop tree (Task 4).
//!
//! Each answer is self-contained (F5): its string table starts empty, and
//! its frames' `new_strings` carry every string it uses, so a second reader
//! (`pikko pap dump`) never disturbs a session's reads. On fd 4 (Task 22)
//! the answers of one stream share a table instead ([`serve_into`]).
//!
//! - `since` names a tree the helper still keeps (`Desktop::kept`): one
//!   diff from it, if it fits one frame.
//! - Anything else (`None`, an old or unknown seq, a change too big for one
//!   frame): a snapshot in parts, the first with base_seq 0.
//!
//! `PapWait` is answered here too ([`serve_wait`]), from `wait`.
//!
//! A read with `keep` false is a pure look (`pikko pap dump`): always a
//! snapshot, nothing kept, no seqs taken, no ids aged.
//!
//! The tree sent is kept under the seq of the answer's last frame, which is
//! the seq agentd's mirror is at once it has applied the answer.

use pap_schema::{Body, StringTable, encode_frame, encode_parts};
use pap_tree::{Mirror, diff, fits_in_one_frame};
use pikko_agent::computer::HelperError;
use pikko_agent::computer::pap::wire::{MAX_PRESS_WAIT_MS, MAX_WAIT_MS};
use pikko_agent::computer::pap::{PapRead, PapUpdate};

use super::desktop::{Desktop, View, strings_fit};
use crate::pikko::atspi::{AtspiRead, AtspiTree};

const CANT_READ: &str = "I couldn't read the screen.";

/// Reads the desktop for `req` and answers with frames. The shell's guard
/// was asked before (locked and shared screens are refused there); its
/// system prompt and protected surfaces are in `view`.
pub fn serve<R: AtspiRead>(
    desktop: &mut Desktop,
    tree: Option<&mut AtspiTree<R>>,
    view: &View,
    req: &PapRead,
) -> Result<PapUpdate, HelperError> {
    serve_into(desktop, tree, view, req, &mut StringTable::default())
}

/// As [`serve`], the frames of a read that keeps going on from `strings`,
/// its stream's table: a diff extends it, a snapshot starts it again.
pub fn serve_into<R: AtspiRead>(
    desktop: &mut Desktop,
    tree: Option<&mut AtspiTree<R>>,
    view: &View,
    req: &PapRead,
    strings: &mut StringTable,
) -> Result<PapUpdate, HelperError> {
    crate::pikko::atspi::take_wrapped_passwords();
    let built = if req.keep {
        desktop.build(tree, view, &req.scope, &req.shape)
    } else {
        desktop.look(tree, view, &req.scope, &req.shape)
    };
    let wrapped = crate::pikko::atspi::take_wrapped_passwords();
    if wrapped > 0 {
        // A count, never names: the live test reads it.
        eprintln!(
            "pap read: {wrapped} text field(s) around a password field; their text was not read"
        );
    }
    if built.hidden_unread > 0 {
        // Counts only, never names (Task 8 measures it).
        eprintln!(
            "pap read: {} window(s) hidden whole, not read completely{}",
            built.hidden_unread,
            if built.budget_spent {
                "; the read budget ran out"
            } else {
                ""
            }
        );
    }
    // The caps keep every string in the table; a string sent as ref 0 would
    // reach agentd as no name at all, so a tree that doesn't fit is a bug:
    // it is logged (a count) and never sent. No panic: this runs holding
    // the desktop's lock.
    if !strings_fit(&built.mirror) {
        eprintln!(
            "pap read: a tree of {} node(s) has more strings than one table holds; not sent",
            built.mirror.len()
        );
        return Err(HelperError::Failed(CANT_READ.into()));
    }
    let frames = if req.keep {
        frames(desktop, req.since, built.mirror, strings)
    } else {
        look_frames(built.mirror)
    };
    Ok(PapUpdate {
        frames,
        lasting: false,
    })
}

/// `m` as a snapshot in parts for a reader that keeps nothing (a pure look,
/// `PapRead::keep` false): no seqs taken, nothing kept. The seqs count up
/// from 1 and name no tree of the helper's.
pub fn look_frames(m: Mirror) -> Vec<Vec<u8>> {
    let mut strings = StringTable::default();
    let parts = m.to_snapshot(&mut strings);
    encode_parts(1, &parts)
}

/// `m` as frames for a reader at `since` (see the module docs) whose strings
/// are `strings`; `m` is kept.
pub fn frames(
    desktop: &mut Desktop,
    since: Option<u64>,
    m: Mirror,
    strings: &mut StringTable,
) -> Vec<Vec<u8>> {
    if let Some(base) = since {
        let d = desktop.kept(base).and_then(|old| {
            let d = diff(old, &m, strings);
            fits_in_one_frame(old, &m, &d).then_some(d)
        });
        if let Some(d) = d {
            let seq = desktop.take_seqs(1);
            let frame = encode_frame(seq, base, &Body::Diff(d));
            desktop.keep(seq, m);
            return vec![frame];
        }
    }
    let parts = m.to_snapshot(strings);
    let first = desktop.take_seqs(parts.len());
    let frames = encode_parts(first, &parts);
    let last = first.wrapping_add(parts.len().saturating_sub(1) as u64);
    desktop.keep(last, m);
    frames
}

/// `PapWait` (Task 28): waits for `cond` on the apps' own trees for at most
/// `timeout` (never past [`MAX_WAIT_MS`], or [`MAX_PRESS_WAIT_MS`] for the
/// student's press), watched by `watch`, and answers
/// once. A condition it can't watch is refused before it waits
/// (`wait::prepare`).
pub async fn serve_wait(
    desktop: &std::sync::Mutex<Desktop>,
    native: &super::sources::SharedSources,
    cond: &str,
    timeout: std::time::Duration,
    watch: &dyn super::wait::WaitWatch,
    limits: &super::wait::WaitLimits,
) -> Result<pap_tree::WaitOutcome, HelperError> {
    let cond = {
        let d = desktop.lock().unwrap_or_else(|e| e.into_inner());
        super::wait::prepare(&d, cond)?
    };
    // A wait for the student's own press waits for a person (Task 29 fix
    // round 1): its own, longer cap.
    let cap = if cond.waits_for_the_student() {
        MAX_PRESS_WAIT_MS
    } else {
        MAX_WAIT_MS
    };
    let most = std::time::Duration::from_millis(u64::from(cap));
    super::wait::wait(desktop, native, cond, timeout.min(most), watch, limits).await
}
