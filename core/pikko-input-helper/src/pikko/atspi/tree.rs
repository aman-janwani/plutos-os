//! `AtspiTree`: an `AtspiRead` plus the compositor's windows, as the
//! `walk::Tree` the shared walker reads.
//!
//! GTK 4 on Wayland gives no screen coordinates: extents are relative to the
//! window. A node's screen frame is therefore the origin of the compositor
//! window it is drawn in plus its relative extents, and only when the AT-SPI
//! window and the compositor window agree in size (R15). Otherwise the node
//! has no frame, which `walk.rs` takes to mean the window is hidden whole.
//!
//! Keeping what is still true (the bench fixes) is under
//! `keep_what_is_still_true`. A read keeps nothing when a window changed
//! size since the last read (its objects' extents move without a signal
//! from some toolkits), or when the helper noted a gap (`note_gap`: the
//! accessibility switch was off, or a click or a key is about to land by
//! this read, Task 41).
//!
//! The compositor may say which accessibility object a window is
//! (`set_window_refs`, from GTK's `gtk_surface1.set_a11y_properties`):
//! that window is then matched to its own tree, never by its title.
//!
//! A web page in a window is another process on the bus, hung under the
//! widget that shows it, and WebKit gives the places of its parts from that
//! widget's corner. In a window with something above the page (a top of its
//! own, a browser's bar) that isn't the window's corner. What is scrolled out
//! of the page is cut off there: a click on it would land on what is above.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use pikko_agent::computer::{Point, Rect};

use super::{AtspiApp, AtspiRead, Changes, NodeRef, Raw, is_secure, may_read_text};
use crate::logic::{NameParts, element_name};
use crate::pikko::atspi_roles::{is_secure_role, translate_role_with_states};
use crate::pikko::frames::{screen_frame, window_origin_ok};
use crate::pikko::windows::CompWindow;
use crate::walk::{DefaultButton, NodeInfo, Tree};

/// Most nodes looked at when searching a window for its default button.
const DEFAULT_SEARCH_CAP: usize = 5000;
/// Most objects one prefetch asks the reader about (children and
/// grandchildren together).
pub const PREFETCH_CAP: usize = 512;
/// The longest a read may keep what an earlier read saw: then everything is
/// read again, whatever the apps said changed (a safety net for an event
/// that went missing).
pub const FULL_READ_EVERY: Duration = Duration::from_secs(10);

/// Objects a read never keeps: whatever holds text or is secure (a text,
/// entry or password field, anything editable or with a value), and
/// everything up to two levels under it (a password field inside a text
/// field makes the field secure: `WRAP_DEPTH`). They are read fresh, every
/// time, so secure state never comes from the cache.
fn fragile(kept: &HashMap<NodeRef, Option<Raw>>) -> HashSet<NodeRef> {
    let mut out = HashSet::new();
    for (n, raw) in kept {
        let Some(raw) = raw else { continue };
        // A page's address may change with nothing said (Task 44a): a
        // document is read again each time, so its site is never stale.
        if super::is_document_role(&raw.role) {
            out.insert(n.clone());
            continue;
        }
        let texty = is_secure(&raw.role, &raw.states)
            || raw.states.iter().any(|s| s == "editable" || s == "secure")
            || raw.value.is_some()
            || raw.current_value.is_some()
            || TEXT_ROLES.contains(&raw.role.as_str());
        if !texty {
            continue;
        }
        out.insert(n.clone());
        let mut level: Vec<&NodeRef> = raw.children.iter().collect();
        for _ in 0..2 {
            let mut next = Vec::new();
            for k in level {
                out.insert(k.clone());
                if let Some(Some(r)) = kept.get(k) {
                    next.extend(r.children.iter());
                }
            }
            level = next;
        }
    }
    out
}

/// Roles that hold text a person types (AT-SPI role names).
const TEXT_ROLES: &[&str] = &[
    "text",
    "entry",
    "password text",
    "terminal",
    "editbar",
    "spin button",
    "combo box",
    "document text",
    "paragraph",
];

/// What one read cost, for `PIKKO_ATSPI_STATS` (counts only, never names).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReadStats {
    /// Objects asked about in full (`raw`, `raw_many`).
    pub asked: usize,
    /// Objects kept from the last read.
    pub kept: usize,
    /// Of those, the ones whose extents were asked again (their app said
    /// something).
    pub refreshed: usize,
    /// Objects the apps said changed since the last read.
    pub changed: usize,
    /// Everything was read again (no events to go on, or the safety net).
    pub full: bool,
}

/// What a node's extents count from on the screen.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    /// The corner of its window, or of its page. `None` when the window did
    /// not check out.
    origin: Option<Point>,
    /// The page it is in, when that is a process of its own.
    page: Option<Rect>,
}

pub struct AtspiTree<R: AtspiRead> {
    reader: R,
    windows: Vec<CompWindow>,
    /// App bus name to process id, from `apps`.
    pids: HashMap<String, i32>,
    /// Apps that missed a call in this read: not asked again until the next.
    dead: HashSet<String>,
    /// This read's answers, so nothing is asked twice.
    raws: HashMap<NodeRef, Option<Raw>>,
    places: HashMap<NodeRef, Place>,
    /// This read asks for detail (the PAP bridge), and so follows children
    /// on their parent's own bus only (`followed`).
    detail: bool,
    /// The objects read with detail, in `raws`.
    detailed: HashSet<NodeRef>,
    /// What the last read saw, set aside at `begin_read`; `apps` takes back
    /// what is still true (see `keep_what_is_still_true`).
    kept: HashMap<NodeRef, Option<Raw>>,
    kept_detailed: HashSet<NodeRef>,
    /// The objects this read used, and the ones the last read used.
    used: HashSet<NodeRef>,
    last_used: HashSet<NodeRef>,
    /// When everything was last read in full.
    full_at: Option<Instant>,
    full_every: Duration,
    stats: ReadStats,
    /// `PIKKO_ATSPI_STATS` is set: each read logs its counts.
    log_stats: bool,
    /// The window sizes the last read saw (a resize keeps nothing).
    sizes: HashMap<u32, (u64, u64)>,
    /// The accessibility object each window is, as the compositor says.
    refs: HashMap<u32, NodeRef>,
}

impl<R: AtspiRead> AtspiTree<R> {
    pub fn new(reader: R, windows: Vec<CompWindow>) -> Self {
        Self {
            reader,
            windows,
            pids: HashMap::new(),
            dead: HashSet::new(),
            raws: HashMap::new(),
            places: HashMap::new(),
            detail: false,
            detailed: HashSet::new(),
            kept: HashMap::new(),
            kept_detailed: HashSet::new(),
            used: HashSet::new(),
            last_used: HashSet::new(),
            full_at: None,
            full_every: FULL_READ_EVERY,
            stats: ReadStats::default(),
            log_stats: std::env::var_os("PIKKO_ATSPI_STATS").is_some(),
            sizes: HashMap::new(),
            refs: HashMap::new(),
        }
    }

    /// The accessibility object each compositor window is (window id to
    /// its app's bus name and the window's object path), as the
    /// compositor last said. Windows it doesn't name are matched as before.
    pub fn set_window_refs(&mut self, refs: HashMap<u32, NodeRef>) {
        self.refs = refs;
    }

    /// The accessibility object window `id` is, if the compositor said.
    pub fn window_ref(&self, id: u32) -> Option<&NodeRef> {
        self.refs.get(&id)
    }

    /// The apps may have said nothing of what changed (the accessibility
    /// switch was off), or a click or a key will land by the next read (an
    /// object can move inside its window without a signal): the next read
    /// keeps nothing.
    pub fn note_gap(&mut self) {
        self.full_at = None;
    }

    /// Starts a read: lets every app be asked again, and sets aside what the
    /// last read saw. `apps` takes back what is still true; a read that
    /// never calls `apps` reads everything. The read is plain until
    /// `set_detail` asks for more.
    pub fn begin_read(&mut self, windows: Vec<CompWindow>) {
        if self.log_stats && self.stats != ReadStats::default() {
            let s = self.stats;
            eprintln!(
                "atspi read: asked {}, kept {}, refreshed {}, changed {}, full {}",
                s.asked, s.kept, s.refreshed, s.changed, s.full
            );
        }
        self.stats = ReadStats::default();
        self.windows = windows;
        self.dead.clear();
        self.kept = std::mem::take(&mut self.raws);
        self.kept_detailed = std::mem::take(&mut self.detailed);
        self.last_used = std::mem::take(&mut self.used);
        self.places.clear();
        self.reader.begin_read();
        self.set_detail(false);
    }

    /// Listen to the apps' events while a session reads; stop at its end
    /// (the helper, `pap_config` and `pap_end`). Not listening, every read
    /// is whole.
    pub fn set_listening(&mut self, on: bool) {
        self.reader.set_listening(on);
    }

    /// How long a read may keep what earlier reads saw (`FULL_READ_EVERY`;
    /// tests set it).
    pub fn set_full_read_every(&mut self, every: Duration) {
        self.full_every = every;
    }

    /// The last read's counts.
    pub fn stats(&self) -> ReadStats {
        self.stats
    }

    /// Takes back what the last read saw and is still true, before this
    /// read asks the bus for anything (AT-SPI events, Task 8's working
    /// cost): an object kept must have been used by the last read, belong to
    /// an app whose events the reader trusts, not have said it changed, and
    /// have been read with detail if this read wants it. When its app said
    /// anything at all since, its extents are asked again (one batch, one
    /// call an object): a scroll moves rows, and only the list or the scroll
    /// bar says so. A quiet app costs nothing. Everything is read again when
    /// the reader can't tell what changed, when a window changed size,
    /// after `note_gap`, and at least every `full_every`.
    /// An app's root is never kept: it lists the app's windows.
    fn keep_what_is_still_true(&mut self, apps: &[AtspiApp]) {
        let kept = std::mem::take(&mut self.kept);
        let kept_detailed = std::mem::take(&mut self.kept_detailed);
        let last_used = std::mem::take(&mut self.last_used);
        // A window that changed size moved its objects without a word.
        let sizes: HashMap<u32, (u64, u64)> = self
            .windows
            .iter()
            .map(|w| (w.id, (w.rect.width.to_bits(), w.rect.height.to_bits())))
            .collect();
        let resized = sizes
            .iter()
            .any(|(id, s)| self.sizes.get(id).is_some_and(|old| old != s));
        self.sizes = sizes;
        let (objects, steady) = match self.reader.changes() {
            Changes::Known { objects, steady } => (objects, steady),
            Changes::Unknown => {
                self.stats.full = true;
                self.full_at = Some(Instant::now());
                return;
            }
        };
        self.stats.changed = objects.len();
        if resized || self.full_at.is_none_or(|t| t.elapsed() >= self.full_every) {
            self.stats.full = true;
            self.full_at = Some(Instant::now());
            return;
        }
        let roots: HashSet<&NodeRef> = apps.iter().map(|a| &a.root).collect();
        let loud: HashSet<&String> = objects.iter().map(|n| &n.bus).collect();
        let fragile = fragile(&kept);
        let keep: Vec<(NodeRef, Raw)> = kept
            .into_iter()
            .filter_map(|(n, raw)| Some((n, raw?)))
            .filter(|(n, _)| {
                steady.contains(&n.bus)
                    && last_used.contains(n)
                    && !objects.contains(n)
                    && !roots.contains(n)
                    && !fragile.contains(n)
                    && (!self.detail || kept_detailed.contains(n))
            })
            .collect();
        let (quiet, keep): (Vec<_>, Vec<_>) =
            keep.into_iter().partition(|(n, _)| !loud.contains(&n.bus));
        for (n, raw) in quiet {
            if kept_detailed.contains(&n) {
                self.detailed.insert(n.clone());
            }
            self.stats.kept += 1;
            self.raws.insert(n, Some(raw));
        }
        if keep.is_empty() {
            return;
        }
        let nodes: Vec<NodeRef> = keep.iter().map(|(n, _)| n.clone()).collect();
        let fresh = self.reader.refresh_many(&nodes);
        self.stats.refreshed += nodes.len();
        for ((n, mut raw), now) in keep.into_iter().zip(fresh) {
            // One that doesn't answer now is read again in full.
            let Some(now) = now else { continue };
            // What it is changed: it is read again in full.
            if now.role != raw.role {
                continue;
            }
            // A text field found around a password field stays secure.
            let wrapped = raw.states.iter().any(|s| s == "secure");
            raw.states = now.states;
            if wrapped && !raw.states.iter().any(|s| s == "secure") {
                raw.states.push("secure".into());
            }
            // Text it may now hold, or secure now: read again in full.
            if is_secure(&raw.role, &raw.states) || may_read_text(&raw.role, &raw.states) {
                continue;
            }
            raw.is_default = raw.states.iter().any(|s| s == "default");
            raw.rel_extents = now.rel_extents;
            if kept_detailed.contains(&n) {
                self.detailed.insert(n.clone());
            }
            self.stats.kept += 1;
            self.raws.insert(n, Some(raw));
        }
    }

    /// Makes this read also ask for the detail fields of `Raw` (the PAP
    /// bridge). Call it right after `begin_read`, before anything is read.
    /// A detailed read follows children on their parent's bus only.
    pub fn set_detail(&mut self, on: bool) {
        self.detail = on;
        self.reader.set_detail(on);
    }

    /// The children of `parent` this read follows. An app names its own
    /// children, and may name an object on another app's bus (an embedded
    /// plug, or a hostile reference into a never-show app). A detailed read
    /// never follows those: nothing at all is asked of the other app, and
    /// the bridge marks the parent as cut. A plain read follows all, as
    /// before.
    fn followed(&self, parent: &NodeRef, kids: Vec<NodeRef>) -> Vec<NodeRef> {
        if self.detail {
            kids.into_iter().filter(|k| k.bus == parent.bus).collect()
        } else {
            kids
        }
    }

    /// What this read already got for `n`, without asking the bus: None if
    /// it wasn't asked for or didn't answer.
    pub fn cached(&self, n: &NodeRef) -> Option<&Raw> {
        self.raws.get(n).and_then(Option::as_ref)
    }

    /// The apps on the bus; remembers which process each one is.
    pub fn apps(&mut self) -> Option<Vec<AtspiApp>> {
        let apps = self.reader.app_roots()?;
        for a in &apps {
            if let Some(pid) = a.pid {
                self.pids.insert(a.root.bus.clone(), pid);
            }
        }
        // The apps' answers came after any event they sent before: what
        // they said changed is all in by now.
        self.keep_what_is_still_true(&apps);
        Some(apps)
    }

    pub fn reader_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// The bridge found `n` secure by its words on an outside page (Task
    /// 44g): the reader remembers it as a field that was a password, and
    /// what this read holds of it is secure now, with no text, so a later
    /// read that keeps it keeps it so.
    pub fn mark_secure(&mut self, n: &NodeRef) {
        if let Some(Some(raw)) = self.raws.get_mut(n) {
            self.reader.remember_secure(n, raw);
            if !raw.states.iter().any(|s| s == "secure") {
                raw.states.push("secure".into());
            }
            raw.value = None;
        }
    }

    /// The tree path of the first node under `roots` that has keyboard focus,
    /// numbered as `read_app` numbers it (the root's index among `roots`, then
    /// child indexes), looking at no more than `cap` nodes.
    pub fn focused_path(&mut self, roots: &[NodeRef], cap: usize) -> Option<Vec<usize>> {
        self.find_focused(roots, cap).map(|(path, _)| path)
    }

    /// The first node under `roots` that has keyboard focus, as the bus names it.
    pub fn focused_node(&mut self, roots: &[NodeRef], cap: usize) -> Option<NodeRef> {
        self.find_focused(roots, cap).map(|(_, node)| node)
    }

    fn find_focused(&mut self, roots: &[NodeRef], cap: usize) -> Option<(Vec<usize>, NodeRef)> {
        let mut stack: Vec<(NodeRef, Vec<usize>)> = roots
            .iter()
            .enumerate()
            .rev()
            .map(|(i, r)| (r.clone(), vec![i]))
            .collect();
        let mut looked_at = 0usize;
        while let Some((n, path)) = stack.pop() {
            looked_at += 1;
            if looked_at > cap {
                return None;
            }
            let Some(raw) = self.fetch(&n) else { continue };
            if raw.states.iter().any(|s| s == "focused") {
                return Some((path, n));
            }
            for (i, k) in self.followed(&n, raw.children).iter().enumerate().rev() {
                let mut p = path.clone();
                p.push(i);
                stack.push((k.clone(), p));
            }
        }
        None
    }

    /// Asks the reader about `kids` and, in a second batch, their children,
    /// all at once, before the walker gets to them one by one: a long
    /// list's rows and their labels cost two batches, not a round trip
    /// each. At most `PREFETCH_CAP` objects; what is known already, and
    /// apps that missed a call, are not asked.
    fn prefetch(&mut self, parent: &NodeRef, kids: Vec<NodeRef>) {
        let mut level = vec![(parent.clone(), kids)];
        let mut left = PREFETCH_CAP;
        for _ in 0..2 {
            let mut want: Vec<NodeRef> = Vec::new();
            for (p, ks) in level {
                for k in self.followed(&p, ks) {
                    if want.len() < left
                        && !self.raws.contains_key(&k)
                        && !self.dead.contains(&k.bus)
                        && !want.contains(&k)
                    {
                        want.push(k);
                    }
                }
            }
            // One object is no batch: the walker asks for it itself.
            if want.len() < 2 {
                return;
            }
            left -= want.len();
            let got = self.reader.raw_many(&want);
            self.stats.asked += want.len();
            level = Vec::new();
            for (k, r) in want.into_iter().zip(got) {
                match &r {
                    Some(raw) => level.push((k.clone(), raw.children.clone())),
                    None => {
                        self.dead.insert(k.bus.clone());
                    }
                }
                if self.detail {
                    self.detailed.insert(k.clone());
                }
                self.raws.insert(k, r);
            }
        }
    }

    fn fetch(&mut self, n: &NodeRef) -> Option<Raw> {
        self.used.insert(n.clone());
        if let Some(known) = self.raws.get(n) {
            return known.clone();
        }
        if self.dead.contains(&n.bus) {
            return None;
        }
        let r = self.reader.raw(n);
        self.stats.asked += 1;
        if r.is_none() {
            self.dead.insert(n.bus.clone());
        }
        if self.detail {
            self.detailed.insert(n.clone());
        }
        self.raws.insert(n.clone(), r.clone());
        // Whatever walks the tree next (the default-button search, the
        // focus search or the walker) finds the children read already. An
        // app's root lists its windows, which are read one at a time (a
        // window that doesn't answer stops the app's read).
        if let Some(raw) = &r
            && raw.role != "application"
        {
            self.prefetch(n, raw.children.clone());
        }
        r
    }

    /// The compositor window an AT-SPI window is, if it is exactly one and the
    /// sizes agree: its screen origin.
    fn window_place(&self, n: &NodeRef, raw: &Raw, is_sheet: bool) -> Option<Place> {
        let inherited = self.places.get(n).copied();
        let rel = raw.rel_extents?;
        // The window the compositor says this object is (a window of the
        // same process): that one or none.
        let pid = self.pids.get(&n.bus).copied();
        let claimed = self.refs.iter().find_map(|(id, r)| {
            (r == n)
                .then(|| self.windows.iter().find(|w| w.id == *id))
                .flatten()
                // Believed only for an app whose process is known.
                .filter(|w| pid.is_some_and(|p| w.pid == p))
        });
        if let Some(w) = claimed {
            return window_origin_ok(w.rect, (rel.width, rel.height)).then_some(Place {
                origin: Some(surface_origin(w.rect, rel)),
                page: None,
            });
        }
        // A window the compositor says is another object isn't this one.
        let ours: Vec<&CompWindow> = self
            .windows
            .iter()
            .filter(|w| pid.is_none_or(|p| w.pid == p))
            .filter(|w| !self.refs.contains_key(&w.id))
            .collect();
        let titled: Vec<&CompWindow> = ours
            .iter()
            .copied()
            .filter(|w| w.title == raw.name)
            .collect();
        // A dialog the compositor knows nothing of is drawn inside its parent.
        if is_sheet && titled.is_empty() {
            return inherited;
        }
        let pool = if titled.is_empty() { ours } else { titled };
        let fits: Vec<&CompWindow> = pool
            .into_iter()
            .filter(|w| window_origin_ok(w.rect, (rel.width, rel.height)))
            .collect();
        let first = fits.first()?;
        // Two different windows that both fit: can't tell which, so none.
        if fits.iter().any(|w| w.rect != first.rect) {
            return None;
        }
        Some(Place {
            origin: Some(surface_origin(first.rect, rel)),
            page: None,
        })
    }
}

/// Where the surface a window's objects count from is on screen. A window
/// that draws its own shadow (client-side decorations, as Firefox's) gives
/// its own extents from the shadow's corner, `(26, 23)` say, while the
/// compositor's rectangle is the window without it: the surface starts that
/// far up and left of the compositor's window. A window with none gives
/// `(0, 0)`, and the two are the same.
fn surface_origin(window: Rect, rel: Rect) -> Point {
    let shadow = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    Point {
        x: window.x - shadow(rel.x),
        y: window.y - shadow(rel.y),
    }
}

/// What of `f` is inside `page`: no area when it is scrolled out whole.
fn cut(f: Rect, page: Rect) -> Rect {
    let (x, y) = (f.x.max(page.x), f.y.max(page.y));
    let (right, bottom) = (
        (f.x + f.width).min(page.x + page.width),
        (f.y + f.height).min(page.y + page.height),
    );
    Rect {
        x,
        y,
        width: (right - x).max(0.0),
        height: (bottom - y).max(0.0),
    }
}

fn is_window(ax_role: &str) -> bool {
    ax_role == "AXWindow" || ax_role == "AXSheet"
}

impl<R: AtspiRead> Tree for AtspiTree<R> {
    type Node = NodeRef;

    fn read(&mut self, n: &NodeRef) -> Option<(NodeInfo, Vec<NodeRef>)> {
        let raw = self.fetch(n)?;
        let multi_line = raw.states.iter().any(|s| s == "multi line");
        let role = translate_role_with_states(&raw.role, multi_line);
        let secure = is_secure_role(&raw.role);
        let place = if is_window(role) {
            self.window_place(n, &raw, role == "AXSheet")
        } else {
            self.places.get(n).copied()
        }
        .unwrap_or_default();
        let frame = place
            .origin
            .zip(raw.rel_extents)
            .and_then(|(o, rel)| screen_frame(o, rel));
        let page = frame
            .filter(|f| f.width > 0.0 && f.height > 0.0)
            .map(|f| Place {
                origin: Some(Point { x: f.x, y: f.y }),
                page: Some(f),
            });
        for k in &raw.children {
            let own = if k.bus == n.bus { None } else { page };
            self.places.insert(k.clone(), own.unwrap_or(place));
        }
        // A password box is covered whole, wherever it is.
        let frame = match (frame, place.page) {
            (Some(f), Some(page)) if !secure => Some(cut(f, page)),
            _ => frame,
        };
        let name = element_name(&NameParts {
            role,
            title: &raw.name,
            secure,
            ..Default::default()
        });
        let enabled = raw
            .states
            .iter()
            .any(|s| s == "enabled" || s == "sensitive");
        let info = NodeInfo {
            role: role.into(),
            title: name.clone(),
            name,
            secure,
            frame,
            enabled,
        };
        Some((info, self.followed(n, raw.children)))
    }

    fn default_button(&mut self, window: &NodeRef) -> DefaultButton<NodeRef> {
        let mut stack = vec![window.clone()];
        let mut looked_at = 0usize;
        let mut unknown = false;
        while let Some(n) = stack.pop() {
            looked_at += 1;
            if looked_at > DEFAULT_SEARCH_CAP {
                unknown = true;
                break;
            }
            let Some(raw) = self.fetch(&n) else {
                unknown = true;
                continue;
            };
            let multi_line = raw.states.iter().any(|s| s == "multi line");
            let role = translate_role_with_states(&raw.role, multi_line);
            if n != *window {
                if raw.is_default || raw.states.iter().any(|s| s == "default") {
                    return DefaultButton::Known(Some(n));
                }
                // A dialog under the window has its own default button.
                if is_window(role) {
                    continue;
                }
            }
            let kids = self.followed(&n, raw.children);
            stack.extend(kids.into_iter().rev());
        }
        if unknown {
            DefaultButton::Unknown
        } else {
            DefaultButton::Known(None)
        }
    }

    fn window_number(&mut self, _n: &NodeRef) -> Option<u32> {
        None
    }
}
