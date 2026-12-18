//! PAP node ids for what the helper reads: one u64 per source object,
//! allocated per session and never reused.

use std::collections::HashMap;

/// A source is forgotten when this many reads in a row didn't see it: if it
/// comes back, it is a new object to the helper and gets a new id. Task 4
/// keeps the mirrors of the last 8 reads, so an id in any of them still
/// names the same object.
pub const KEEP_READS: u64 = 8;

/// What a node stands for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceKey {
    /// An AT-SPI object: its app's unique bus name and its object path.
    Atspi { bus: String, path: String },
    /// A compositor window (`CompWindow::id`). The window node is keyed by
    /// it, so it keeps its id whether it is read or hidden whole.
    Window { id: u32 },
    /// The desktop tree's root.
    Desktop,
    /// The one window node that stands for everything while a system prompt
    /// is open.
    SystemPrompt,
    /// The `index`-th protected rectangle the shell's guard named.
    Protected { index: usize },
    /// A node of a native source (Task 16): the source's serial (one per
    /// connection, never reused) and the provider's own id. A provider's ids
    /// never become helper ids: two sources, or the same app connecting
    /// again, never share a node.
    Native { serial: u64, id: u64 },
    /// The canvas node that stands for a whole window with no tree, whose
    /// app may be captured (Task 34): the compositor window's id.
    Canvas { window: u32 },
}

/// A helper's first node id is random in `[FIRST_ID_LOW, FIRST_ID_HIGH)`:
/// short in a ref (`#70213`, at most 10 digits), and far from any other
/// boot's, so a ref the model kept from before a helper restart names
/// nothing in the new tree rather than some other node.
pub const FIRST_ID_LOW: u64 = 1 << 16;
pub const FIRST_ID_HIGH: u64 = 1 << 32;
/// Ids count up past `FIRST_ID_HIGH` as far as this, the largest integer a
/// JSON number holds exactly (2^53 - 1), then start again at
/// `FIRST_ID_LOW`, skipping any id still in use.
pub const MAX_ID: u64 = (1 << 53) - 1;

/// A random u64, new each time the helper starts (and each call).
pub fn boot_random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    h.write_u128(now);
    h.write_u32(std::process::id());
    h.finish()
}

/// Hands out node ids. The same source keeps its id from read to read; an id
/// is never handed out twice while its source is remembered, and 0 never
/// (it means "no node" in a frame).
#[derive(Debug, Clone)]
pub struct IdAlloc {
    next: u64,
    /// The ids came round past `MAX_ID`: a new one must be checked against
    /// those in use.
    wrapped: bool,
    /// The source's id and the read that last saw it.
    ids: HashMap<SourceKey, (u64, u64)>,
    /// The other way: which source an id stands for.
    by_id: HashMap<u64, SourceKey>,
    read: u64,
}

impl Default for IdAlloc {
    fn default() -> Self {
        IdAlloc::new()
    }
}

impl IdAlloc {
    /// Ids start at a random value in `[FIRST_ID_LOW, FIRST_ID_HIGH)`.
    pub fn new() -> IdAlloc {
        IdAlloc::starting_at(FIRST_ID_LOW + boot_random() % (FIRST_ID_HIGH - FIRST_ID_LOW))
    }

    /// Ids start at `first` (tests), kept within 1..=MAX_ID.
    pub fn starting_at(first: u64) -> IdAlloc {
        IdAlloc {
            next: first.clamp(1, MAX_ID),
            wrapped: false,
            ids: HashMap::new(),
            by_id: HashMap::new(),
            read: 0,
        }
    }

    /// The id of `source`, a new one if it has none.
    pub fn id_for(&mut self, source: SourceKey) -> u64 {
        let read = self.read;
        if let Some((id, seen)) = self.ids.get_mut(&source) {
            *seen = read;
            return *id;
        }
        let id = self.take_next();
        self.by_id.insert(id, source.clone());
        self.ids.insert(source, (id, read));
        id
    }

    /// What `id` stands for, while it is remembered.
    pub fn source_of(&self, id: u64) -> Option<&SourceKey> {
        self.by_id.get(&id)
    }

    /// Forgets every native source's ids whose serial `live` doesn't hold
    /// (its connection went): they then name nothing, and a source that
    /// comes back gets new ones.
    pub fn forget_native(&mut self, live: impl Fn(u64) -> bool) {
        self.ids.retain(|k, _| match k {
            SourceKey::Native { serial, .. } => live(*serial),
            _ => true,
        });
        let ids = &self.ids;
        self.by_id.retain(|_, k| ids.contains_key(k));
    }

    fn take_next(&mut self) -> u64 {
        loop {
            let id = self.next;
            if id >= MAX_ID {
                self.next = FIRST_ID_LOW;
                self.wrapped = true;
            } else {
                self.next = id + 1;
            }
            if !self.wrapped || !self.ids.values().any(|(used, _)| *used == id) {
                return id;
            }
        }
    }

    /// A read is over: sources unseen for `KEEP_READS` reads are forgotten,
    /// so memory stays bounded however long the session runs.
    pub fn end_read(&mut self) {
        let read = self.read;
        self.ids.retain(|_, (_, seen)| read - *seen < KEEP_READS);
        if self.by_id.len() != self.ids.len() {
            let ids = &self.ids;
            self.by_id.retain(|_, k| ids.contains_key(k));
        }
        self.read += 1;
    }

    /// How many sources have an id now.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

/// The first desktop index an app verb gets (the standard verbs are 1-9).
pub const FIRST_APP_VERB: u32 = 100;

/// Hands out desktop-wide indices for the app verbs of every native source
/// (F16), the way [`IdAlloc`] hands out node ids:
/// - the same verb of the same source keeps its index from read to read;
/// - an index is never handed out twice (they only count up);
/// - an index stands for one verb only: when a source says its own index
///   is another verb now, that verb gets a new desktop index and the old
///   one routes nowhere from then on;
/// - a verb unseen for [`KEEP_READS`] reads, or whose source went, is
///   forgotten.
///
/// Standard verbs (1-9) aren't remapped: each source's are its own and are
/// routed by their node.
#[derive(Debug, Clone)]
pub struct VerbAlloc {
    next: u32,
    /// (serial, the source's own index) -> its verb now: (id, desktop
    /// index, the read that last saw it).
    verbs: HashMap<(u64, u32), (String, u32, u64)>,
    /// Desktop index -> (serial, the source's own index, verb id).
    by_index: HashMap<u32, (u64, u32, String)>,
    read: u64,
}

impl Default for VerbAlloc {
    fn default() -> Self {
        VerbAlloc::new()
    }
}

impl VerbAlloc {
    pub fn new() -> VerbAlloc {
        VerbAlloc {
            next: FIRST_APP_VERB,
            verbs: HashMap::new(),
            by_index: HashMap::new(),
            read: 0,
        }
    }

    /// The desktop index of app verb `index` (named `id`) of the source
    /// `serial`; a new one if it has none, or if that index was another verb
    /// (whose desktop index then routes nowhere). None once every index has
    /// been handed out (the verb is then left out: none is ever handed out
    /// twice).
    pub fn index_for(&mut self, serial: u64, index: u32, id: &str) -> Option<u32> {
        let read = self.read;
        if let Some((was, d, seen)) = self.verbs.get_mut(&(serial, index)) {
            if was == id {
                *seen = read;
                return Some(*d);
            }
            let old = *d;
            self.by_index.remove(&old);
            self.verbs.remove(&(serial, index));
        }
        let d = self.next;
        self.next = d.checked_add(1)?;
        self.verbs.insert((serial, index), (id.to_owned(), d, read));
        self.by_index.insert(d, (serial, index, id.to_owned()));
        Some(d)
    }

    /// Desktop index `d` as (source serial, the source's own index, the
    /// verb's id when it was handed out).
    pub fn route(&self, d: u32) -> Option<(u64, u32, &str)> {
        self.by_index
            .get(&d)
            .map(|(serial, index, id)| (*serial, *index, id.as_str()))
    }

    /// Forgets the verbs of every source `live` doesn't hold.
    pub fn forget_sources(&mut self, live: impl Fn(u64) -> bool) {
        self.verbs.retain(|(serial, _), _| live(*serial));
        self.by_index.retain(|_, (serial, _, _)| live(*serial));
    }

    /// A read is over: verbs unseen for `KEEP_READS` reads are forgotten.
    pub fn end_read(&mut self) {
        let read = self.read;
        let by_index = &mut self.by_index;
        self.verbs.retain(|_, (_, d, seen)| {
            let keep = read - *seen < KEEP_READS;
            if !keep {
                by_index.remove(d);
            }
            keep
        });
        self.read += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path: &str) -> SourceKey {
        SourceKey::Atspi {
            bus: ":1.1".into(),
            path: path.into(),
        }
    }

    #[test]
    fn ids_start_somewhere_new_each_boot() {
        let firsts: Vec<u64> = (0..4).map(|_| IdAlloc::new().id_for(key("/a"))).collect();
        for f in &firsts {
            assert!((FIRST_ID_LOW..FIRST_ID_HIGH).contains(f), "{f}");
        }
        assert!(
            firsts.windows(2).any(|w| w[0] != w[1]),
            "four boots, one first id: {firsts:?}"
        );
    }

    #[test]
    fn ids_count_up_to_the_json_safe_limit_then_skip_those_in_use() {
        let mut ids = IdAlloc::starting_at(FIRST_ID_HIGH - 1);
        assert_eq!(ids.id_for(key("/a")), FIRST_ID_HIGH - 1);
        assert_eq!(ids.id_for(key("/b")), FIRST_ID_HIGH, "past 2^32 is fine");

        let mut ids = IdAlloc::starting_at(MAX_ID - 1);
        assert_eq!(ids.id_for(key("/a")), MAX_ID - 1);
        assert_eq!(ids.id_for(key("/b")), MAX_ID);
        assert_eq!(ids.id_for(key("/c")), FIRST_ID_LOW, "then round again");
        // An id still in use is skipped.
        let mut ids = IdAlloc::starting_at(FIRST_ID_LOW);
        assert_eq!(ids.id_for(key("/low")), FIRST_ID_LOW);
        ids.next = MAX_ID;
        assert_eq!(ids.id_for(key("/max")), MAX_ID);
        assert_eq!(ids.id_for(key("/next")), FIRST_ID_LOW + 1);
        assert!(IdAlloc::starting_at(u64::MAX).id_for(key("/a")) <= MAX_ID);
        assert_eq!(IdAlloc::starting_at(0).id_for(key("/a")), 1);
    }

    #[test]
    fn verbs_keep_their_index_and_a_new_verb_gets_a_new_one() {
        let mut v = VerbAlloc::new();
        let a = v.index_for(1, 100, "notes.new").unwrap();
        let b = v.index_for(2, 100, "sheet.insert_row").unwrap();
        assert_eq!((a, b), (FIRST_APP_VERB, FIRST_APP_VERB + 1));
        assert_eq!(v.index_for(1, 100, "notes.new"), Some(a));
        assert_eq!(v.route(a), Some((1, 100, "notes.new")));
        // Source 1 says its 100 is another verb now: a new index, and the
        // old one routes nowhere (a model holding it never runs the new verb).
        let c = v.index_for(1, 100, "notes.delete").unwrap();
        assert!(c != a && c != b);
        assert_eq!(v.route(a), None);
        assert_eq!(v.route(c), Some((1, 100, "notes.delete")));
        // And back again: yet another index, never `a`.
        let e = v.index_for(1, 100, "notes.new").unwrap();
        assert!(e > c);
        assert_eq!((v.route(a), v.route(c)), (None, None));
        v.forget_sources(|s| s != 1);
        assert_eq!(v.route(e), None);
        assert_eq!(v.route(b), Some((2, 100, "sheet.insert_row")));
        // Gone verbs' indices are never handed out again.
        assert!(v.index_for(1, 100, "notes.new").unwrap() > e);
        for _ in 0..KEEP_READS {
            v.end_read();
        }
        assert_eq!(
            v.route(b),
            Some((2, 100, "sheet.insert_row")),
            "kept KEEP_READS - 1 reads after"
        );
        v.end_read();
        assert_eq!(v.route(b), None, "unseen for KEEP_READS reads");
        v.next = u32::MAX;
        assert_eq!(v.index_for(3, 100, "x"), None, "never wraps round");
    }

    #[test]
    fn native_ids_are_forgotten_with_their_source() {
        let mut ids = IdAlloc::starting_at(1);
        let n = ids.id_for(SourceKey::Native { serial: 7, id: 2 });
        let w = ids.id_for(SourceKey::Window { id: 1 });
        assert_eq!(
            ids.source_of(n),
            Some(&SourceKey::Native { serial: 7, id: 2 })
        );
        ids.forget_native(|s| s != 7);
        assert_eq!(ids.source_of(n), None);
        assert_eq!(ids.source_of(w), Some(&SourceKey::Window { id: 1 }));
        assert!(ids.id_for(SourceKey::Native { serial: 7, id: 2 }) > w);
    }

    #[test]
    fn ids_start_at_one_and_differ() {
        let mut ids = IdAlloc::starting_at(1);
        assert_eq!(ids.id_for(key("/a")), 1);
        assert_eq!(ids.id_for(SourceKey::Window { id: 1 }), 2);
        assert_eq!(ids.id_for(key("/a")), 1);
    }

    #[test]
    fn a_source_seen_every_read_is_kept_and_an_unseen_one_is_forgotten() {
        let mut ids = IdAlloc::starting_at(1);
        let a = ids.id_for(key("/a"));
        let b = ids.id_for(key("/b"));
        for _ in 0..KEEP_READS - 1 {
            ids.end_read();
            assert_eq!(ids.id_for(key("/a")), a);
        }
        // "/b" was last seen KEEP_READS - 1 reads ago: still kept.
        ids.end_read();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids.id_for(key("/a")), a);
        ids.end_read();
        // Now KEEP_READS reads in a row missed it.
        assert_eq!(ids.len(), 1);
        let b2 = ids.id_for(key("/b"));
        assert!(b2 != b && b2 != a);
    }
}
