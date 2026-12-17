//! Consent for computer control: the Settings switch, and the questions that
//! wait for a yes or a no (from any connection, even after the asker left).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::ipc::PendingQuestion;
use crate::undo::{CommandRunner, SystemRunner};

/// The Settings switch "Let Pikko see and use the screen".
pub trait ScreenAccess: Send + Sync {
    /// Read on every call. Any doubt means off.
    fn allowed(&self) -> bool;
    /// Used by the `pikko screen-access` command only.
    fn set(&self, on: bool) -> std::io::Result<()>;
}

const SCHEMA: &str = "org.pikkoos.privacy";
const KEY: &str = "screen-access";

/// The switch as GSettings holds it, through fixed `gsettings` argv. Every
/// environment uses this, the test rig included (its keyfile backend is
/// shared between processes).
pub struct GsettingsAccess {
    runner: Arc<dyn CommandRunner>,
}

impl GsettingsAccess {
    pub fn new(runner: Arc<dyn CommandRunner>) -> Self {
        Self { runner }
    }
    pub fn system() -> Self {
        Self::new(Arc::new(SystemRunner))
    }
}

impl ScreenAccess for GsettingsAccess {
    fn allowed(&self) -> bool {
        matches!(self.runner.run(&["gsettings", "get", SCHEMA, KEY]), Ok(out) if out.trim() == "true")
    }

    fn set(&self, on: bool) -> std::io::Result<()> {
        let value = if on { "true" } else { "false" };
        self.runner
            .run(&["gsettings", "set", SCHEMA, KEY, value])
            .map(|_| ())
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

/// A file that holds `on` or `off`. For in-process unit tests only: agentd
/// never uses it.
pub struct FileAccess(pub PathBuf);

impl ScreenAccess for FileAccess {
    fn allowed(&self) -> bool {
        matches!(std::fs::read_to_string(&self.0), Ok(t) if t.trim() == "on")
    }

    fn set(&self, on: bool) -> std::io::Result<()> {
        crate::text::write_atomic(&self.0, if on { b"on\n" } else { b"off\n" })
    }
}

/// How long a question waits, like SP1's approvals.
pub const QUESTION_TTL: Duration = Duration::from_secs(10 * 60);

struct Entry<T> {
    question: PendingQuestion,
    created: Instant,
    what: T,
}

/// Questions waiting for an answer. Expired ones are gone the next time the
/// store is touched.
pub struct PendingStore<T> {
    items: Mutex<HashMap<Uuid, Entry<T>>>,
    /// Ids that ran out of time and were dropped, until `drain_expired` takes them.
    expired: Mutex<Vec<Uuid>>,
    ttl: Duration,
}

impl<T> PendingStore<T> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            items: Mutex::new(HashMap::new()),
            expired: Mutex::new(Vec::new()),
            ttl,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Entry<T>>> {
        self.items.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn purge(&self, items: &mut HashMap<Uuid, Entry<T>>, now: Instant) {
        let ttl = self.ttl;
        let mut gone = Vec::new();
        items.retain(|id, e| {
            let live = now.saturating_duration_since(e.created) < ttl;
            if !live {
                gone.push(*id);
            }
            live
        });
        if !gone.is_empty() {
            self.expired
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(gone);
        }
    }

    /// The ids of questions that ran out of time since the last call.
    pub fn drain_expired(&self, now: Instant) -> Vec<Uuid> {
        self.purge(&mut self.lock(), now);
        std::mem::take(&mut *self.expired.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn add(&self, question: PendingQuestion, what: T, now: Instant) {
        let mut items = self.lock();
        self.purge(&mut items, now);
        items.insert(
            question.id,
            Entry {
                question,
                created: now,
                what,
            },
        );
    }

    /// Takes the question out if it is still waiting.
    pub fn take(&self, id: Uuid, now: Instant) -> Option<(PendingQuestion, T)> {
        let mut items = self.lock();
        self.purge(&mut items, now);
        items.remove(&id).map(|e| (e.question, e.what))
    }

    /// Oldest first.
    pub fn list(&self, now: Instant) -> Vec<PendingQuestion> {
        let mut items = self.lock();
        self.purge(&mut items, now);
        let mut all: Vec<_> = items
            .values()
            .map(|e| (e.created, e.question.clone()))
            .collect();
        all.sort_by_key(|(t, _)| *t);
        all.into_iter().map(|(_, q)| q).collect()
    }

    /// Drops every question for which `gone` says so (its session ended).
    pub fn remove_where(&self, gone: impl Fn(&T) -> bool) {
        self.lock().retain(|_, e| !gone(&e.what));
    }

    /// As [`remove_where`](Self::remove_where), and says which went.
    pub fn drain_where(&self, gone: impl Fn(&T) -> bool) -> Vec<Uuid> {
        let mut out = Vec::new();
        self.lock().retain(|id, e| {
            let go = gone(&e.what);
            if go {
                out.push(*id);
            }
            !go
        });
        out
    }

    /// What `look` says of the question `id`, if it is still waiting.
    pub fn peek<R>(&self, id: Uuid, now: Instant, look: impl FnOnce(&T) -> R) -> Option<R> {
        let mut items = self.lock();
        self.purge(&mut items, now);
        items.get(&id).map(|e| look(&e.what))
    }
}
