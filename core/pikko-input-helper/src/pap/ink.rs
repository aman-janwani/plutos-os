//! Whether a page's words are drawn where the browser says they are (Task
//! 44g). Through the accessibility bus a page's paragraph can't say it is
//! transparent, faded, the colour of its ground, clipped away or covered:
//! the bridge reads a page's word only where a picture of the screen, taken
//! for this read, masked by the compositor to the browser (ADR-0036) and
//! never sent, shows letters across that word's own box. When in doubt (no
//! picture, a box outside it, a ground that isn't one colour, too little
//! ink, ink in lines rather than letters, a part of the box with none), the
//! word is not read. Each picture is cut to the browser's page and wiped
//! when it is let go.

use std::collections::HashMap;

use pikko_agent::computer::Rect;
use zeroize::Zeroize;

use crate::pikko::layout::RgbaFrame;

/// One cut of a picture: the part of the screen at `area` (screen points)
/// at `scale` pixels a point.
pub struct Shot {
    pub area: Rect,
    pub scale: f64,
    pub frame: RgbaFrame,
}

/// The pictures a read may check words against. Kept in memory for one
/// read only, and wiped when dropped.
#[derive(Default)]
pub struct Ink {
    shots: Vec<Shot>,
    /// How the pictures were taken, for the live tests' log.
    pub how: String,
}

impl Drop for Ink {
    fn drop(&mut self) {
        for s in &mut self.shots {
            s.frame.rgba.zeroize();
        }
    }
}

/// The least contrast with its ground a pixel needs to count as ink (as
/// the add-on's rule for text, `outside.ts`).
const MIN_CONTRAST: f64 = 2.0;
/// A box over this many pixels is never looked at (nothing is read).
const MAX_PIXELS: u64 = 4_000_000;

impl Ink {
    pub fn new(shots: Vec<Shot>) -> Ink {
        Ink {
            shots,
            how: String::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.shots.is_empty()
    }

    /// The pictures in a few words, for the live tests' log: each cut's
    /// place, size and scale, and how many colours a sample of it holds.
    pub fn describe(&self) -> String {
        let each: Vec<String> = self
            .shots
            .iter()
            .map(|s| {
                let f = &s.frame;
                let mut colours = std::collections::HashSet::new();
                for i in (0..f.rgba.len() / 4).step_by(97) {
                    colours.insert([f.rgba[i * 4], f.rgba[i * 4 + 1], f.rgba[i * 4 + 2]]);
                }
                format!(
                    "{:?} {}x{} at {} ({} colours)",
                    s.area,
                    f.width,
                    f.height,
                    s.scale,
                    colours.len()
                )
            })
            .collect();
        format!("{} {}", self.how, each.join(", "))
    }

    /// Whether the word of `chars` characters drawn at `r` (screen points)
    /// shows: `r` is wholly inside one cut, and its pixels there look like
    /// letters all across ([`looks_like_word`]).
    pub fn shows_word(&self, r: Rect, chars: usize) -> bool {
        let Some(s) = self.shots.iter().find(|s| contains(&s.area, &r)) else {
            return false;
        };
        let left = ((r.x - s.area.x) * s.scale).floor().max(0.0);
        let top = ((r.y - s.area.y) * s.scale).floor().max(0.0);
        let right = ((r.x + r.width - s.area.x) * s.scale)
            .ceil()
            .min(f64::from(s.frame.width));
        let bottom = ((r.y + r.height - s.area.y) * s.scale)
            .ceil()
            .min(f64::from(s.frame.height));
        if right <= left || bottom <= top {
            return false;
        }
        looks_like_word(
            &s.frame,
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
            chars,
        )
    }
}

impl Ink {
    /// What the picture holds at `r` (screen points), for the live tests'
    /// log: the cut, the pixel box, its ground and how its ink lies.
    pub fn explain(&self, r: Rect) -> String {
        let Some(s) = self.shots.iter().find(|s| contains(&s.area, &r)) else {
            return format!(
                "in no cut ({:?})",
                self.shots.iter().map(|s| s.area).collect::<Vec<_>>()
            );
        };
        let l = ((r.x - s.area.x) * s.scale).floor().max(0.0) as usize;
        let t = ((r.y - s.area.y) * s.scale).floor().max(0.0) as usize;
        let w = ((r.width * s.scale).ceil() as usize)
            .min(s.frame.width as usize - l.min(s.frame.width as usize));
        let h = ((r.height * s.scale).ceil() as usize)
            .min(s.frame.height as usize - t.min(s.frame.height as usize));
        let fw = s.frame.width as usize;
        let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
        for y in t..t + h {
            for x in l..l + w {
                let i = (y * fw + x) * 4;
                if let Some(p) = s.frame.rgba.get(i..i + 3) {
                    *counts.entry([p[0], p[1], p[2]]).or_default() += 1;
                }
            }
        }
        let mut top: Vec<([u8; 3], u32)> = counts.into_iter().collect();
        top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        top.truncate(3);
        format!("box {l},{t} {w}x{h} in cut {:?}: colours {top:?}", s.area)
    }
}

/// Whether `outer` holds all of `inner`.
pub fn contains(outer: &Rect, inner: &Rect) -> bool {
    let all = [
        outer.x,
        outer.y,
        outer.width,
        outer.height,
        inner.x,
        inner.y,
        inner.width,
        inner.height,
    ];
    all.iter().all(|v| v.is_finite())
        && inner.width > 0.0
        && inner.height > 0.0
        && inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// Whether two rectangles share any area.
pub fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// The relative luminance of an sRGB colour (WCAG 2).
fn luminance(rgb: [u8; 3]) -> f64 {
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

fn contrast(a: f64, b: f64) -> f64 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// Whether the `w` x `h` pixels at (`left`, `top`) of `frame` look like a
/// word of `chars` characters: one colour is the ground (the most common),
/// and the pixels that stand out from it by a contrast of at least 2 (ink)
/// are spread as letters are: ink in at least 3 rows in 10 and 2 columns
/// in 10, in each of as many equal slices across the box as the word has
/// characters (at most 4), and, for a word of 3 characters or more, at
/// least 1 row in 4 crossing two or more strokes. A line, a border, a
/// corner, a box of one colour or words drawn over part of the box only
/// aren't a word; neither is a box too small to hold letters (under 2
/// pixels wide or 4 high).
pub fn looks_like_word(
    frame: &RgbaFrame,
    left: u32,
    top: u32,
    w: u32,
    h: u32,
    chars: usize,
) -> bool {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let (l, t, w, h) = (left as usize, top as usize, w as usize, h as usize);
    if chars == 0
        || w < 2
        || h < 4
        || l + w > fw
        || t + h > fh
        || frame.rgba.len() < fw * fh * 4
        || (w as u64) * (h as u64) > MAX_PIXELS
    {
        return false;
    }
    let px = |x: usize, y: usize| {
        let i = ((t + y) * fw + l + x) * 4;
        [frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2]]
    };
    let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
    for y in 0..h {
        for x in 0..w {
            *counts.entry(px(x, y)).or_default() += 1;
        }
    }
    let Some((&ground, _)) = counts.iter().max_by_key(|(c, n)| (**n, **c)) else {
        return false;
    };
    let ground = luminance(ground);
    let inky: HashMap<[u8; 3], bool> = counts
        .keys()
        .map(|c| (*c, contrast(luminance(*c), ground) >= MIN_CONTRAST))
        .collect();
    let mut cols = vec![false; w];
    let (mut ink_rows, mut busy_rows) = (0usize, 0usize);
    for y in 0..h {
        let (mut strokes, mut prev, mut any) = (0usize, false, false);
        for (x, col) in cols.iter_mut().enumerate() {
            let ink = inky.get(&px(x, y)).copied().unwrap_or(false);
            if ink {
                any = true;
                *col = true;
                if !prev {
                    strokes += 1;
                }
            }
            prev = ink;
        }
        ink_rows += usize::from(any);
        busy_rows += usize::from(strokes >= 2);
    }
    let ink_cols = cols.iter().filter(|c| **c).count();
    let slices = chars.clamp(1, 4);
    let every_slice = (0..slices).all(|i| {
        let a = i * w / slices;
        let b = ((i + 1) * w / slices).clamp(a + 1, w);
        cols[a..b].iter().any(|c| *c)
    });
    ink_rows * 10 >= h * 3
        && ink_cols * 10 >= w * 2
        && every_slice
        && (chars < 3 || busy_rows * 4 >= h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 3] = [255, 255, 255];
    const BLACK: [u8; 3] = [0, 0, 0];

    fn frame(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> RgbaFrame {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = f(x, y);
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        RgbaFrame {
            width: w,
            height: h,
            rgba,
        }
    }

    /// Something like a line of letters: strokes two pixels wide, three
    /// apart, from row 3 to row 13 of a 17-row line, in `ink` on white, up
    /// to column `upto`.
    fn letters_upto(ink: [u8; 3], upto: u32) -> RgbaFrame {
        frame(120, 17, |x, y| {
            if (3..14).contains(&y) && x % 5 < 2 && x < upto {
                ink
            } else {
                WHITE
            }
        })
    }

    fn letters(ink: [u8; 3]) -> RgbaFrame {
        letters_upto(ink, 118)
    }

    #[test]
    fn letters_are_a_word() {
        assert!(looks_like_word(&letters(BLACK), 0, 0, 120, 17, 12));
        // Grey on white is still a word.
        assert!(looks_like_word(
            &letters([110, 110, 110]),
            0,
            0,
            120,
            17,
            12
        ));
    }

    #[test]
    fn faint_transparent_and_covered_words_are_not() {
        // The colour of the ground, almost: #fdfdfd on white.
        assert!(!looks_like_word(
            &letters([253, 253, 253]),
            0,
            0,
            120,
            17,
            12
        ));
        // Black at 5% opacity on white.
        assert!(!looks_like_word(
            &letters([242, 242, 242]),
            0,
            0,
            120,
            17,
            12
        ));
        // Nothing drawn at all (transparent, clipped, covered by white).
        let blank = frame(120, 17, |_, _| WHITE);
        assert!(!looks_like_word(&blank, 0, 0, 120, 17, 12));
    }

    #[test]
    fn ink_over_part_of_a_word_is_not_the_word() {
        // "Thanks" drawn, then a transparent "Assistant:" in the same box:
        // the right of the box shows nothing.
        assert!(!looks_like_word(
            &letters_upto(BLACK, 50),
            0,
            0,
            120,
            17,
            16
        ));
    }

    #[test]
    fn lines_borders_and_corners_are_not_words() {
        let hline = frame(120, 17, |_, y| if y == 16 { BLACK } else { WHITE });
        assert!(!looks_like_word(&hline, 0, 0, 120, 17, 8));
        let vline = frame(120, 17, |x, _| if x == 0 { BLACK } else { WHITE });
        assert!(!looks_like_word(&vline, 0, 0, 120, 17, 8));
        let corner = frame(
            120,
            17,
            |x, y| {
                if x == 0 || y == 16 { BLACK } else { WHITE }
            },
        );
        assert!(!looks_like_word(&corner, 0, 0, 120, 17, 8));
        // Too small to hold letters (2px text).
        assert!(!looks_like_word(&letters(BLACK), 0, 5, 120, 3, 8));
    }

    #[test]
    fn a_box_outside_the_picture_is_not_looked_at() {
        let f = letters(BLACK);
        assert!(!looks_like_word(&f, 100, 0, 40, 17, 4));
        assert!(!looks_like_word(&f, 0, 10, 120, 17, 4));
    }

    #[test]
    fn shows_word_finds_the_cut_and_its_scale() {
        let ink = Ink::new(vec![Shot {
            area: Rect {
                x: 100.0,
                y: 0.0,
                width: 60.0,
                height: 10.0,
            },
            scale: 2.0,
            frame: letters(BLACK),
        }]);
        let r = |x: f64, y: f64, w: f64, h: f64| Rect {
            x,
            y,
            width: w,
            height: h,
        };
        assert!(ink.shows_word(r(100.0, 0.0, 60.0, 8.5), 10));
        // Partly outside the cut: not read.
        assert!(!ink.shows_word(r(90.0, 0.0, 60.0, 8.5), 10));
        // In no cut at all.
        assert!(!ink.shows_word(r(0.0, 0.0, 50.0, 8.0), 10));
        assert!(!Ink::default().shows_word(r(100.0, 0.0, 60.0, 8.5), 10));
    }
}
