//! Damage tiles (PAP Task 35), as plain numbers (every platform compiles
//! this): the picture of a canvas is cut into square tiles of `tile_px`
//! pixels (`[pap] tile_px`, 64 by default, F50), counted from the
//! canvas's top left corner. A change the compositor reports (a damage
//! rectangle) touches the tiles it overlaps; a tile's hash tells whether
//! its pixels changed since it was last sent. Also: cropping a picture,
//! blacking parts of it out, and shrinking it to a width.

use std::collections::BTreeSet;

use super::layout::RgbaFrame;

/// A rectangle in a picture's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PxRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl PxRect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> PxRect {
        PxRect { x, y, w, h }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.h)
    }

    /// The part of both; None when they don't overlap.
    pub fn intersect(&self, other: &PxRect) -> Option<PxRect> {
        let (x0, y0) = (self.x.max(other.x), self.y.max(other.y));
        let (x1, y1) = (
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        if x1 > x0 && y1 > y0 {
            Some(PxRect::new(x0, y0, x1 - x0, y1 - y0))
        } else {
            None
        }
    }

    /// This rectangle, given in a bigger picture's pixels, in the pixels of
    /// `area` (a part of that picture), cut to it. None when outside.
    pub fn within(&self, area: &PxRect) -> Option<PxRect> {
        let r = self.intersect(area)?;
        Some(PxRect::new(r.x - area.x, r.y - area.y, r.w, r.h))
    }
}

/// One tile: its column and row in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub col: u32,
    pub row: u32,
}

/// The pixels of tile `id` in a picture of `w` by `h`: `tile_px` square,
/// less at the right and bottom edges. None for a tile outside it.
pub fn tile_rect(id: TileId, tile_px: u32, w: u32, h: u32) -> Option<PxRect> {
    let t = tile_px.max(1);
    let (x, y) = (id.col.checked_mul(t)?, id.row.checked_mul(t)?);
    if x < w && y < h {
        Some(PxRect::new(x, y, t.min(w - x), t.min(h - y)))
    } else {
        None
    }
}

/// Every tile of a picture of `w` by `h`, row by row.
pub fn all_tiles(w: u32, h: u32, tile_px: u32) -> Vec<TileId> {
    let t = tile_px.max(1);
    let (cols, rows) = (w.div_ceil(t), h.div_ceil(t));
    (0..rows)
        .flat_map(|row| (0..cols).map(move |col| TileId { col, row }))
        .collect()
}

/// The tiles of a picture of `w` by `h` that the `damage` rectangles (in
/// its pixels) touch. Damage outside the picture touches nothing.
pub fn tiles_touching(damage: &[PxRect], w: u32, h: u32, tile_px: u32) -> BTreeSet<TileId> {
    let t = tile_px.max(1);
    let all = PxRect::new(0, 0, w, h);
    let mut out = BTreeSet::new();
    for d in damage.iter().filter_map(|d| d.intersect(&all)) {
        for row in d.y / t..=(d.bottom() - 1) / t {
            for col in d.x / t..=(d.right() - 1) / t {
                out.insert(TileId { col, row });
            }
        }
    }
    out
}

/// A hash of the pixels of `r` in `frame` (FNV-1a, 64 bits): equal
/// pixels, equal hash. Never sent anywhere; it only tells the helper
/// whether a tile changed.
pub fn tile_hash(frame: &RgbaFrame, r: &PxRect) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    // The size goes in too, so an edge tile never equals a full one.
    fnv(&mut h, &r.w.to_le_bytes());
    fnv(&mut h, &r.h.to_le_bytes());
    let Some(r) = r.intersect(&PxRect::new(0, 0, frame.width, frame.height)) else {
        return h;
    };
    let stride = frame.width as usize * 4;
    for row in r.y..r.bottom() {
        let start = row as usize * stride + r.x as usize * 4;
        if let Some(px) = frame.rgba.get(start..start + r.w as usize * 4) {
            fnv(&mut h, px);
        }
    }
    h
}

/// FNV-1a over `bytes`, going on from `h`.
fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// The pixels of `r` in `frame`, as a picture of their own. None when `r`
/// is empty, lies outside the frame, or the frame is short of bytes.
pub fn crop(frame: &RgbaFrame, r: &PxRect) -> Option<RgbaFrame> {
    let r = r.intersect(&PxRect::new(0, 0, frame.width, frame.height))?;
    let stride = frame.width as usize * 4;
    if frame.rgba.len() < stride * frame.height as usize {
        return None;
    }
    let mut rgba = Vec::with_capacity(r.w as usize * r.h as usize * 4);
    for row in r.y..r.bottom() {
        let start = row as usize * stride + r.x as usize * 4;
        rgba.extend_from_slice(&frame.rgba[start..start + r.w as usize * 4]);
    }
    Some(RgbaFrame {
        width: r.w,
        height: r.h,
        rgba,
    })
}

/// Paints each of `rects` (in `frame`'s pixels) opaque black.
pub fn black_out(frame: &mut RgbaFrame, rects: &[PxRect]) {
    let all = PxRect::new(0, 0, frame.width, frame.height);
    let stride = frame.width as usize * 4;
    for r in rects.iter().filter_map(|r| r.intersect(&all)) {
        for row in r.y..r.bottom() {
            let start = row as usize * stride + r.x as usize * 4;
            if let Some(px) = frame.rgba.get_mut(start..start + r.w as usize * 4) {
                for p in px.chunks_exact_mut(4) {
                    p.copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
}

/// `frame` shrunk to at most `max_w` pixels wide, its shape kept (never
/// made larger). Each new pixel is the average of the pixels it covers.
pub fn downscale(frame: &RgbaFrame, max_w: u32) -> RgbaFrame {
    let (w, h) = (frame.width, frame.height);
    if w <= max_w || w == 0 || h == 0 || max_w == 0 {
        return frame.clone();
    }
    let nw = max_w;
    let nh = ((u64::from(h) * u64::from(nw)) / u64::from(w)).max(1) as u32;
    let mut rgba = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        let (y0, y1) = span(y, nh, h);
        for x in 0..nw {
            let (x0, x1) = span(x, nw, w);
            let mut sum = [0u64; 4];
            for sy in y0..y1 {
                let row = sy as usize * w as usize;
                for sx in x0..x1 {
                    let i = (row + sx as usize) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u64::from(frame.rgba.get(i + c).copied().unwrap_or(0));
                    }
                }
            }
            let n = u64::from((x1 - x0) * (y1 - y0)).max(1);
            rgba.extend(sum.iter().map(|s| (s / n) as u8));
        }
    }
    RgbaFrame {
        width: nw,
        height: nh,
        rgba,
    }
}

/// The source pixels `[a, b)` that new pixel `i` of `n` covers, out of `of`.
fn span(i: u32, n: u32, of: u32) -> (u32, u32) {
    let a = (u64::from(i) * u64::from(of) / u64::from(n)) as u32;
    let b = ((u64::from(i) + 1) * u64::from(of) / u64::from(n)) as u32;
    (a, b.max(a + 1).min(of))
}
