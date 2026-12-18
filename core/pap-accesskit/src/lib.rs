//! The Plutos Agent Protocol (PAP) for toolkits that speak AccessKit.
//!
//! A [`Provider`] takes the [`TreeUpdate`]s a toolkit already makes and sends
//! PAP frames: a snapshot first, then only the fields that changed, however
//! much of a node the toolkit sends again. An invoke comes back as an
//! [`accesskit::ActionRequest`].
//!
//! A [`Provider`] needs no desktop: its frames go to a [`Transport`]. On
//! Linux, `PapAdapter` puts them on a window's `plutos_agent_v1` ring, as
//! AccessKit's own adapters put a tree on the platform's accessibility bus.
//!
//! - **Followed all the time.** AccessKit's adapters ask the app for updates
//!   only while a reader is there. A provider asks always, keeps the tree,
//!   and builds and sends nothing while nobody reads. Otherwise a password
//!   field made and then shown while nobody read would come to the first
//!   reader as a plain field. What it costs the app is building the updates;
//!   the provider's part is a walk of the tree per update.
//! - **Answers.** An answer names the frame that shows what the request did
//!   (`result_seq`), so it goes with the app's first update after the app
//!   took the request. A provider runs the request at once and waits for
//!   that update (at most [`ANSWER_HOLD_MS`], never past the deadline); one
//!   that is [deferred](Provider::set_deferred), as `PapAdapter`'s are,
//!   keeps the request until the app takes it on its own thread
//!   ([`Provider::deliver`]), and refuses it `late` if the app never does.
//! - **A busy transport.** While a whole tree waits for room, changes are
//!   not queued behind it: the provider waits, and then sends one change to
//!   where the app is ([`Provider::catch_up`]).
//! - **The app's own verbs.** AccessKit has no word for them: an app that
//!   wants PAP's dotted verbs describes them with [`Provider::set_verbs`]
//!   and runs them in a [`VerbHandler`].
//! - **Ids.** PAP ids are the provider's own, from 1 on, and none is used
//!   twice, whatever the app does with its AccessKit ids.
//! - **Passwords.** A `PasswordInput` is secret, and so is everything inside
//!   it. A secret node is sent as secure, without what is in it, and the one
//!   text it has is its name: its own label, or that of a node which is not
//!   secret. A node that was a password field itself also has its key (its
//!   author id, the app's name for it). No other node gets its words. That is so for the provider's
//!   life, by AccessKit id: when the app shows the password, moves the text
//!   elsewhere, or uses the id again for something harmless. After 100,000
//!   such nodes every node the provider hasn't seen before is secret. A
//!   password the app puts in a node that was never a password field or
//!   inside one can't be told from other text.
//! - **Risk.** AccessKit has none, and none is sent: PAP reads that as "not
//!   declared", and Plutos judges by its own rules alone, from the node's
//!   name. So a node that can be pressed is named by the words on it when it
//!   has no label; with a label, the label alone counts.
//! - **Size.** The reader takes 100,000 nodes; text runs and hidden nodes
//!   are not sent, so they don't count. Four of the app's nodes per node the
//!   reader takes are looked at, no more.
//! - **Broken updates.** Where AccessKit would panic, an update is an
//!   [`UpdateError`], the reader's tree becomes empty (what it showed no
//!   longer follows the app, so none of it may be pressed) and the next
//!   update has to be a whole tree.
//! - **Subtrees** (`TreeId` other than `ROOT`) are not sent; the node that
//!   holds one has no children.

mod actions;
#[cfg(target_os = "linux")]
mod ring;
mod roles;
mod update;
#[cfg(target_os = "linux")]
mod wayland;

use std::collections::VecDeque;

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use pap_schema::{
    Body, Frame, Header, LONG_VALUE_BYTES, SCHEMA_VERSION, StringTable, encode_frame, pb,
};
use pap_tree::{Mirror, NodeValue, diff, fits_in_one_frame};

#[cfg(target_os = "linux")]
pub use ring::RingTransport;
pub use roles::{ROLES, role};
pub use update::{MAX_APP_NODES, UpdateError};
#[cfg(target_os = "linux")]
pub use wayland::{MAX_RETRY, MIN_RETRY, PapAdapter, RETRY, RING_BYTES_VAR};

/// Where a provider's frames go.
///
/// A provider has no thread: it sends only inside a call. So when a frame is
/// lost, it is the transport's side that has to act, or the reader of an
/// app that goes idle waits for good:
///
/// 1. **Hold what can wait.** A frame that is kept to be written later, in
///    order, is [`Taken`](Delivery::Taken). A whole tree's parts may be more
///    than a ring holds, so [`Carry::Part`] has to wait for room rather than
///    be lost.
/// 2. **Never lose an answer.** A [`Carry::Answer`] is sent once, and a whole
///    tree doesn't say it again. If it goes with the frames around it, give
///    it back with [`Provider::resend_answer`] after the resync below.
///    (Were it lost, the reader could only ask again with the same request
///    id before the deadline: it then gets the same answer, and the action
///    doesn't run twice.)
/// 3. **After [`Lost`](Delivery::Lost), call [`Provider::resync`]**, whether
///    or not the app has anything new, and after `send` has returned. If a
///    frame of that is lost too, do it again.
///
/// [`RingTransport`] does 1 itself; `PapAdapter` does 2 and 3.
pub trait Transport {
    /// Takes one encoded frame (header and body). Frames come in order.
    fn send(&mut self, frame: Vec<u8>, carry: Carry) -> Delivery;

    /// Whether a change sent now would go without waiting behind earlier
    /// frames. While it would not, the provider holds its changes back
    /// (see [`Provider::catch_up`]).
    fn ready(&self) -> bool {
        true
    }
}

/// How a frame may travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    /// A part of a whole tree: a snapshot part, or a text delta between two.
    /// It waits for room.
    Part,
    /// An invoke's answer. It waits for room.
    Answer,
    /// A change: a diff, or a text delta after a whole tree. It may be lost.
    Change,
}

/// Runs the app's own verbs (see [`Provider::set_verbs`]).
pub trait VerbHandler {
    /// Runs the verb with the dotted id `verb`. `params` hold one value of
    /// the declared kind for each declared param, and no others. Like
    /// AccessKit's `do_action`, it says nothing back: what the verb changed
    /// comes with the app's next update.
    fn do_verb(&mut self, verb: &str, params: &[pb::ParamValue]);
}

/// The verbs of an app that has none.
pub struct NoVerbs;

impl VerbHandler for NoVerbs {
    fn do_verb(&mut self, _: &str, _: &[pb::ParamValue]) {}
}

/// How long an answer waits for the app's next update, at most (ms). An app
/// that draws at all updates within a frame or two of doing what it was
/// asked; an action that changes nothing is answered after this time.
pub const ANSWER_HOLD_MS: u64 = 250;
/// The least [`Provider::set_answer_hold`] takes (ms).
pub const MIN_ANSWER_HOLD_MS: u64 = 10;
/// The most [`Provider::set_answer_hold`] takes (ms): an invoke's deadline is
/// about 2 s.
pub const MAX_ANSWER_HOLD_MS: u64 = 2_000;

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

/// An invoke whose answer waits: for the app to take it, then for the tree
/// that shows what it did.
struct Held {
    result: pb::InvokeResult,
    deadline: u64,
    /// When it goes without that tree (or, not taken, is refused).
    until: u64,
    /// `tree_seq` when the app took it.
    since: u64,
    /// The request, until the app takes it (a deferred provider's).
    run: Option<Run>,
    /// An update came after the app took it; its changes wait for room.
    updated: bool,
}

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
    /// The seq of the last frame that changed the reader's tree.
    tree_seq: u64,
    /// Invokes answered before their deadline, and that deadline.
    answered: VecDeque<(u64, pb::InvokeResult)>,
    /// Invokes whose answer waits.
    held: Vec<Held>,
    hold_ms: u64,
    /// The app's own verbs.
    verbs: Vec<pap_tree::Action>,
    /// Requests wait for [`Provider::deliver`].
    deferred: bool,
    /// Changes wait for the transport (see [`Provider::catch_up`]).
    dirty: bool,
    /// Answers name the frame that shows what they did.
    name_frames: bool,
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
            tree_seq: 0,
            answered: VecDeque::new(),
            held: Vec::new(),
            hold_ms: ANSWER_HOLD_MS,
            verbs: Vec::new(),
            deferred: false,
            dirty: false,
            name_frames: true,
        }
    }

    /// Whether an answer names the frame that shows what it did (on by
    /// default). An app whose handlers only queue the request for a later
    /// frame (as some immediate-mode toolkits do) can't say which frame
    /// that is: it turns this off, and its answers are `DONE` with
    /// `result_seq` 0, "answered, frame unknown".
    pub fn set_answers_name_frames(&mut self, on: bool) {
        self.name_frames = on;
    }

    /// Whether requests wait for the app to take them on its own thread
    /// ([`deliver`](Self::deliver)) instead of going to its handlers at once,
    /// from inside [`invoke_with`](Self::invoke_with).
    pub fn set_deferred(&mut self, on: bool) {
        self.deferred = on;
    }

    /// Hands the app the requests that wait for it, and asks nothing for
    /// those past their deadline: they are refused `late`. Call it on the
    /// app's thread just before [`update_if_active`](Self::update_if_active):
    /// what the handlers do there is what that update shows, and the
    /// answers go with it.
    pub fn deliver(
        &mut self,
        now_unix_ms: u64,
        app: &mut (impl ActionHandler + ?Sized),
        verbs: &mut (impl VerbHandler + ?Sized),
    ) {
        let mut late = Vec::new();
        for h in &mut self.held {
            let Some(run) = h.run.take() else {
                continue;
            };
            if now_unix_ms > h.deadline {
                late.push(h.result.request_id);
                continue;
            }
            run_request(run, &mut *app, &mut *verbs);
            h.since = self.tree_seq;
            // From now it waits for the app's update, as an answer to a
            // request run at once does.
            h.until = now_unix_ms.saturating_add(self.hold_ms).min(h.deadline);
        }
        for id in late {
            self.refuse_held(id, "late");
        }
    }

    /// Sends the changes that waited while the transport was busy, once it
    /// is not, and the answers that wait for them. Call it when the
    /// transport has made room.
    pub fn catch_up(&mut self) -> Result<(), UpdateError> {
        if !self.dirty || !self.transport.ready() {
            return Ok(());
        }
        let done = self.publish();
        let done = self.checked(done);
        if !self.dirty {
            self.release(|h| h.updated);
        }
        done
    }

    /// Whether the next thing sent is a whole tree: the reader has none it
    /// can follow.
    pub fn needs_whole(&self) -> bool {
        self.fresh
    }

    /// Whether requests wait for the app to take them
    /// ([`deliver`](Self::deliver)).
    pub fn has_requests(&self) -> bool {
        self.held.iter().any(|h| h.run.is_some())
    }

    /// Asks the app for its whole tree now, if the provider has none, before
    /// anybody reads: from then on it knows each password field the app
    /// makes (see the crate docs). An app that has no tree to give sends it
    /// with its next [`update_if_active`](Self::update_if_active).
    pub fn start(
        &mut self,
        app: &mut (impl ActivationHandler + ?Sized),
    ) -> Result<(), UpdateError> {
        if self.tree.has_tree() {
            return Ok(());
        }
        match app.request_initial_tree() {
            Some(u) => self.update(u),
            None => Ok(()),
        }
    }

    /// Someone starts to read (`observed(true)`): the reader gets the whole
    /// tree. The app is asked for it afresh; an app that has none to give
    /// leaves the one kept.
    pub fn activate(
        &mut self,
        app: &mut (impl ActivationHandler + ?Sized),
    ) -> Result<(), UpdateError> {
        self.active = true;
        self.fresh = true;
        match app.request_initial_tree() {
            Some(u) => self.update(u),
            None => {
                let done = self.publish();
                self.checked(done)
            }
        }
    }

    /// Nobody reads any more: nothing is sent until someone does, and no
    /// answer that waits is sent. The tree is still kept.
    pub fn deactivate(&mut self) {
        self.active = false;
        self.sent = Mirror::new();
        self.fresh = true;
        self.dirty = false;
        self.held.clear();
    }

    /// Whether someone reads.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Asks `f` for an update, keeps it, and sends what it changes if
    /// someone reads. Unlike AccessKit's own adapters, this asks whether or
    /// not anyone reads (see the crate docs).
    pub fn update_if_active(&mut self, f: impl FnOnce() -> TreeUpdate) -> Result<(), UpdateError> {
        let done = self.update(f());
        // What the app did when asked shows now, if at all.
        for h in self.held.iter_mut().filter(|h| h.run.is_none()) {
            h.updated = true;
        }
        if !self.dirty {
            self.release(|h| h.updated);
        }
        done
    }

    /// The app's own verbs, which the reader sees with the tree. Each needs
    /// an index from 100 on that no other verb ever had, a dotted id (such
    /// as `doc.export_pdf`) and params of kinds PAP knows; other verbs are
    /// left out. An invoke of one goes to the [`VerbHandler`] given to
    /// [`invoke_with`](Self::invoke_with), without a node.
    pub fn set_verbs(&mut self, verbs: Vec<pap_tree::Action>) -> Result<(), UpdateError> {
        let ok: Vec<pap_tree::Action> = verbs.into_iter().filter(actions::verb_ok).collect();
        // An index two verbs claim names neither.
        self.verbs = ok
            .iter()
            .filter(|a| ok.iter().filter(|b| b.index == a.index).count() == 1)
            .cloned()
            .collect();
        let done = self.publish();
        self.checked(done)
    }

    /// How long an answer waits for the app's next update, at most, in ms
    /// ([`ANSWER_HOLD_MS`] unless set, from [`MIN_ANSWER_HOLD_MS`] to
    /// [`MAX_ANSWER_HOLD_MS`]).
    pub fn set_answer_hold(&mut self, ms: u64) {
        self.hold_ms = ms.clamp(MIN_ANSWER_HOLD_MS, MAX_ANSWER_HOLD_MS);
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

    /// The transport.
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// The transport, to change.
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// [`invoke_with`](Self::invoke_with) for an app without verbs of its
    /// own.
    pub fn invoke(
        &mut self,
        inv: &pb::Invoke,
        now_unix_ms: u64,
        app: &mut (impl ActionHandler + ?Sized),
    ) {
        self.invoke_with(inv, now_unix_ms, app, &mut NoVerbs);
    }

    /// Runs an invoke and answers it. `now_unix_ms` is the wall clock's time,
    /// which the invoke's deadline is in.
    ///
    /// AccessKit doesn't say whether an action worked: `DONE` means the app
    /// was asked. The answer waits for the app's next update after it took
    /// the request, and its `result_seq` is the last frame that update sent,
    /// or 0 if it sent none or none came in time (see [`poll`](Self::poll)).
    /// A deferred provider's handlers are not called here but in
    /// [`deliver`](Self::deliver). A refusal goes at once.
    pub fn invoke_with(
        &mut self,
        inv: &pb::Invoke,
        now_unix_ms: u64,
        app: &mut (impl ActionHandler + ?Sized),
        verbs: &mut (impl VerbHandler + ?Sized),
    ) {
        self.answered
            .retain(|(deadline, _)| *deadline >= now_unix_ms);
        if inv.request_id != 0
            && self
                .held
                .iter()
                .any(|h| h.result.request_id == inv.request_id)
        {
            // It ran: its answer comes.
            return;
        }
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
        } else if inv.action >= actions::FIRST_APP_VERB {
            // Like a node's verbs, the app's run only for a reader.
            if self.active {
                actions::verb(inv, &self.verbs)
                    .map(|id| Run::Verb(id.to_owned(), inv.params.clone()))
            } else {
                Err("It can't do that.")
            }
        } else {
            let target = inv.node.filter(|_| self.active).and_then(|id| {
                let (key, node) = self.tree.find(id)?;
                Some((self.sent.node(id)?, key, node))
            });
            actions::request(inv, target).map(Run::Action)
        };
        let mut result = pb::InvokeResult {
            request_id: inv.request_id,
            ..pb::InvokeResult::default()
        };
        match asked {
            Ok(run) => {
                result.status = pb::InvokeStatus::Done as i32;
                let (run, until) = if self.deferred {
                    // It waits for the app up to its deadline.
                    (Some(run), inv.deadline_unix_ms)
                } else {
                    run_request(run, app, verbs);
                    let until = now_unix_ms
                        .saturating_add(self.hold_ms)
                        .min(inv.deadline_unix_ms);
                    (None, until)
                };
                self.held.push(Held {
                    result,
                    deadline: inv.deadline_unix_ms,
                    until,
                    since: self.tree_seq,
                    run,
                    updated: false,
                });
            }
            Err(why) => {
                result.status = pb::InvokeStatus::Refused as i32;
                result.message = Some(why.to_owned());
                if inv.deadline_unix_ms >= now_unix_ms {
                    self.remember(inv.deadline_unix_ms, result.clone());
                }
                self.answer(result);
            }
        }
    }

    /// Answers the invokes whose answer has waited its time for the app's
    /// next update, and refuses `late` those the app never took. Changes
    /// that were held back go first if the transport has room, so that an
    /// answer can name them; if it hasn't, the answer names no frame.
    /// Returns when to call again (Unix ms), while one waits.
    pub fn poll(&mut self, now_unix_ms: u64) -> Option<u64> {
        let due = |h: &Held| h.until <= now_unix_ms;
        let never: Vec<u64> = self
            .held
            .iter()
            .filter(|&h| h.run.is_some() && due(h))
            .map(|h| h.result.request_id)
            .collect();
        for id in never {
            self.refuse_held(id, "late");
        }
        if self.dirty && self.held.iter().any(due) {
            // Only if the transport has room: a change never waits behind a
            // whole tree. If it stays held back, the answer goes without
            // naming a frame.
            let done = self.publish();
            let _ = self.checked(done);
        }
        self.release(due);
        self.held.iter().map(|h| h.until).min()
    }

    /// Sends again an answer the transport lost (see [`Transport`]), after
    /// [`resync`](Self::resync): one that named a frame now names the last
    /// frame of the tree, which shows it.
    pub fn resend_answer(&mut self, mut r: pb::InvokeResult) {
        if !self.active {
            return;
        }
        if r.result_seq != 0 {
            r.result_seq = self.tree_seq;
        }
        self.answer(r);
    }

    /// Refuses a waiting invoke the app never took.
    fn refuse_held(&mut self, request_id: u64, why: &str) {
        let Some(i) = self
            .held
            .iter()
            .position(|h| h.result.request_id == request_id)
        else {
            return;
        };
        let h = self.held.remove(i);
        let mut r = h.result;
        r.status = pb::InvokeStatus::Refused as i32;
        r.message = Some(why.to_owned());
        r.result_seq = 0;
        self.remember(h.deadline, r.clone());
        self.answer(r);
    }

    /// Answers the waiting invokes the app took that `due` picks.
    fn release(&mut self, due: impl Fn(&Held) -> bool) {
        if self.held.is_empty() {
            return;
        }
        let (go, keep): (Vec<Held>, Vec<Held>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|h| h.run.is_none() && due(h));
        self.held = keep;
        for mut h in go {
            // Changes held back: no frame sent shows it for sure.
            if self.name_frames && !self.dirty && self.tree_seq > h.since {
                h.result.result_seq = self.tree_seq;
            }
            self.remember(h.deadline, h.result.clone());
            self.answer(h.result);
        }
    }

    fn remember(&mut self, deadline: u64, r: pb::InvokeResult) {
        if self.answered.len() >= MAX_ANSWERED {
            self.answered.pop_front();
        }
        self.answered.push_back((deadline, r));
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

    /// Sends the tree as it is now: what changed, or all of it. Changes wait
    /// while the transport is busy (see [`catch_up`](Self::catch_up)); a
    /// whole tree never does.
    fn publish(&mut self) -> Result<(), UpdateError> {
        if self.active && !self.fresh && !self.transport.ready() {
            self.dirty = true;
            return Ok(());
        }
        self.publish_now()
    }

    /// [`publish`](Self::publish), busy transport or not.
    fn publish_now(&mut self) -> Result<(), UpdateError> {
        self.dirty = false;
        if !self.active {
            return Ok(());
        }
        let mut new = match self.tree.mirror()? {
            Some(m) => m,
            None if self.broken => self.tree.empty(),
            None => return Ok(()),
        };
        new.set_actions(self.verbs.clone());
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
        let (mut seq, mut tree_seq) = (self.seq, self.tree_seq);
        let mut in_parts = false;
        for (i, body) in bodies.into_iter().enumerate() {
            // A snapshot starts over.
            let first = i == 0 && matches!(body, Body::Snapshot(_));
            let base_seq = if first { 0 } else { seq };
            seq += 1;
            let carry = match &body {
                Body::Snapshot(s) => {
                    in_parts = s.more;
                    Carry::Part
                }
                Body::InvokeResult(_) => Carry::Answer,
                _ if in_parts => Carry::Part,
                _ => Carry::Change,
            };
            if carry != Carry::Answer {
                tree_seq = seq;
            }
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
            frames.push((bytes, carry));
        }
        (self.seq, self.tree_seq) = (seq, tree_seq);
        for (f, carry) in frames {
            if self.transport.send(f, carry) == Delivery::Lost {
                self.fresh = true;
                break;
            }
        }
        Ok(())
    }
}

/// What an invoke runs.
enum Run {
    Action(accesskit::ActionRequest),
    Verb(String, Vec<pb::ParamValue>),
}

fn run_request(
    run: Run,
    app: &mut (impl ActionHandler + ?Sized),
    verbs: &mut (impl VerbHandler + ?Sized),
) {
    match run {
        Run::Action(request) => app.do_action(request),
        Run::Verb(id, params) => verbs.do_verb(&id, &params),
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
