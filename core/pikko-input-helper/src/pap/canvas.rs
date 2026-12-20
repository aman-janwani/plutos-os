//! The pictures of one canvas node (PAP Task 35), pure apart from the
//! clock it is given, so it is tested on every system.
//!
//! A canvas session keeps the last picture of its canvas and the hash of
//! each of its tiles (`[pap] tile_px` square, `crate::pikko::tiles`). It is
//! damage-driven: the compositor says which pixels of the screen changed
//! (`damage`), and only damage on the canvas makes a new copy due. Copies
//! are capped at `[pap] canvas_fps` a second, and while nothing on the
//! canvas changes none is taken at all: the kept picture still shows it.
//! Each copy's secure and hidden parts (the tree's secure nodes, password
//! fields, hidden nodes and protected panes) are black before anything is
//! hashed or kept, and only the tiles whose pixels changed count as sent
//! again. The teaching layer is never in a copy: every copy is taken with
//! it hidden (`crate::pikko::teach`, Task 31).
//!
//! A session is for one canvas where it is: one that moved or changed
//! size, or a different mask (the apps the picture may show), starts
//! afresh. All of them go when the session's rights change or it ends.
//! The kept picture is sent again only under the same black-out it was
//! taken with (`BlackOut`: the focus rule and the windows over it), so a
//! change of focus or stacking that draws nothing on the canvas still
//! gives a new picture through today's black-out (Task 35 fix round 1).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use pap_tree::{Mirror, RectI, Role, States};
use pikko_agent::computer::pap::PapConfig;

use crate::pikko::layout::{BlackOut, RgbaFrame};
use crate::pikko::tiles::{self, PxRect, TileId};

/// What the canvas sessions take from agentd's `[pap]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasConfig {
    /// The side of a tile, in pixels (`tile_px`).
    pub tile_px: u32,
    /// Copies a second at most (`canvas_fps`).
    pub fps: u8,
}

impl CanvasConfig {
    pub fn of(c: &PapConfig) -> CanvasConfig {
        CanvasConfig {
            tile_px: u32::from(c.tile_px).max(1),
            fps: c.canvas_fps.max(1),
        }
    }

    /// The least time between two copies.
    pub fn gap(&self) -> Duration {
        Duration::from_secs(1) / u32::from(self.fps.max(1))
    }
}

impl Default for CanvasConfig {
    fn default() -> Self {
        CanvasConfig::of(&PapConfig::default())
    }
}

/// Whether a canvas needs a new copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Nothing on it changed since the kept picture: no copy.
    Idle,
    /// It changed, but the last copy was too recent: not before this long.
    Wait(Duration),
    /// Copy it now.
    Now,
}

/// One tile whose pixels changed, in the canvas's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub id: TileId,
    pub rect: PxRect,
    pub hash: u64,
}

/// One canvas's pictures. See the module docs.
#[derive(Debug)]
pub struct CanvasSession {
    /// The canvas in its screen picture's pixels.
    area: PxRect,
    cfg: CanvasConfig,
    /// The apps its pictures may show (the compositor's mask).
    mask: Vec<String>,
    last: Option<Instant>,
    /// Damage on the canvas since the kept picture, in its pixels.
    pending: Vec<PxRect>,
    hashes: HashMap<TileId, u64>,
    kept: Option<RgbaFrame>,
    /// The black-out the kept picture was taken under.
    seen: Option<BlackOut>,
    copies: u64,
}

impl CanvasSession {
    pub fn new(area: PxRect, cfg: CanvasConfig, mask: Vec<String>) -> CanvasSession {
        CanvasSession {
            area,
            cfg,
            mask,
            last: None,
            pending: Vec::new(),
            hashes: HashMap::new(),
            kept: None,
            seen: None,
            copies: 0,
        }
    }

    /// The canvas in its screen picture's pixels.
    pub fn area(&self) -> PxRect {
        self.area
    }

    /// The compositor says these pixels of the screen picture changed: the
    /// parts on the canvas make a copy due.
    pub fn damage(&mut self, rects: &[PxRect]) {
        self.pending
            .extend(rects.iter().filter_map(|r| r.within(&self.area)));
    }

    /// Whether to copy at `now`: never while nothing on the canvas changed
    /// since the kept picture, and never sooner than `1 / canvas_fps` after
    /// the last copy.
    pub fn due(&self, now: Instant) -> Due {
        if self.kept.is_some() && self.pending.is_empty() {
            return Due::Idle;
        }
        match self.last.map(|t| t + self.cfg.gap()) {
            Some(next) if now < next => Due::Wait(next - now),
            _ => Due::Now,
        }
    }

    /// How long until the cap allows the next copy (zero: now). The first
    /// copy may come at once.
    pub fn next_copy_in(&self, now: Instant) -> Duration {
        self.last
            .map(|t| (t + self.cfg.gap()).saturating_duration_since(now))
            .unwrap_or_default()
    }

    /// A copy of the screen (`screen`, the picture `area` is in), taken at
    /// `now`: the canvas is cut out of it, `secure` (in the screen
    /// picture's pixels) is painted black, and the result is kept. Gives
    /// the tiles whose pixels changed since they were last kept, all of
    /// them the first time. None when the canvas isn't in the picture.
    pub fn take(
        &mut self,
        screen: &RgbaFrame,
        secure: &[PxRect],
        now: Instant,
        seen: BlackOut,
    ) -> Option<Vec<Tile>> {
        let mut pic = tiles::crop(screen, &self.area)?;
        if (pic.width, pic.height) != (self.area.w, self.area.h) {
            return None;
        }
        let black: Vec<PxRect> = secure.iter().filter_map(|r| r.within(&self.area)).collect();
        tiles::black_out(&mut pic, &black);
        let mut changed = Vec::new();
        for id in tiles::all_tiles(pic.width, pic.height, self.cfg.tile_px) {
            let Some(rect) = tiles::tile_rect(id, self.cfg.tile_px, pic.width, pic.height) else {
                continue;
            };
            let hash = tiles::tile_hash(&pic, &rect);
            if self.hashes.insert(id, hash) != Some(hash) {
                changed.push(Tile { id, rect, hash });
            }
        }
        self.kept = Some(pic);
        self.seen = Some(seen);
        self.pending.clear();
        self.last = Some(now);
        self.copies += 1;
        Some(changed)
    }

    /// The last picture of the canvas, secure parts black.
    pub fn kept(&self) -> Option<&RgbaFrame> {
        self.kept.as_ref()
    }

    /// The kept picture, if it was taken under the black-out `seen`
    /// (today's): else None, and a new copy must be taken.
    pub fn kept_for(&self, seen: &BlackOut) -> Option<&RgbaFrame> {
        self.kept
            .as_ref()
            .filter(|_| self.seen.as_ref() == Some(seen))
    }

    /// How many copies were taken.
    pub fn copies(&self) -> u64 {
        self.copies
    }
}

/// The canvas sessions, one per canvas node.
#[derive(Debug, Default)]
pub struct Canvases {
    sessions: HashMap<u64, CanvasSession>,
    /// Counts `clear`s: a copy that began before one (the rights changed
    /// or the session ended meanwhile) is neither kept nor sent.
    epoch: u64,
}

impl Canvases {
    /// Node `node`'s session, a fresh one if it had none or its canvas
    /// moved, changed size, has another `[pap]` or another mask.
    pub fn session(
        &mut self,
        node: u64,
        area: PxRect,
        cfg: CanvasConfig,
        mask: &[String],
    ) -> &mut CanvasSession {
        let s = self
            .sessions
            .entry(node)
            .or_insert_with(|| CanvasSession::new(area, cfg, mask.to_vec()));
        if s.area != area || s.cfg != cfg || s.mask != mask {
            *s = CanvasSession::new(area, cfg, mask.to_vec());
        }
        s
    }

    /// Node `node`'s session, if it has one.
    pub fn get(&self, node: u64) -> Option<&CanvasSession> {
        self.sessions.get(&node)
    }

    /// Every session goes (the rights changed, or the session ended).
    pub fn clear(&mut self) {
        self.sessions.clear();
        self.epoch += 1;
    }

    /// Node `node`'s session goes; the next is fresh.
    pub fn forget(&mut self, node: u64) {
        self.sessions.remove(&node);
    }

    /// See `epoch`.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

/// The bounds (screen points) of what no picture may show in tree `m`, as
/// agentd blacks out a whole picture (`hidden_elements`): every node of a
/// protected pane (role `Pane`, not a shell surface), and every hidden,
/// secure or password node.
///
/// A window hidden whole is black over its whole rectangle, even where an
/// allowed window in front covers it: this over-masks (a canvas window
/// above a hidden app's window loses that part), but fails closed and is
/// what agentd's redaction of a whole picture does too. Using
/// `keep_only`'s stacking instead would be a follow-up.
pub fn secure_bounds(m: &Mirror) -> Vec<RectI> {
    let Some(root) = m.root() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for w in root.children.iter().filter_map(|c| m.node(*c)) {
        let protected =
            w.role == Role::Pane && !w.key.as_deref().is_some_and(|k| k.starts_with("shell."));
        let mut stack = vec![w.id];
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = stack.pop() {
            let Some(n) = m.node(id).filter(|_| seen.insert(id)) else {
                continue;
            };
            if (protected || n.states.contains(States::HIDDEN) || n.is_secure())
                && let Some(b) = n.bounds
            {
                out.push(b);
            }
            stack.extend(n.children.iter().copied());
        }
    }
    out
}

/// Node `node` of tree `m` as a canvas to copy: its bounds (screen
/// points) and the window node it is in (a child of the root). None when
/// it isn't a canvas with bounds, or lies under a hidden or secure node
/// (nothing of it may be shown).
pub fn canvas_in(m: &Mirror, node: u64) -> Option<(RectI, u64)> {
    let n = m.node(node)?;
    if n.role != Role::Canvas || n.states.contains(States::HIDDEN) || n.is_secure() {
        return None;
    }
    let bounds = n.bounds?;
    let root = m.root()?;
    // Up from the node to the root's child it hangs under.
    let mut parent = HashMap::with_capacity(m.len());
    for p in m.iter() {
        for c in &p.children {
            parent.insert(*c, p.id);
        }
    }
    let mut at = node;
    for _ in 0..=m.len() {
        let up = *parent.get(&at)?;
        if up == root.id {
            let w = m.node(at)?;
            let shown = w.role == Role::Window && !w.states.contains(States::HIDDEN);
            return shown.then_some((bounds, at));
        }
        let p = m.node(up)?;
        if p.states.contains(States::HIDDEN) || p.is_secure() {
            return None;
        }
        at = up;
    }
    None
}
