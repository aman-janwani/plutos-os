//! The one place actions run: policy, approval, snapshot, apply, history.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use uuid::Uuid;

use crate::events::EventHub;
use crate::ipc::{ChangeKind, Response, Settled};
use crate::tier::{Policy, PolicyError, Tier, stricter};
use crate::tool::{ActionPlan, Outcome, Registry, ToolCall, ToolContext};
use crate::undo::{Snapshot, SnapshotKind, UndoStore};

/// The most a settled approval's `result` may weigh on the wire; bigger ones
/// are dropped whole rather than cut mid-JSON.
const RESULT_LIMIT: usize = 4096;

#[derive(Debug, Clone)]
pub enum Submit {
    /// Ran straight away. `change_id` is set when the change can be put back.
    Done {
        outcome: Outcome,
        change_id: Option<Uuid>,
    },
    NeedsApproval {
        id: Uuid,
        plan: ActionPlan,
    },
    Refused(String),
}

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("That request isn't waiting any more, so nothing was changed.")]
    UnknownApproval,
    #[error("That request ran out of time, so nothing was changed. Please ask again.")]
    Expired,
    #[error("I couldn't save a way to undo this first, so nothing was changed.")]
    UndoUnavailable(String),
    #[error("That action isn't allowed any more, so nothing was changed.")]
    NotAllowed,
    #[error("{0}")]
    Tool(String),
    #[error("There's nothing to put back.")]
    NothingToUndo,
    #[error("I couldn't put that back: {0}")]
    UndoFailed(String),
    #[error("That was already put back.")]
    AlreadyUndone,
    #[error("That change can't be put back any more.")]
    UnknownChange,
    #[error("I'm already putting that back.")]
    UndoInProgress,
    #[error(
        "That change can't be put back on its own, because newer system changes were made after it. Put those back first."
    )]
    NewerSystemChanges,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub at: SystemTime,
    pub summary: String,
    pub snapshot: Option<Snapshot>,
    /// Names this change, so Undo can target it. Every recorded change has one;
    /// entries rebuilt from disk get a fresh one at load.
    pub change_id: Uuid,
    pub kind: ChangeKind,
    /// Who asked, when it was a phone (its name). `None` for the person at the computer.
    pub by: Option<String>,
}

impl HistoryEntry {
    /// The change id a client may use to put this back, if it can be.
    pub fn undo_id(&self) -> Option<Uuid> {
        self.snapshot.as_ref().map(|_| self.change_id)
    }
}

/// How long a change that runs without asking waits to read the previous value.
const SETTING_READ_TIMEOUT: Duration = Duration::from_secs(1);

/// Settings that just change a value which can be read back first. Only these
/// get a restore point before a change that runs without asking.
fn is_simple_setting(action: &str) -> bool {
    action.starts_with("display.") || action.starts_with("audio.")
}

/// True while a system restore point is being restored.
fn system_restore_running(history: &[HistoryEntry], restoring: &HashSet<String>) -> bool {
    history
        .iter()
        .filter_map(|h| h.snapshot.as_ref())
        .any(|s| matches!(s.kind, SnapshotKind::System) && restoring.contains(&s.id))
}

/// True when `snap` is a remembered setting and a restore point of the same
/// setting is being restored right now.
fn same_setting_restoring(
    history: &[HistoryEntry],
    restoring: &HashSet<String>,
    snap: &Snapshot,
) -> bool {
    let SnapshotKind::Setting { key, .. } = &snap.kind else {
        return false;
    };
    history.iter().filter_map(|h| h.snapshot.as_ref()).any(|s| {
        restoring.contains(&s.id)
            && matches!(&s.kind, SnapshotKind::Setting { key: k, .. } if k == key)
    })
}

/// What a change touched: its restore point says so when there is one;
/// otherwise the action does (files moved by cleanup, settings, or else the system).
fn change_kind(action: &str, snapshot: Option<&Snapshot>) -> ChangeKind {
    match snapshot.map(|s| &s.kind) {
        Some(
            SnapshotKind::Files { .. }
            | SnapshotKind::Created { .. }
            | SnapshotKind::MadeApp { .. },
        ) => ChangeKind::Files,
        Some(SnapshotKind::Setting { .. }) => ChangeKind::Setting,
        Some(SnapshotKind::System | SnapshotKind::SourceApp { .. }) => ChangeKind::System,
        None if action == "storage.delete" => ChangeKind::Files,
        None if action.starts_with("display.") || action.starts_with("audio.") => {
            ChangeKind::Setting
        }
        None => ChangeKind::System,
    }
}

/// A restore point claimed in `restoring`. The claim goes when this value
/// does, even if the undo that made it is dropped half way (a client hanging
/// up, a timeout, a `select!`), so nothing is ever left blocked.
struct Claim<'a> {
    restoring: &'a Mutex<HashSet<String>>,
    id: String,
}

impl<'a> Claim<'a> {
    /// Call with the `restoring` lock held, as `held`.
    fn take(restoring: &'a Mutex<HashSet<String>>, held: &mut HashSet<String>, id: &str) -> Self {
        held.insert(id.to_string());
        Claim {
            restoring,
            id: id.to_string(),
        }
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.restoring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

/// What is waiting for a yes. Approvals belong to the executor, never to the
/// connection that raised them: an app's `Invoke` on one connection can be
/// answered with `Approve` or `Decline` on another (the shell's).
struct Pending {
    call: ToolCall,
    /// The stricter action this call raised itself to, if any.
    raised: Option<&'static str>,
    plan: ActionPlan,
    created: Instant,
    /// The phone that asked for it, if one did.
    asked_by: Option<String>,
}

pub struct Executor {
    policy: Mutex<Policy>,
    registry: Registry,
    undo: Box<dyn UndoStore>,
    pending: Mutex<HashMap<Uuid, Pending>>,
    history: Mutex<Vec<HistoryEntry>>,
    undone: Mutex<HashSet<String>>,
    /// Restore points that can never be used again.
    unrecoverable: Mutex<HashSet<String>>,
    /// Restore points being restored right now, so two undos can't pick the same one.
    restoring: Mutex<HashSet<String>>,
    ttl: Duration,
    /// The time source for expiry; tests replace it.
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    /// Where changes made and put back are announced.
    events: Arc<EventHub>,
}

impl Executor {
    pub fn new(policy: Policy, registry: Registry, undo: Box<dyn UndoStore>) -> Self {
        Executor {
            policy: Mutex::new(policy),
            registry,
            undo,
            pending: Mutex::new(HashMap::new()),
            history: Mutex::new(Vec::new()),
            undone: Mutex::new(HashSet::new()),
            unrecoverable: Mutex::new(HashSet::new()),
            restoring: Mutex::new(HashSet::new()),
            ttl: Duration::from_secs(10 * 60),
            clock: Arc::new(Instant::now),
            events: Arc::new(EventHub::new()),
        }
    }

    /// Where this executor announces changes. A `Service` publishes its own
    /// events here too (see `Service::new`).
    pub fn events(&self) -> Arc<EventHub> {
        self.events.clone()
    }

    /// True while damaged settings make every action ask first.
    pub fn is_safe_mode(&self) -> bool {
        self.policy.lock().unwrap().is_safe_mode()
    }

    pub fn with_approval_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Replaces the time source used for approval expiry (for tests).
    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> Instant + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    fn now(&self) -> Instant {
        (self.clock)()
    }

    fn settled(
        &self,
        id: Uuid,
        how: Settled,
        message: String,
        result: Option<Value>,
        change_id: Option<Uuid>,
    ) {
        self.events.publish(Response::ApprovalSettled {
            id,
            how,
            message,
            result,
            change_id,
        });
        // Whoever else is looking at this question (a phone) can put it away.
        self.events.publish(Response::QuestionClosed { id, how });
    }

    pub fn tool_schemas(&self) -> Vec<Value> {
        self.registry.schemas()
    }

    /// Adds undo history rebuilt from disk after a restart (oldest first).
    pub fn load_history(&self, entries: Vec<(String, std::time::SystemTime, Snapshot)>) {
        let mut history = self.history.lock().unwrap();
        let mut loaded: Vec<HistoryEntry> = entries
            .into_iter()
            .map(|(summary, at, snap)| HistoryEntry {
                at,
                summary,
                kind: change_kind("", Some(&snap)),
                snapshot: Some(snap),
                change_id: Uuid::new_v4(),
                by: None,
            })
            .collect();
        loaded.append(&mut history);
        loaded.sort_by_key(|h| h.at);
        *history = loaded;
    }

    /// After something was permanently removed, restore points whose files are
    /// gone are marked as unusable.
    fn mark_gone_snapshots(&self) {
        let gone: Vec<String> = self
            .history
            .lock()
            .unwrap()
            .iter()
            .filter_map(|h| h.snapshot.as_ref())
            .filter(|s| crate::undo::files_gone(s))
            .map(|s| s.id.clone())
            .collect();
        self.unrecoverable.lock().unwrap().extend(gone);
    }

    /// Approvals still waiting for an answer (expired ones don't count).
    pub fn pending_count(&self) -> usize {
        self.purge_expired();
        self.pending.lock().unwrap().len()
    }

    /// Drops approvals that ran out of time and tells subscribers. The daemon
    /// calls this on a timer so an app learns even when nothing else happens.
    pub fn sweep_expired(&self) {
        self.purge_expired();
    }

    fn purge_expired(&self) {
        let (ttl, now) = (self.ttl, self.now());
        let gone: Vec<Uuid> = {
            let mut pending = self.pending.lock().unwrap();
            let ids: Vec<Uuid> = pending
                .iter()
                .filter(|(_, p)| now.saturating_duration_since(p.created) > ttl)
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                pending.remove(id);
            }
            ids
        };
        for id in gone {
            self.settled(
                id,
                Settled::Expired,
                ExecError::Expired.to_string(),
                None,
                None,
            );
        }
    }

    /// True when a tool with this name is registered.
    /// The tool call waiting for a yes under this id, if it is still waiting.
    pub fn pending_call(&self, id: Uuid) -> Option<ToolCall> {
        self.pending
            .lock()
            .unwrap()
            .get(&id)
            .map(|p| p.call.clone())
    }

    /// The question waiting under this id, as the person is asked it.
    pub fn pending_question(&self, id: Uuid) -> Option<crate::ipc::PendingQuestion> {
        self.purge_expired();
        self.pending
            .lock()
            .unwrap()
            .get(&id)
            .map(|p| crate::ipc::PendingQuestion {
                id,
                summary: p.plan.summary.clone(),
                details: p.plan.details.clone(),
                approve_label: p.plan.approve_label.clone(),
                place: None,
            })
    }

    pub fn has_tool(&self, tool: &str) -> bool {
        self.registry.get(tool).is_some()
    }

    pub fn reads_untrusted(&self, tool: &str) -> bool {
        self.registry
            .get(tool)
            .map(|t| t.reads_untrusted())
            .unwrap_or(false)
    }

    pub fn tiers(&self) -> Vec<(String, Tier)> {
        self.policy.lock().unwrap().listing()
    }

    pub fn set_tier(&self, action: &str, tier: Tier) -> Result<String, PolicyError> {
        let mut p = self.policy.lock().unwrap();
        p.set(action, tier)?;
        Ok(p.to_toml())
    }

    pub fn clear_safe_mode(&self) -> String {
        let mut p = self.policy.lock().unwrap();
        p.clear_safe_mode();
        p.to_toml()
    }

    pub async fn submit(&self, call: ToolCall, tainted: bool) -> Submit {
        self.submit_with(call, tainted, &ToolContext::default())
            .await
    }

    /// Like [`submit`](Self::submit), telling the tool what it may need to know
    /// about this call (see [`ToolContext`]).
    pub async fn submit_with(&self, call: ToolCall, tainted: bool, ctx: &ToolContext) -> Submit {
        self.purge_expired();
        let Some(tool) = self.registry.get(&call.tool) else {
            return Submit::Refused("I don't know how to do that.".into());
        };
        let raised = tool.raise_action(&call.args, ctx);
        let mut tier = {
            let policy = self.policy.lock().unwrap();
            let base = policy.tier_for(tool.action());
            raised.map_or(base, |r| stricter(base, policy.tier_for(r)))
        };
        match tier {
            Tier::UserOnly => {
                return Submit::Refused("That's something only you can do, so I won't.".into());
            }
            Tier::Off => {
                return Submit::Refused("That's turned off in your settings.".into());
            }
            // Anything proposed after reading untrusted content needs a yes.
            Tier::JustDoesIt if tainted => tier = Tier::AsksFirst,
            _ => {}
        }
        let plan = match tool.plan(&call.args).await {
            Ok(p) => p,
            Err(e) => return Submit::Refused(e.to_string()),
        };
        // A read-only tool changes nothing: no yes, no snapshot, no change record.
        if tool.read_only() {
            return match tool.apply(&plan, &call.args).await {
                Ok(outcome) => Submit::Done {
                    outcome,
                    change_id: None,
                },
                Err(e) => Submit::Refused(e.to_string()),
            };
        }
        // Whatever the policy says, a change that needs an undo path is never silent.
        if tier == Tier::JustDoesIt && (plan.needs_undo || tool.irreversible()) {
            tier = Tier::AsksFirst;
        }
        if tier == Tier::JustDoesIt {
            // A simple setting remembers its previous value first when it can,
            // so it can be put back. If that can't be read the change still
            // happens, just without an undo.
            let snapshot = if is_simple_setting(tool.action()) && self.undo.can_undo(tool.action())
            {
                // Only a short wait: a quick change is never held up for long.
                tokio::time::timeout(SETTING_READ_TIMEOUT, self.undo.before(&plan))
                    .await
                    .ok()
                    .and_then(Result::ok)
            } else {
                None
            };
            return match tool.apply(&plan, &call.args).await {
                Ok(Outcome::Refused { message }) => Submit::Done {
                    outcome: Outcome::Refused { message },
                    change_id: None,
                },
                Ok(outcome) => {
                    let snapshot = self.snapshot_after(&plan, &outcome, snapshot).await;
                    let change_id = self.record(&plan, snapshot);
                    Submit::Done { outcome, change_id }
                }
                Err(e) => Submit::Refused(e.to_string()),
            };
        }
        if !tool.irreversible() && !self.undo.can_undo(tool.action()) {
            return Submit::Refused(
                "I can't do that because it can't be undone on this computer, and I only make changes you can take back."
                    .into(),
            );
        }
        let id = Uuid::new_v4();
        self.pending.lock().unwrap().insert(
            id,
            Pending {
                call,
                raised,
                plan: plan.clone(),
                created: self.now(),
                asked_by: crate::asker::current(),
            },
        );
        // Only the short sentence: the details can name files, and events
        // never carry those (`QuestionDetails` asks for them).
        self.events.publish(Response::Question {
            id,
            summary: plan.summary.clone(),
            approve_label: plan.approve_label.clone(),
            place: None,
            expires_in_secs: self.ttl.as_secs(),
        });
        Submit::NeedsApproval { id, plan }
    }

    /// Runs an approved request. Returns what happened and, when the change can
    /// be put back, its change id. How it ended is also published to
    /// subscribers (never for an id that isn't waiting).
    pub async fn approve(&self, id: Uuid) -> Result<(Outcome, Option<Uuid>), ExecError> {
        // Remove first so a second approve can never run it again.
        let pending = self
            .pending
            .lock()
            .unwrap()
            .remove(&id)
            .ok_or(ExecError::UnknownApproval)?;
        let res = if self.now().saturating_duration_since(pending.created) > self.ttl {
            Err(ExecError::Expired)
        } else {
            // Whoever approves is who it is recorded under; with no remote
            // approver it stays with whoever asked.
            let who = crate::asker::current().or_else(|| pending.asked_by.clone());
            crate::asker::scope(who, self.run_approved(pending)).await
        };
        match &res {
            Ok((Outcome::Done { message, result }, change_id)) => {
                let result = result
                    .clone()
                    .filter(|v| serde_json::to_vec(v).is_ok_and(|b| b.len() <= RESULT_LIMIT));
                self.settled(id, Settled::Approved, message.clone(), result, *change_id);
            }
            Ok((Outcome::Refused { message }, change_id)) => {
                self.settled(id, Settled::Failed, message.clone(), None, *change_id)
            }
            Err(ExecError::Expired) => self.settled(
                id,
                Settled::Expired,
                ExecError::Expired.to_string(),
                None,
                None,
            ),
            Err(e) => self.settled(id, Settled::Failed, e.to_string(), None, None),
        }
        res
    }

    async fn run_approved(&self, pending: Pending) -> Result<(Outcome, Option<Uuid>), ExecError> {
        let tool = self
            .registry
            .get(&pending.call.tool)
            .ok_or(ExecError::UnknownApproval)?;
        let tier = {
            let policy = self.policy.lock().unwrap();
            let base = policy.tier_for(tool.action());
            pending
                .raised
                .map_or(base, |r| stricter(base, policy.tier_for(r)))
        };
        if matches!(tier, Tier::Off | Tier::UserOnly) {
            return Err(ExecError::NotAllowed);
        }
        if tool.irreversible() {
            // No undo exists for this one; its summary already said so.
            let outcome = tool
                .apply(&pending.plan, &pending.call.args)
                .await
                .map_err(|e| ExecError::Tool(e.to_string()))?;
            let change_id = self.record(&pending.plan, None);
            self.mark_gone_snapshots();
            return Ok((outcome, change_id));
        }
        let snapshot = self.undo.before(&pending.plan).await.map_err(|e| match e {
            crate::undo::UndoError::PartiallyChanged(m) => ExecError::Tool(m),
            other => ExecError::UndoUnavailable(other.to_string()),
        })?;
        match tool.apply(&pending.plan, &pending.call.args).await {
            Ok(Outcome::Refused { message }) if matches!(snapshot.kind, SnapshotKind::System) => {
                // A system snapshot rolls back everything since it was taken, so it
                // is never applied on its own. Keep it for the user to decide.
                let change_id = self.record(&pending.plan, Some(snapshot));
                Ok((
                    Outcome::Refused {
                        message: format!(
                            "{message} This was only partly done. Running `pikko undo` can put things back the way they were."
                        ),
                    },
                    change_id,
                ))
            }
            Ok(Outcome::Refused { message }) => {
                // The tool changed its mind: nothing happened, so undo the snapshot work.
                match self.undo.restore(&snapshot).await {
                    Ok(()) => Ok((Outcome::Refused { message }, None)),
                    Err(r) => Err(ExecError::Tool(format!(
                        "{message} I also couldn't put things back the way they were: {r}"
                    ))),
                }
            }
            Ok(outcome) => {
                let snapshot = self
                    .snapshot_after(&pending.plan, &outcome, Some(snapshot))
                    .await;
                let change_id = self.record(&pending.plan, snapshot);
                Ok((outcome, change_id))
            }
            Err(e) => {
                // Put things back as they were; the change didn't finish.
                match self.undo.restore(&snapshot).await {
                    Ok(()) => Err(ExecError::Tool(e.to_string())),
                    Err(r) => Err(ExecError::Tool(format!(
                        "{e} I also couldn't put things back the way they were: {r}"
                    ))),
                }
            }
        }
    }

    pub async fn decline(&self, id: Uuid) {
        let was_waiting = self.pending.lock().unwrap().remove(&id).is_some();
        if was_waiting {
            self.settled(
                id,
                Settled::Declined,
                "You said no, so nothing was changed.".into(),
                None,
                None,
            );
        }
    }

    pub async fn undo_last(&self) -> Result<String, ExecError> {
        // Choose and claim the entry under the locks, so a second undo that
        // arrives meanwhile moves on to the next one.
        let (summary, snapshot, claim) = {
            let history = self.history.lock().unwrap();
            let undone = self.undone.lock().unwrap();
            let unusable = self.unrecoverable.lock().unwrap();
            let mut restoring = self.restoring.lock().unwrap();
            // A system rollback changes everything after it, so nothing else is
            // chosen while one runs (and snapper never runs twice at once).
            if system_restore_running(&history, &restoring) {
                return Err(ExecError::UndoInProgress);
            }
            let (summary, snapshot) = history
                .iter()
                .rev()
                .find_map(|h| {
                    h.snapshot
                        .as_ref()
                        .filter(|s| {
                            !undone.contains(&s.id)
                                && !unusable.contains(&s.id)
                                && !restoring.contains(&s.id)
                        })
                        .map(|s| (h.summary.clone(), s.clone()))
                })
                .ok_or(ExecError::NothingToUndo)?;
            // Never reach past a restore in progress to an older value of the
            // same setting.
            if same_setting_restoring(&history, &restoring, &snapshot) {
                return Err(ExecError::UndoInProgress);
            }
            let claim = Claim::take(&self.restoring, &mut restoring, &snapshot.id);
            (summary, snapshot, claim)
        };
        self.restore_claimed(summary, snapshot, claim).await
    }

    /// Puts back exactly the change with this id, never another one. An id
    /// that is unknown, already put back, or can't be used any more is refused
    /// in plain words and nothing is changed.
    pub async fn undo_change(&self, change_id: Uuid) -> Result<String, ExecError> {
        let (summary, snapshot, claim) = {
            let history = self.history.lock().unwrap();
            let undone = self.undone.lock().unwrap();
            let unusable = self.unrecoverable.lock().unwrap();
            let mut restoring = self.restoring.lock().unwrap();
            let pos = history
                .iter()
                .position(|h| h.change_id == change_id)
                .ok_or(ExecError::UnknownChange)?;
            let entry = &history[pos];
            let snapshot = entry.snapshot.as_ref().ok_or(ExecError::UnknownChange)?;
            if undone.contains(&snapshot.id) {
                return Err(ExecError::AlreadyUndone);
            }
            if restoring.contains(&snapshot.id) {
                return Err(ExecError::UndoInProgress);
            }
            if unusable.contains(&snapshot.id) {
                return Err(ExecError::UnknownChange);
            }
            // A system restore point rolls back everything made after it, so an
            // older one is only used once the newer system changes are put back.
            if matches!(snapshot.kind, SnapshotKind::System)
                && system_restore_running(&history, &restoring)
            {
                return Err(ExecError::UndoInProgress);
            }
            // One setting is only ever restored once at a time.
            if same_setting_restoring(&history, &restoring, snapshot) {
                return Err(ExecError::UndoInProgress);
            }
            if matches!(snapshot.kind, SnapshotKind::System) {
                let newer = history[pos + 1..]
                    .iter()
                    .filter_map(|h| h.snapshot.as_ref())
                    .any(|s| {
                        matches!(s.kind, SnapshotKind::System)
                            && !undone.contains(&s.id)
                            && !unusable.contains(&s.id)
                    });
                if newer {
                    return Err(ExecError::NewerSystemChanges);
                }
            }
            let claim = Claim::take(&self.restoring, &mut restoring, &snapshot.id);
            (entry.summary.clone(), snapshot.clone(), claim)
        };
        self.restore_claimed(summary, snapshot, claim).await
    }

    /// Restores a restore point already claimed in `restoring`, records how it
    /// went, then lets go of the claim (also if this is dropped half way).
    async fn restore_claimed(
        &self,
        summary: String,
        snapshot: Snapshot,
        claim: Claim<'_>,
    ) -> Result<String, ExecError> {
        let result = self.undo.restore(&snapshot).await;
        let message = format!("Put back: {summary}");
        // Record the outcome before letting go of the claim.
        let outcome = match result {
            Ok(()) => {
                // Each change put back by this, announced once it is recorded.
                let mut put_back = Vec::new();
                {
                    let history = self.history.lock().unwrap();
                    let mut undone = self.undone.lock().unwrap();
                    undone.insert(snapshot.id.clone());
                    let pos = history
                        .iter()
                        .position(|h| h.snapshot.as_ref().is_some_and(|s| s.id == snapshot.id));
                    if let Some(pos) = pos {
                        put_back.push((history[pos].change_id, message.clone()));
                    }
                    // A setting is put back to its value from before this change,
                    // which is also from before every newer change to the same
                    // setting: those are put back too, and are never restored
                    // afterwards to a value in between.
                    if let SnapshotKind::Setting { key, .. } = &snapshot.kind
                        && let Some(pos) = pos
                    {
                        for h in &history[pos + 1..] {
                            let Some(s) = h.snapshot.as_ref() else {
                                continue;
                            };
                            if matches!(&s.kind, SnapshotKind::Setting { key: k, .. } if k == key)
                                && undone.insert(s.id.clone())
                            {
                                put_back.push((h.change_id, format!("Put back: {}", h.summary)));
                            }
                        }
                    }
                }
                for (change_id, summary) in put_back {
                    self.events.publish(Response::Changed {
                        change_id: Some(change_id),
                        summary,
                    });
                }
                Ok(())
            }
            Err(e) => {
                if matches!(e, crate::undo::UndoError::Unrecoverable(_)) {
                    self.unrecoverable
                        .lock()
                        .unwrap()
                        .insert(snapshot.id.clone());
                }
                Err(ExecError::UndoFailed(e.to_string()))
            }
        };
        drop(claim);
        outcome?;
        Ok(message)
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        self.history.lock().unwrap().clone()
    }

    /// The history, each entry with whether it can still be put back.
    pub fn history_with_state(&self) -> Vec<(HistoryEntry, bool)> {
        let history = self.history.lock().unwrap();
        let undone = self.undone.lock().unwrap();
        let unusable = self.unrecoverable.lock().unwrap();
        history
            .iter()
            .map(|h| {
                let undoable = h
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| !undone.contains(&s.id) && !unusable.contains(&s.id));
                (h.clone(), undoable)
            })
            .collect()
    }

    /// Adds a change to the history. Returns its change id when it can be put back.
    /// The restore point to keep once a change has run. A change that made
    /// new files gets one naming them; a placeholder that names nothing is dropped.
    async fn snapshot_after(
        &self,
        plan: &ActionPlan,
        outcome: &Outcome,
        before: Option<Snapshot>,
    ) -> Option<Snapshot> {
        if before.is_none() && !self.undo.can_undo(&plan.action) {
            return None;
        }
        if let Some(s) = self.undo.after(plan, outcome).await {
            return Some(s);
        }
        before
            .filter(|s| !matches!(&s.kind, SnapshotKind::Created { created } if created.is_empty()))
    }

    fn record(&self, plan: &ActionPlan, snapshot: Option<Snapshot>) -> Option<Uuid> {
        let entry = HistoryEntry {
            at: SystemTime::now(),
            summary: plan.summary.clone(),
            kind: change_kind(&plan.action, snapshot.as_ref()),
            snapshot,
            change_id: Uuid::new_v4(),
            by: crate::asker::current(),
        };
        let undo_id = entry.undo_id();
        let summary = entry.summary.clone();
        self.history.lock().unwrap().push(entry);
        // The summary is the plan's short fixed sentence, never its details
        // (which can hold file names).
        self.events.publish(Response::Changed {
            change_id: undo_id,
            summary,
        });
        undo_id
    }
}
