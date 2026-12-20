//! The trees apps send of themselves, as the helper holds them: one
//! [`NativeSource`] for each scene whose ring the compositor hands over
//! (`consumer`), and which window or shell surface each one is; and one for
//! each document the browser add-on sends (Task 44c, `browser`), which is
//! no window's: the desktop places it at the page the bridge read.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pap_page::browser::InvokeExpect;
use pap_schema::{Body, Frame, HEADER_LEN, MAX_PART_BYTES, decode_frame, pb};
use pap_tree::{Applied, Mirror, MirrorError, RectI, Site};
use prost::Message;
use tokio::sync::{mpsc, oneshot};

use crate::pikko::config::RingLimits;
use crate::pikko::windows::CompWindow;

/// The most invokes of one source waiting for their result.
pub const MAX_PENDING: usize = 256;
/// Invokes queued for one source's ring.
pub const INVOKE_QUEUE: usize = 32;
/// The key of a shell surface's node under the desktop root (F15).
pub const SHELL_KEY: &str = "shell.";

/// A payload as one whole PAP frame within the usual limits (a body of at
/// most `MAX_PART_BYTES`, at most `MAX_PART_NODES` nodes), with nothing
/// after it.
pub fn frame_of(payload: &[u8]) -> Option<Frame> {
    let f = decode_frame(payload, MAX_PART_BYTES).ok()?;
    (payload.len() == HEADER_LEN + f.header.body_len as usize).then_some(f)
}

/// Says one thing about one program at most once a minute.
#[derive(Default)]
pub struct LogGate {
    said: Mutex<HashMap<PathBuf, std::time::Instant>>,
}

/// How often the same is logged.
pub const LOG_EVERY: Duration = Duration::from_secs(60);

impl LogGate {
    /// True if `key` may be said now.
    pub fn allow(&self, key: &Path, now: std::time::Instant) -> bool {
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        said.retain(|_, t| now.saturating_duration_since(*t) < LOG_EVERY);
        if said.contains_key(key) {
            return false;
        }
        if said.len() >= 64 {
            // Many programs at once: say none of the new ones.
            return false;
        }
        said.insert(key.to_path_buf(), now);
        true
    }
}

/// The shell surfaces that publish a tree: the names
/// `pikko_bridge::pap_surface_name` gives them (desktop/bridge).
pub const SHELL_SURFACES: [&str; 4] = ["dock", "menubar", "appgrid", "home"];

pub fn valid_shell(s: &str) -> bool {
    SHELL_SURFACES.contains(&s)
}

// ---- sources ----------------------------------------------------------------

/// One surface's tree from its ring, as the helper holds it (F46).
/// `desktop` merges it into the desktop tree.
pub struct NativeSource {
    /// This source's number, new for every source the helper takes (and
    /// never reused): the desktop tree's ids and verb indices for its nodes
    /// hang off it, so an app that connects again starts afresh (Task 16).
    pub serial: u64,
    /// The app's id; empty for a shell surface. It is the app's real
    /// identity (its cgroup's), not what its window says.
    pub app_id: String,
    /// The compositor's window; None for a shell surface.
    pub window_id: Option<u64>,
    /// What the student lets agents do with the app (`plutos_agent_v1`
    /// rights, kept up to date).
    pub rights: u32,
    /// The shell surface's name (`dock`, …); None for an app window.
    pub shell_surface: Option<String>,
    /// Where a shell surface is on the screen, from the compositor, as of
    /// the picture the tree belongs to; None for a window (the window list
    /// has it).
    pub place: Option<RectI>,
    pub mirror: Mirror,
    /// Where invokes for the surface go.
    pub invoke: mpsc::Sender<pb::Invoke>,
    /// Invokes sent and not yet answered, by request id.
    pub pending: HashMap<u64, oneshot::Sender<pb::InvokeResult>>,
    /// A scene whose ring isn't read: there are too many, it can't be
    /// opened, it takes too much memory, or its app is never shown. It never
    /// has a tree, but its window's identity and rights still count.
    pub unread: bool,
    /// Bytes of its ring's frames that are read and not yet applied.
    pub queued: usize,
    /// Invokes the compositor refused, until the asker takes the reason.
    refusals: HashMap<u64, Refusal>,
    /// What the student pressed lately, for `pressed` waits (Task 28).
    pub presses: super::wait::Presses,
    /// Invokes on their way to the compositor, with the serial of the tree
    /// they were asked of ([`Self::pass`]).
    asked: HashMap<u64, u64>,
    /// A browser's document (Task 44c): where the add-on says it is. None
    /// for a ring's source.
    pub document: Option<DocInfo>,
    /// What each invoke to a document was judged as, until it is sent.
    expects: HashMap<u64, InvokeExpect>,
    /// What a document's encoder holds for it (its string tables and
    /// secrecy), counted in its memory (Task 44c).
    pub encoder: usize,
}

/// A browser's document, as the add-on reports it (Task 44c). Its address
/// is for placing its tree only: it is never sent, and never shown by
/// `Debug` (its site is).
#[derive(Clone, PartialEq)]
pub struct DocInfo {
    /// The browser's process: the one the host's parent is, which owns the
    /// windows the document may be placed in.
    pub owner: i32,
    /// The browser's own number for the window (not the compositor's).
    pub window: u64,
    /// The full address.
    pub url: String,
    /// Its site; None for an address that has none (never read).
    pub site: Option<Site>,
    /// The tab shown in its window.
    pub front: bool,
    /// The page's zoom (1.5 for 150%) and the screen's device scale, as
    /// the browser reports them.
    pub zoom: f64,
    pub scale: f64,
}

impl DocInfo {
    /// Screen points per CSS pixel of the document's coordinates: its
    /// zoom, when the browser reported a zoom and a device scale that can
    /// be true. None: unknown, and the document is never placed.
    pub fn points_per_css(&self) -> Option<f64> {
        let sane = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        (sane(self.zoom, 0.3, 5.0) && sane(self.scale, 0.5, 4.0)).then_some(self.zoom)
    }
}

impl std::fmt::Debug for DocInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocInfo")
            .field("owner", &self.owner)
            .field("window", &self.window)
            .field("site", &self.site.as_ref().map(Site::as_str))
            .field("front", &self.front)
            .field("zoom", &self.zoom)
            .field("scale", &self.scale)
            .finish_non_exhaustive()
    }
}

/// `plutos_agent_v1` rights: the tree may be read, and the text in it.
pub const SEE: u32 = 1;
pub const SEE_TEXT: u32 = 2;
/// Actions may be run and input sent (the helper keeps input out of a
/// window whose app hasn't it, whatever reads the window).
pub const ACT: u32 = 4;
/// The `pixels` right: the window may be captured.
pub const PIXELS: u32 = 8;
/// Teaching marks may be drawn over the app's windows.
pub const TEACH: u32 = 16;
/// The longest invoke the compositor passes on.
pub const MAX_RING_INVOKE: usize = 4000;

/// Why the compositor didn't pass an invoke on (`invoke_refused`): the app
/// never saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The app may not be told to do things.
    NoAct,
    Gone,
    RateLimited,
    /// The screen is locked.
    Locked,
}

/// No place for another ring: there are too many, or too many of its app's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooMany;

/// What a frame from a source did.
#[derive(Debug)]
pub enum Taken {
    /// The mirror took it.
    Applied(Applied),
    /// The mirror is out of step (or the frame broke a limit): only a new
    /// snapshot applies now. An invoke result in it was still delivered.
    OutOfStep(MirrorError),
}

/// Why an invoke wasn't sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvokeError {
    /// That request id is waiting already (ids are never sent twice).
    Again,
    /// Too many are waiting, or the connection's queue is full.
    Busy,
    /// The connection has gone.
    Gone,
    /// It is over [`MAX_RING_INVOKE`] bytes.
    TooLong,
}

impl NativeSource {
    /// A window's source (`scene_added`).
    pub fn window(
        window_id: u64,
        app_id: String,
        rights: u32,
        invoke: mpsc::Sender<pb::Invoke>,
    ) -> NativeSource {
        NativeSource {
            serial: next_serial(),
            app_id,
            window_id: Some(window_id),
            rights,
            shell_surface: None,
            place: None,
            mirror: Mirror::new(),
            invoke,
            pending: HashMap::new(),
            unread: false,
            queued: 0,
            encoder: 0,
            refusals: HashMap::new(),
            presses: super::wait::Presses::default(),
            asked: HashMap::new(),
            document: None,
            expects: HashMap::new(),
        }
    }

    /// A browser document's source (Task 44c): no window's, `app_id` the
    /// browser's, with the rights of a page that may be read (`see`, and
    /// `see text`; the helper checks `act` itself before each invoke).
    pub fn document(
        info: DocInfo,
        app_id: String,
        invoke: mpsc::Sender<pb::Invoke>,
    ) -> NativeSource {
        NativeSource {
            window_id: None,
            document: Some(info),
            ..NativeSource::window(0, app_id, SEE | SEE_TEXT, invoke)
        }
    }

    /// As [`Self::send_invoke`], for a document: with what the node was
    /// judged as, which goes with it to the page.
    pub fn send_invoke_expecting(
        &mut self,
        inv: pb::Invoke,
        expect: InvokeExpect,
    ) -> Result<oneshot::Receiver<pb::InvokeResult>, InvokeError> {
        let id = inv.request_id;
        let rx = self.send_invoke(inv)?;
        self.expects.retain(|id, _| self.pending.contains_key(id));
        self.expects.insert(id, expect);
        Ok(rx)
    }

    /// What invoke `id` was judged as, once.
    pub fn take_expect(&mut self, id: u64) -> Option<InvokeExpect> {
        self.expects.remove(&id)
    }

    /// Whether teaching marks may be drawn over this surface: its app's
    /// `teach` right, as the compositor last said (`scene_added`,
    /// `scene_rights`). The shell's own surfaces never get marks.
    pub fn may_teach(&self) -> bool {
        self.shell_surface.is_none() && self.rights & TEACH != 0
    }

    /// The source of one of the shell's surfaces (`shell_scene_added`).
    pub fn shell(
        surface: String,
        place: RectI,
        rights: u32,
        invoke: mpsc::Sender<pb::Invoke>,
    ) -> NativeSource {
        NativeSource {
            window_id: None,
            shell_surface: Some(surface),
            place: Some(place),
            ..NativeSource::window(0, String::new(), rights, invoke)
        }
    }

    /// One frame from the surface. An invoke result completes the pending
    /// request it names, once (an unknown or answered id is ignored); every
    /// frame then goes to the mirror, which keeps the seq chain.
    pub fn take(&mut self, f: &Frame) -> Taken {
        if let Body::InvokeResult(r) = &f.body {
            self.answered(r);
        }
        let taken = match self.mirror.apply(f) {
            Ok(a) => {
                self.presses.heard(&a);
                // A whole new tree: a new serial with it. A provider keeps
                // its ids for the life of its surface (spec, Node); this is
                // a guard against one that doesn't, so no helper id or verb
                // index of the tree before it may name a node of this one.
                // The old tree was read under the old serial up to now.
                if matches!(f.body, Body::Snapshot(_)) && a.complete {
                    self.serial = next_serial();
                }
                Taken::Applied(a)
            }
            Err(e) => Taken::OutOfStep(e),
        };
        super::wait::applied();
        taken
    }

    /// Completes the pending invoke `r` names, once.
    pub fn answered(&mut self, r: &pb::InvokeResult) {
        if let Some(tx) = self.pending.remove(&r.request_id) {
            // The asker may have stopped waiting; nothing to do then.
            let _ = tx.send(r.clone());
        }
    }

    /// Whether somebody still waits for invoke `id`. One nobody waits for
    /// isn't sent any more: its asker has gone on, maybe another way.
    pub fn awaits(&self, id: u64) -> bool {
        self.pending.get(&id).is_some_and(|tx| !tx.is_closed())
    }

    /// The source is subscribed to again (a fresh snapshot is asked for).
    /// A provider keeps its ids across observations (spec, Node); as a guard
    /// against one that doesn't, the source takes a new serial and drops
    /// the tree it had. Every helper id
    /// and verb index of the old observation then names nothing, never a
    /// node of the new one. No invoke asked of the old one reaches the new:
    /// one not yet passed to the compositor is answered "gone" (it never
    /// ran); one passed on may have run, so its asker stops waiting, as when
    /// the ring stops being read.
    pub fn reobserve(&mut self) {
        self.serial = next_serial();
        self.mirror = Mirror::new();
        let waiting: Vec<u64> = self.asked.drain().map(|(id, _)| id).collect();
        for id in waiting {
            self.refuse(id, Refusal::Gone);
        }
        self.pending.clear();
        self.expects.clear();
    }

    /// Whether invoke `id` is to be passed to the compositor now: somebody
    /// waits for it, and the tree it was asked of is still the source's (its
    /// serial). One asked of an earlier tree never reaches this one: its
    /// asker hears "gone", since it never ran.
    pub fn pass(&mut self, id: u64) -> bool {
        let asked = self.asked.remove(&id);
        if !self.awaits(id) {
            return false;
        }
        if asked == Some(self.serial) {
            return true;
        }
        self.refuse(id, Refusal::Gone);
        false
    }

    /// Its ring isn't read from now on ([`Self::unread`]): the tree goes,
    /// whoever waits for an answer stops waiting, and it takes no invoke.
    pub fn stop_reading(&mut self) {
        self.unread = true;
        self.mirror = Mirror::new();
        self.queued = 0;
        self.pending.clear();
        self.asked.clear();
        self.expects.clear();
        self.invoke = mpsc::channel(1).0;
        super::wait::applied();
    }

    /// About how much memory it takes.
    pub fn memory(&self) -> usize {
        self.mirror.memory() + self.queued + self.encoder
    }

    /// The compositor didn't pass invoke `id` on: its asker hears it as
    /// refused, and the reason is there to take ([`Self::take_refusal`]).
    pub fn refuse(&mut self, id: u64, why: Refusal) {
        let Some(tx) = self.pending.remove(&id).filter(|tx| !tx.is_closed()) else {
            return;
        };
        if self.refusals.len() >= MAX_PENDING {
            // Nobody took them.
            self.refusals.clear();
        }
        self.refusals.insert(id, why);
        let _ = tx.send(pb::InvokeResult {
            request_id: id,
            status: pb::InvokeStatus::Refused as i32,
            ..Default::default()
        });
    }

    /// Why the compositor refused invoke `id`, once; None when it was the
    /// app that did.
    pub fn take_refusal(&mut self, id: u64) -> Option<Refusal> {
        self.refusals.remove(&id)
    }

    /// Sends `inv` to the surface; its result arrives on the receiver (or
    /// the receiver ends when the surface goes).
    pub fn send_invoke(
        &mut self,
        inv: pb::Invoke,
    ) -> Result<oneshot::Receiver<pb::InvokeResult>, InvokeError> {
        // Askers that stopped waiting hold no place.
        self.pending.retain(|_, tx| !tx.is_closed());
        self.asked.retain(|id, _| self.pending.contains_key(id));
        if self.pending.contains_key(&inv.request_id) {
            return Err(InvokeError::Again);
        }
        if self.pending.len() >= MAX_PENDING {
            return Err(InvokeError::Busy);
        }
        if inv.encoded_len() > MAX_RING_INVOKE {
            return Err(InvokeError::TooLong);
        }
        let id = inv.request_id;
        match self.invoke.try_send(inv) {
            Ok(()) => {
                let (tx, rx) = oneshot::channel();
                self.pending.insert(id, tx);
                self.asked.insert(id, self.serial);
                Ok(rx)
            }
            Err(mpsc::error::TrySendError::Full(_)) => Err(InvokeError::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(InvokeError::Gone),
        }
    }
}

/// A new source serial: they count up from 1 for the helper's life.
fn next_serial() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Which source something came from: its place in [`Sources`] and its
/// serial, so a source that went (and another that took its place) is
/// never mistaken for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRef {
    pub tag: u32,
    pub serial: u64,
}

/// Every native source, by its ring's tag.
#[derive(Default)]
pub struct Sources {
    map: BTreeMap<u32, NativeSource>,
}

pub type SharedSources = Arc<Mutex<Sources>>;

impl Sources {
    /// Adds ring `tag`'s source, to be read. When too
    /// many are read already, or too many of this app's, it is added unread
    /// (see [`Self::add_unread`]).
    pub fn add_ring(
        &mut self,
        tag: u32,
        s: NativeSource,
        limits: &RingLimits,
    ) -> Result<(), TooMany> {
        let read = || self.map.values().filter(|r| !r.unread);
        let same_app = read().filter(|r| r.app_id == s.app_id).count();
        if read().count() >= limits.max_scenes || same_app >= limits.max_scenes_per_app {
            self.add_unread(tag, s);
            return Err(TooMany);
        }
        self.map.insert(tag, s);
        Ok(())
    }

    /// Adds the source of a scene whose ring isn't read. The compositor
    /// limits how many scenes there are.
    pub fn add_unread(&mut self, tag: u32, mut s: NativeSource) {
        s.stop_reading();
        self.map.insert(tag, s);
    }

    /// The source of ring `tag` while it is read.
    pub fn read_ring(&mut self, tag: u32) -> Option<&mut NativeSource> {
        self.get_mut(tag).filter(|s| !s.unread)
    }

    /// Stops reading rings until the rest are within the memory budgets:
    /// the biggest of an app that takes too much, or, when all together do,
    /// of the app that takes most. Returns their tags.
    pub fn keep_within(&mut self, limits: &RingLimits) -> Vec<u32> {
        let mut stopped = Vec::new();
        loop {
            let mut total = 0;
            let mut apps: HashMap<&str, (usize, usize, u32)> = HashMap::new();
            for (&tag, s) in &self.map {
                // A browser's documents have a budget of their own
                // (`browser::DocBudget`), and no ring to stop.
                if s.unread || s.document.is_some() {
                    continue;
                }
                let bytes = s.memory();
                total += bytes;
                let a = apps.entry(&s.app_id).or_insert((0, 0, tag));
                a.0 += bytes;
                if bytes > a.1 {
                    (a.1, a.2) = (bytes, tag);
                }
            }
            let Some(&(most, _, tag)) = apps.values().max_by_key(|a| a.0) else {
                return stopped;
            };
            if most <= limits.app_bytes && total <= limits.total_bytes {
                return stopped;
            }
            if let Some(s) = self.read_ring(tag) {
                s.stop_reading();
            }
            stopped.push(tag);
        }
    }

    /// Adds a browser document's source (Task 44c). The browser's stream
    /// limits how many it has.
    pub fn add_document(&mut self, tag: u32, s: NativeSource) {
        self.map.insert(tag, s);
        super::wait::applied();
    }

    pub fn remove(&mut self, tag: u32) -> Option<NativeSource> {
        let gone = self.map.remove(&tag);
        super::wait::applied();
        gone
    }

    pub fn get(&self, tag: u32) -> Option<&NativeSource> {
        self.map.get(&tag)
    }

    pub fn get_mut(&mut self, tag: u32) -> Option<&mut NativeSource> {
        self.map.get_mut(&tag)
    }

    /// The source `r` names, if it is still the one there.
    pub fn by_ref(&self, r: &SourceRef) -> Option<&NativeSource> {
        self.map.get(&r.tag).filter(|s| s.serial == r.serial)
    }

    pub fn by_ref_mut(&mut self, r: &SourceRef) -> Option<&mut NativeSource> {
        self.map.get_mut(&r.tag).filter(|s| s.serial == r.serial)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&u32, &NativeSource)> {
        self.map.iter()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Which window each app's tree is (F46), as window id -> tag. The
/// compositor says so, whatever the tree or the window says about itself. A
/// window with two trees is nobody's: the bridge reads it.
pub fn window_sources(sources: &Sources, windows: &[CompWindow]) -> HashMap<u32, u32> {
    let mut claims: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&tag, s) in sources.iter().filter(|(_, s)| !s.mirror.is_empty()) {
        if let Some(w) = windows
            .iter()
            .find(|w| Some(u64::from(w.id)) == s.window_id)
        {
            claims.entry(w.id).or_default().push(tag);
        }
    }
    claims
        .into_iter()
        .filter_map(|(w, tags)| match tags.as_slice() {
            [one] => Some((w, *one)),
            _ => None,
        })
        .collect()
}

/// The shell's surfaces with a tree, as (key `shell.<surface>`, tag). They sit under the desktop root, not in a window (F15).
pub fn shell_sources(sources: &Sources) -> Vec<(String, u32)> {
    sources
        .iter()
        .filter(|(_, s)| !s.mirror.is_empty())
        .filter_map(|(&key, s)| {
            s.shell_surface
                .as_ref()
                .map(|name| (format!("{SHELL_KEY}{name}"), key))
        })
        .collect()
}
