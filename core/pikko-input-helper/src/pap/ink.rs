//! Whether a page's words are drawn where the browser says they are (Task
//! 44g). Through the accessibility bus a page's paragraph can't say it is
//! transparent, faded, the colour of its ground, clipped away or covered:
//! the bridge reads a page's static text only where a picture of the screen,
//! taken for this read and never sent, shows ink there that looks like
//! text. When in doubt (no picture, a box on two screens, a ground that
//! isn't one colour, too little ink, ink in lines rather than letters), the
//! words are not read.

use std::collections::HashMap;

use pikko_agent::computer::Rect;

use crate::pikko::layout::{OutputInfo, RgbaFrame, window_pixels};

/// Pictures of the screens a read may check words against, each with the
/// screen it shows. Kept in memory for one read only.
#[derive(Default)]
pub struct Ink {
    screens: Vec<(OutputInfo, RgbaFrame)>,
    /// How the pictures were taken, for the live tests' log.
    pub how: String,
}

/// The least contrast with its ground a pixel needs to count as ink (as
/// the add-on's rule for text, `outside.ts`).
const MIN_CONTRAST: f64 = 2.0;
/// A box over this many pixels is never looked at (nothing is read).
const MAX_PIXELS: u64 = 4_000_000;

impl Ink {
    pub fn new(screens: Vec<(OutputInfo, RgbaFrame)>) -> Ink {
        Ink {
            screens,
            how: String::new(),
        }
    }

    /// The pictures in a few words, for the live tests' log: each screen's
    /// size and scale, and how many colours a sample of it holds.
    pub fn describe(&self) -> String {
        let each: Vec<String> = self
            .screens
            .iter()
            .map(|(out, f)| {
                let mut colours = std::collections::HashSet::new();
                for i in (0..f.rgba.len() / 4).step_by(997) {
                    colours.insert([f.rgba[i * 4], f.rgba[i * 4 + 1], f.rgba[i * 4 + 2]]);
                }
                format!(
                    "{} {}x{} at {} ({} colours)",
                    out.name,
                    f.width,
                    f.height,
                    out.scale,
                    colours.len()
                )
            })
            .collect();
        format!("{} {}", self.how, each.join(", "))
    }

    pub fn is_empty(&self) -> bool {
        self.screens.is_empty()
    }

    /// Whether `r` (in screen points) shows text: it is wholly on one
    /// screen, and its pixels there look like text ([`looks_like_text`]).
    pub fn shows_text(&self, r: Rect) -> bool {
        let Some((out, frame)) = self
            .screens
            .iter()
            .find(|(out, _)| contains(&out.rect(), &r))
        else {
            return false;
        };
        let Some((left, top, w, h)) = window_pixels(frame.width, frame.height, out, r) else {
            return false;
        };
        looks_like_text(frame, left, top, w, h)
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

/// Whether the `w` x `h` pixels at (`left`, `top`) of `frame` look like
/// text: one colour is the ground (the most common), and the pixels that
/// stand out from it by a contrast of at least 2 (ink) are spread as
/// letters are: ink in at least 3 rows in 10 and 2 columns in 10, and at
/// least 1 row in 4 crossing two or more strokes. A line, a border, a
/// corner or a box of one colour isn't text; neither is a box too small to
/// hold letters (under 3 pixels wide or 4 high).
pub fn looks_like_text(frame: &RgbaFrame, left: u32, top: u32, w: u32, h: u32) -> bool {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let (l, t, w, h) = (left as usize, top as usize, w as usize, h as usize);
    if w < 3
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
    let mut lum: HashMap<[u8; 3], bool> = HashMap::with_capacity(counts.len());
    for c in counts.keys() {
        lum.insert(*c, contrast(luminance(*c), ground) >= MIN_CONTRAST);
    }
    let mut cols = vec![false; w];
    let (mut ink_rows, mut busy_rows) = (0usize, 0usize);
    for y in 0..h {
        let (mut strokes, mut prev, mut any) = (0usize, false, false);
        for (x, col) in cols.iter_mut().enumerate() {
            let ink = lum.get(&px(x, y)).copied().unwrap_or(false);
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
    ink_rows * 10 >= h * 3 && ink_cols * 10 >= w * 2 && busy_rows * 4 >= h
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
    /// apart, from row 3 to row 13 of a 17-row line, in `ink` on white.
    fn letters(ink: [u8; 3]) -> RgbaFrame {
        frame(120, 17, |x, y| {
            if (3..14).contains(&y) && x % 5 < 2 && x < 110 {
                ink
            } else {
                WHITE
            }
        })
    }

    #[test]
    fn letters_are_text() {
        let f = letters(BLACK);
        assert!(looks_like_text(&f, 0, 0, 120, 17));
        // Grey on white is still text.
        assert!(looks_like_text(&letters([110, 110, 110]), 0, 0, 120, 17));
    }

    #[test]
    fn faint_transparent_and_covered_words_are_not() {
        // The colour of the ground, almost: #fdfdfd on white.
        assert!(!looks_like_text(&letters([253, 253, 253]), 0, 0, 120, 17));
        // Black at 5% opacity on white.
        assert!(!looks_like_text(&letters([242, 242, 242]), 0, 0, 120, 17));
        // Nothing drawn at all (transparent, clipped, covered by white).
        assert!(!looks_like_text(
            &frame(120, 17, |_, _| WHITE),
            0,
            0,
            120,
            17
        ));
    }

    #[test]
    fn lines_borders_and_corners_are_not_text() {
        let hline = frame(120, 17, |_, y| if y == 16 { BLACK } else { WHITE });
        assert!(!looks_like_text(&hline, 0, 0, 120, 17));
        let vline = frame(120, 17, |x, _| if x == 0 { BLACK } else { WHITE });
        assert!(!looks_like_text(&vline, 0, 0, 120, 17));
        let corner = frame(
            120,
            17,
            |x, y| {
                if x == 0 || y == 16 { BLACK } else { WHITE }
            },
        );
        assert!(!looks_like_text(&corner, 0, 0, 120, 17));
        // Too small to hold letters (2px text).
        assert!(!looks_like_text(&letters(BLACK), 0, 5, 120, 3));
    }

    #[test]
    fn a_box_outside_the_picture_is_not_looked_at() {
        let f = letters(BLACK);
        assert!(!looks_like_text(&f, 100, 0, 40, 17));
        assert!(!looks_like_text(&f, 0, 10, 120, 17));
    }

    #[test]
    fn shows_text_finds_the_screen_and_its_scale() {
        let out = OutputInfo {
            name: "HEADLESS-1".into(),
            x: 100,
            y: 0,
            logical_w: 60,
            logical_h: 10,
            scale: 2.0,
        };
        let ink = Ink::new(vec![(out, letters(BLACK))]);
        let r = |x: f64, y: f64, w: f64, h: f64| Rect {
            x,
            y,
            width: w,
            height: h,
        };
        assert!(ink.shows_text(r(100.0, 0.0, 60.0, 8.5)));
        // Partly off the screen: not read.
        assert!(!ink.shows_text(r(90.0, 0.0, 60.0, 8.5)));
        // On no screen at all.
        assert!(!ink.shows_text(r(0.0, 0.0, 50.0, 8.0)));
        assert!(!Ink::default().shows_text(r(100.0, 0.0, 60.0, 8.5)));
    }
}
