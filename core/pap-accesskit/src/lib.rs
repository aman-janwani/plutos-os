//! The Plutos Agent Protocol (PAP) for toolkits that speak AccessKit.
//!
//! A [`Provider`] takes the [`TreeUpdate`]s a toolkit already makes and sends
//! PAP frames: a snapshot first, then only the fields that changed, however
//! much of a node the toolkit sends again. An invoke comes back as an
//! [`accesskit::ActionRequest`].
//!
//! This is the part that needs no desktop. Frames go to a [`Transport`];
//! the one over Wayland (`plutos_agent_v1` and its ring) is not here yet.
//!
//! - **Ids.** PAP ids are the provider's own, from 1 on, and none is used
//!   twice, whatever the app does with its AccessKit ids.
//! - **Passwords.** A `PasswordInput` is secret, and so is everything inside
//!   it. A secret node is sent as secure, without what is in it, and the one
//!   text it has is its name: its own label, or that of a node which is not
//!   secret. No other node gets its words. That is so for the provider's
//!   life, by AccessKit id: when the app shows the password, moves the text
//!   elsewhere, or uses the id again for something harmless. After 100,000
//!   such nodes every node the provider hasn't seen before is secret. A
//!   password the app puts in a node that was never a password field or
//!   inside one can't be told from other text.
//! - **Risk.** AccessKit has none, and none is sent: PAP reads that as "not
//!   declared", and Plutos judges by its own rules alone, from the node's
//!   name. So a node that can be pressed is named by the words on it when it
//!   has no label; with a label, the label alone counts.
//! - **Broken updates.** Where AccessKit would panic, an update is an
//!   [`UpdateError`], the reader's tree becomes empty (what it showed no
//!   longer follows the app, so none of it may be pressed) and the next
//!   update has to be a whole tree.
//! - **Subtrees** (`TreeId` other than `ROOT`) are not sent; the node that
//!   holds one has no children.

mod actions;
mod roles;
mod update;

use std::collections::VecDeque;

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use pap_schema::{
    Body, Frame, Header, LONG_VALUE_BYTES, SCHEMA_VERSION, StringTable, encode_frame, pb,
};
use pap_tree::{Mirror, NodeValue, diff, fits_in_one_frame};

pub use roles::{ROLES, role};
pub use update::UpdateError;

/// Where a provider's frames go.
///
/// A provider has no clock and no thread: it sends only inside a call. So
/// when a frame is lost, it is the transport's side that has to act, or the
/// reader of an app that goes idle waits for good:
///
/// 1. **Hold what can wait.** A frame that is kept to be written later, in
///    order, is [`Taken`](Delivery::Taken). A snapshot's parts may be more
///    than a ring holds, so they have to wait for room rather than be lost.
/// 2. **Never lose an answer.** A `Body::InvokeResult` is sent once, and a
///    whole tree doesn't say it again: hold it, also when the frames around
///    it are dropped. (Were it lost, the reader could only ask again with the
///    same request id before the deadline: it then gets the same answer, and
///    the action doesn't run twice.)
/// 3. **After [`Lost`](Delivery::Lost), call [`Provider::resync`]** once there
///    is room, whether or not the app has anything new, and after `send` has
///    returned. If a frame of that is lost too, do it again.
pub trait Transport {
    /// Takes one encoded frame (header and body). Frames come in order.
    fn send(&mut self, frame: Vec<u8>) -> Delivery;
}

/// What became of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The reader gets it, now or later.
    Taken,
    /// It is gone. The provider drops the rest of what it was sending and
    /// makes the next tree it sends a whole one, but it sends none by itself:
    /// that takes the app's next update or [`Provider::resync`].
    Lost,
}

/// Answered invokes remembered, so that one that comes twice runs once.
const MAX_ANSWERED: usize = 256;

/// One surface's tree, from an AccessKit app to its reader.
pub struct Provider<T> {
    transport: T,
    /// Someone reads: only then is a tree built.
    active: bool,
    tree: update::Tree,
    /// What the reader holds, by the frames sent.
    sent: Mirror,
    strings: StringTable,
    /// The reader has no tree it can follow: the next thing sent is a whole
    /// one.
    fresh: bool,
    /// An update broke the tree, and no whole one has come since: the reader
    /// is to see nothing.
    broken: bool,
    /// The last frame's seq.
    seq: u64,
    /// Invokes answered before their deadline, and that deadline.
    answered: VecDeque<(u64, pb::InvokeResult)>,
}

impl<T: Transport> Provider<T> {
    /// A provider nobody reads yet.
    pub fn new(transport: T) -> Provider<T> {
        Provider {
            transport,
            active: false,
            tree: update::Tree::new(),
            sent: Mirror::new(),
            strings: StringTable::default(),
            fresh: true,
            broken: false,
            seq: 0,
            answered: VecDeque::new(),
        }
    }

    /// Someone starts to read (`observed(true)`): the app is asked for its
    /// whole tree. An app that has none yet sends it with its next
    /// [`update_if_active`](Self::update_if_active).
    pub fn activate(&mut self, app: &mut impl ActivationHandler) -> Result<(), UpdateError> {
        self.active = true;
        self.tree.clear();
        self.fresh = true;
        self.broken = false;
        match app.request_initial_tree() {
            Some(u) => self.update(u),
            None => Ok(()),
        }
    }

    /// Nobody reads any more: the tree goes, and no update is asked for.
    pub fn deactivate(&mut self) {
        self.active = false;
        self.tree.clear();
        self.sent = Mirror::new();
        self.fresh = true;
    }

    /// Asks `f` for an update if someone reads, and sends what it changes.
    pub fn update_if_active(&mut self, f: impl FnOnce() -> TreeUpdate) -> Result<(), UpdateError> {
        if self.active {
            self.update(f())
        } else {
            Ok(())
        }
    }

    /// How many of AccessKit's pixels one surface point has. AccessKit
    /// counts in the screen's own pixels, PAP in the surface's points, so a
    /// toolkit on a scaled display sets this.
    pub fn set_scale(&mut self, scale: f64) -> Result<(), UpdateError> {
        if !scale.is_finite() || scale <= 0.0 || scale == self.tree.scale {
            return Ok(());
        }
        self.tree.scale = scale;
        let done = self.publish();
        self.checked(done)
    }

    /// The reader lost track: it gets the whole tree again.
    pub fn resync(&mut self) -> Result<(), UpdateError> {
        self.fresh = true;
        let done = self.publish();
        self.checked(done)
    }

    /// The seq of the last frame sent: what the surface's next picture
    /// shows.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Runs an invoke and answers it. `now_unix_ms` is the wall clock's time,
    /// which the invoke's deadline is in.
    ///
    /// AccessKit doesn't say whether an action worked, or when: `DONE` means
    /// the app was asked, and `result_seq` is 0. What it changed comes with
    /// the app's next update.
    pub fn invoke(&mut self, inv: &pb::Invoke, now_unix_ms: u64, app: &mut impl ActionHandler) {
        self.answered
            .retain(|(deadline, _)| *deadline >= now_unix_ms);
        if let Some((_, r)) = self
            .answered
            .iter()
            .find(|(_, r)| r.request_id == inv.request_id)
        {
            let again = r.clone();
            return self.answer(again);
        }
        let asked = if inv.request_id == 0 {
            Err("Bad invoke.")
        } else if now_unix_ms > inv.deadline_unix_ms {
            Err("late")
        } else {
            let target = inv.node.filter(|_| self.active).and_then(|id| {
                let (key, node) = self.tree.find(id)?;
                Some((self.sent.node(id)?, key, node))
            });
            actions::request(inv, target)
        };
        let (status, message) = match asked {
            Ok(request) => {
                app.do_action(request);
                (pb::InvokeStatus::Done, None)
            }
            Err(why) => (pb::InvokeStatus::Refused, Some(why.to_owned())),
        };
        let result = pb::InvokeResult {
            request_id: inv.request_id,
            status: status as i32,
            message,
            ..pb::InvokeResult::default()
        };
        if inv.deadline_unix_ms >= now_unix_ms {
            if self.answered.len() >= MAX_ANSWERED {
                self.answered.pop_front();
            }
            self.answered
                .push_back((inv.deadline_unix_ms, result.clone()));
        }
        self.answer(result);
    }

    fn answer(&mut self, r: pb::InvokeResult) {
        // It changes no tree, so nothing can be wrong with it.
        let _ = self.send(vec![Body::InvokeResult(r)]);
    }

    fn update(&mut self, u: TreeUpdate) -> Result<(), UpdateError> {
        let done = self.tree.apply(u).and_then(|()| {
            self.broken = false;
            self.publish()
        });
        self.checked(done)
    }

    /// After an error the reader gets an empty tree, unless the error left
    /// the tree as it was.
    fn checked(&mut self, done: Result<(), UpdateError>) -> Result<(), UpdateError> {
        if let Err(e) = &done {
            if !matches!(e, UpdateError::NoTree | UpdateError::OtherTree) {
                self.tree.clear();
                self.fresh = true;
                self.broken = true;
            }
            if self.broken && self.fresh {
                // One empty node always fits.
                let _ = self.publish();
            }
        }
        done
    }

    /// Sends the tree as it is now: what changed, or all of it.
    fn publish(&mut self) -> Result<(), UpdateError> {
        if !self.active {
            return Ok(());
        }
        let new = match self.tree.mirror() {
            Some(m) => m,
            None if self.broken => self.tree.empty(),
            None => return Ok(()),
        };
        if !self.fresh {
            self.send_changes(&new)?;
        }
        if self.fresh {
            self.send_whole(&new)?;
        }
        Ok(())
    }

    /// Sends what changed, or sets `fresh` when that can't say it.
    fn send_changes(&mut self, new: &Mirror) -> Result<(), UpdateError> {
        // An edit of a text goes as the edit: an essay isn't sent again for
        // each letter.
        let mut edits = Vec::new();
        for n in new.iter() {
            if let Some(NodeValue::Text(to)) = &n.value
                && let Some(from) = self.sent.node(n.id).and_then(pap_tree::Node::value_text)
                && let Some(edit) = text_edit(n.id, from, to)
            {
                if edit.insert.len() > LONG_VALUE_BYTES {
                    // Only a snapshot has a way to cut it.
                    self.fresh = true;
                    return Ok(());
                }
                edits.push(Body::TextDelta(edit));
            }
        }
        self.send(edits)?;
        if self.fresh {
            return Ok(());
        }
        let d = diff(&self.sent, new, &mut self.strings);
        if !fits_in_one_frame(&self.sent, new, &d) {
            self.fresh = true;
        } else if d != pb::Diff::default() {
            self.send(vec![Body::Diff(d)])?;
        }
        Ok(())
    }

    fn send_whole(&mut self, new: &Mirror) -> Result<(), UpdateError> {
        let parts = new.to_snapshot(&mut self.strings);
        self.fresh = false;
        self.send(parts)
    }

    /// Sends `bodies` as the stream's next frames. Each is applied to the
    /// provider's copy of the reader's tree first, under the reader's own
    /// rules and limits: what it would refuse is not sent.
    fn send(&mut self, bodies: Vec<Body>) -> Result<(), UpdateError> {
        let mut frames = Vec::with_capacity(bodies.len());
        let mut seq = self.seq;
        for (i, body) in bodies.into_iter().enumerate() {
            // A snapshot starts over.
            let first = i == 0 && matches!(body, Body::Snapshot(_));
            let base_seq = if first { 0 } else { seq };
            seq += 1;
            let bytes = encode_frame(seq, base_seq, &body);
            let header = Header {
                version: SCHEMA_VERSION,
                kind: body.kind(),
                seq,
                base_seq,
                body_len: 0,
            };
            self.sent
                .apply(&Frame { header, body })
                .map_err(|e| UpdateError::TooBig(e.to_string()))?;
            frames.push(bytes);
        }
        self.seq = seq;
        for f in frames {
            if self.transport.send(f) == Delivery::Lost {
                self.fresh = true;
                break;
            }
        }
        Ok(())
    }
}

/// The edit that makes `from` into `to`, what they share at both ends left
/// out; `None` when they are the same. Counted in code points.
fn text_edit(node: u64, from: &str, to: &str) -> Option<pb::TextDelta> {
    if from == to {
        return None;
    }
    let shared = |mut a: std::str::Chars, mut b: std::str::Chars, back: bool| {
        std::iter::from_fn(move || {
            let (x, y) = if back {
                (a.next_back()?, b.next_back()?)
            } else {
                (a.next()?, b.next()?)
            };
            (x == y).then_some(x.len_utf8())
        })
        .sum::<usize>()
    };
    let start = shared(from.chars(), to.chars(), false);
    let (from_rest, to_rest) = (&from[start..], &to[start..]);
    let end = shared(from_rest.chars(), to_rest.chars(), true);
    let count = |s: &str| u32::try_from(s.chars().count()).unwrap_or(u32::MAX);
    Some(pb::TextDelta {
        node,
        start: count(&from[..start]),
        delete_len: count(&from_rest[..from_rest.len() - end]),
        insert: to_rest[..to_rest.len() - end].to_owned(),
    })
}
