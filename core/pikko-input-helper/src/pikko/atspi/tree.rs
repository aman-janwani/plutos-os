//! `AtspiTree`: an `AtspiRead` plus the compositor's windows, as the
//! `walk::Tree` the shared walker reads.
//!
//! GTK 4 on Wayland gives no screen coordinates: extents are relative to the
//! window. A node's screen frame is therefore the origin of the compositor
//! window it is drawn in plus its relative extents, and only when the AT-SPI
//! window and the compositor window agree in size (R15). Otherwise the node
//! has no frame, which `walk.rs` takes to mean the window is hidden whole.
//!
//! Following (Task 41). A detailed read (the PAP bridge) keeps what it got,
//! and the next detailed read asks the bus only for the objects a change
//! signal named since (`AtspiRead::changes`), for objects it hasn't seen,
//! and for fields that take text (typed text isn't followed).
//! It walks afresh, asking for everything again, when the reader may have
//! missed a signal (or doesn't follow them), when a window changed size
//! (its objects' extents move without a signal from some toolkits), when
//! the accessibility switch was off between reads (`note_gap`), and at
//! least every `fresh_every`, so an app that changes without saying so is
//! caught within that time. The read a click or a key lands by walks
//! afresh too (the helper notes a gap first): an object can move inside its
//! window without a signal. A plain read (the screenshot loop) never uses
//! or changes what is kept.
//!
//! The compositor may say which accessibility object a window is
//! (`set_window_refs`, from GTK's `gtk_surface1.set_a11y_properties`):
//! that window is then matched to its own tree, never by its title.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use pikko_agent::computer::Point;

use super::{AtspiApp, AtspiRead, Changes, NodeRef, Raw};
use crate::logic::{NameParts, element_name};
use crate::pikko::atspi_roles::{is_secure_role, translate_role_with_states};
use crate::pikko::frames::{screen_frame, window_origin_ok};
use crate::pikko::windows::CompWindow;
use crate::walk::{DefaultButton, NodeInfo, Tree};

/// Most nodes looked at when searching a window for its default button.
const DEFAULT_SEARCH_CAP: usize = 5000;

/// A detailed read walks afresh at least this often (the default of
/// `AtspiTree::set_fresh_every`).
pub const FRESH_EVERY: Duration = Duration::from_secs(15);
/// At most this many objects are kept between reads; past it the next
/// read walks afresh.
const KEPT_MAX: usize = 50_000;

pub struct AtspiTree<R: AtspiRead> {
    reader: R,
    windows: Vec<CompWindow>,
    /// App bus name to process id, from `apps`.
    pids: HashMap<String, i32>,
    /// Apps that missed a call in this read: not asked again until the next.
    dead: HashSet<String>,
    /// This read's answers, so nothing is asked twice.
    raws: HashMap<NodeRef, Option<Raw>>,
    /// The screen origin of the window each node is drawn in; `None` when
    /// that window did not check out.
    origin: HashMap<NodeRef, Option<Point>>,
    /// This read asks for detail (the PAP bridge), and so follows children
    /// on their parent's own bus only (`followed`).
    detail: bool,
    /// What the last detailed reads got, kept while change signals say
    /// nothing changed (see the module docs).
    kept: HashMap<NodeRef, Raw>,
    /// When a detailed read last walked afresh.
    walked: Option<Instant>,
    /// The window sizes the last detailed read saw.
    sizes: HashMap<u32, (u64, u64)>,
    fresh_every: Duration,
    /// The next detailed read walks afresh.
    gap: bool,
    /// The last detailed read asked the bus for nothing it had kept.
    followed_last: bool,
    /// Objects the current (or last) detailed read asked the bus about.
    asked: usize,
    /// Why the last detailed read walked afresh.
    fresh_reason: Option<&'static str>,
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
            origin: HashMap::new(),
            detail: false,
            kept: HashMap::new(),
            walked: None,
            sizes: HashMap::new(),
            fresh_every: FRESH_EVERY,
            gap: true,
            followed_last: false,
            asked: 0,
            fresh_reason: None,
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

    /// How long kept objects may be used before a detailed read walks
    /// afresh.
    pub fn set_fresh_every(&mut self, every: Duration) {
        self.fresh_every = every;
    }

    /// Change signals may have been missed (the accessibility switch was
    /// off, or a session ended): the next detailed read walks afresh.
    pub fn note_gap(&mut self) {
        self.gap = true;
    }

    /// The last detailed read used what was kept (it didn't walk afresh).
    pub fn followed_last(&self) -> bool {
        self.followed_last
    }

    /// Why the last detailed read walked afresh (None: it followed).
    pub fn fresh_reason(&self) -> Option<&'static str> {
        self.fresh_reason
    }

    /// How many objects the last detailed read asked the bus about.
    pub fn asked_last(&self) -> usize {
        self.asked
    }

    /// Stops following change signals and forgets what was kept.
    pub fn stop_following(&mut self) {
        self.reader.stop_following();
        self.kept.clear();
        self.gap = true;
    }

    /// Starts a read: forgets what the last one saw and lets every app be
    /// asked again. The read is plain until `set_detail` asks for more.
    pub fn begin_read(&mut self, windows: Vec<CompWindow>) {
        self.windows = windows;
        self.dead.clear();
        self.raws.clear();
        self.origin.clear();
        self.reader.begin_read();
        self.set_detail(false);
    }

    /// Makes this read also ask for the detail fields of `Raw` (the PAP
    /// bridge). Call it right after `begin_read`, before anything is read.
    /// A detailed read follows children on their parent's bus only.
    pub fn set_detail(&mut self, on: bool) {
        self.detail = on;
        self.reader.set_detail(on);
        if on {
            self.follow();
        }
    }

    /// The start of a detailed read: what was kept and is still good goes
    /// into this read's answers, so the walk asks the bus for nothing else.
    fn follow(&mut self) {
        let sizes: HashMap<u32, (u64, u64)> = self
            .windows
            .iter()
            .map(|w| (w.id, (w.rect.width.to_bits(), w.rect.height.to_bits())))
            .collect();
        let resized = sizes
            .iter()
            .any(|(id, s)| self.sizes.get(id).is_some_and(|old| old != s));
        self.sizes = sizes;
        self.asked = 0;
        let old = self.walked.is_none_or(|t| t.elapsed() >= self.fresh_every);
        let fresh = match self.reader.changes() {
            Changes::Unknown => true,
            Changes::Since(dirty) => {
                for n in &dirty {
                    self.kept.remove(n);
                }
                false
            }
        };
        // Typed text isn't followed (nobody's typing is asked of the bus):
        // a field that takes text is read afresh every time.
        self.kept
            .retain(|_, raw| !raw.states.iter().any(|s| s == "editable"));
        // Every reason is taken, so a gap isn't left for the next read.
        let gap = std::mem::take(&mut self.gap);
        let full = self.kept.len() > KEPT_MAX;
        self.fresh_reason = [
            (fresh, "the reader may have missed a signal"),
            (resized, "a window changed size"),
            (old, "the last fresh walk is old"),
            (gap, "the accessibility switch was off"),
            (full, "too much is kept"),
        ]
        .iter()
        .find(|(why, _)| *why)
        .map(|(_, words)| *words);
        if self.fresh_reason.is_some() {
            self.kept.clear();
            self.walked = Some(Instant::now());
            self.followed_last = false;
        } else {
            self.followed_last = true;
        }
        self.raws = self
            .kept
            .iter()
            .map(|(k, v)| (k.clone(), Some(v.clone())))
            .collect();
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
        Some(apps)
    }

    pub fn reader_mut(&mut self) -> &mut R {
        &mut self.reader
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

    fn fetch(&mut self, n: &NodeRef) -> Option<Raw> {
        if let Some(known) = self.raws.get(n) {
            return known.clone();
        }
        if self.dead.contains(&n.bus) {
            return None;
        }
        let r = self.reader.raw(n);
        if r.is_none() {
            self.dead.insert(n.bus.clone());
        }
        if self.detail {
            self.asked += 1;
            match &r {
                Some(raw) => self.kept.insert(n.clone(), raw.clone()),
                None => self.kept.remove(n),
            };
        }
        self.raws.insert(n.clone(), r.clone());
        r
    }

    /// The compositor window an AT-SPI window is, if it is exactly one and the
    /// sizes agree: its screen origin.
    fn window_origin(&self, n: &NodeRef, raw: &Raw, is_sheet: bool) -> Option<Point> {
        let inherited = self.origin.get(n).copied().flatten();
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
            return window_origin_ok(w.rect, (rel.width, rel.height)).then_some(Point {
                x: w.rect.x,
                y: w.rect.y,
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
        Some(Point {
            x: first.rect.x,
            y: first.rect.y,
        })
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
        let origin = if is_window(role) {
            self.window_origin(n, &raw, role == "AXSheet")
        } else {
            self.origin.get(n).copied().flatten()
        };
        for k in &raw.children {
            self.origin.insert(k.clone(), origin);
        }
        let frame = origin
            .zip(raw.rel_extents)
            .and_then(|(o, rel)| screen_frame(o, rel));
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
