//! The teach layer (PAP Task 31), the pure parts: reading the marks the
//! input helper sends with `TeachMarks(s json)`, and which of them each
//! screen's layer draws. The surfaces and the D-Bus method are in
//! `pikko-shell`.
//!
//! The JSON is `{"marks":[{"kind","rect":{x,y,w,h},"text","n"}]}` in screen
//! points (the layout the helper and the compositor share). Kinds are
//! `arrow`, `highlight`, `note`, `steps` and `clear`; a `clear` drops every
//! mark before it, and each call replaces what was drawn before, so
//! `{"marks":[]}` clears too. Text is shown only for a note, and only as
//! text; a step carries its number in `n`.

use std::time::{Duration, Instant};

use pikko_bridge::{TeachKind, TeachMark, TeachRect};
use serde_json::Value;

/// Most marks drawn at once.
pub const MAX_MARKS: usize = 32;
/// Longest note, in characters (longer notes are cut).
pub const TEXT_MAX: usize = 200;
/// Longest JSON text read, in bytes.
pub const JSON_MAX: usize = 64 * 1024;
/// No coordinate or size beyond this many points.
pub const COORD_MAX: f64 = 100_000.0;
/// Highest step number.
pub const STEP_MAX: u32 = 99;
/// The longest the layer stays hidden for one picture the helper takes.
/// The helper waits a frame (34 ms), copies the screen, and then says it is
/// done (`TeachShow`), so the marks are back as soon as the picture is
/// taken; this hold only ends a hide whose helper never says so. (A copy
/// on a busy machine can take over 100 ms, and one that ends after the
/// hold is taken again.)
pub const HIDE_FOR: Duration = Duration::from_secs(1);

/// Why a `TeachMarks` call was refused, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeachError {
    TooLong,
    NotJson,
    NoList,
    TooMany,
    /// Marks while no session or look is on (a clear is always taken).
    NoSession,
    /// Mark number (from 1) and what is wrong with it.
    Mark(usize, &'static str),
}

const BAD_KIND: &str = "is a kind of mark Plutos doesn't draw.";
const BAD_RECT: &str = "has no usable place on the screen.";
const EMPTY_NOTE: &str = "is a note with no words.";
const BAD_STEP: &str = "is a step without a number from 1 to 99.";
const BAD_TEXT: &str = "has text that isn't text.";
const NOT_A_MARK: &str = "isn't a mark.";

impl TeachError {
    pub fn words(&self) -> String {
        match self {
            TeachError::TooLong => "The marks are too long.".to_owned(),
            TeachError::NotJson => "The marks aren't JSON.".to_owned(),
            TeachError::NoList => "The marks must be a list called \"marks\".".to_owned(),
            TeachError::TooMany => format!("That's too many marks at once ({MAX_MARKS} at most)."),
            TeachError::NoSession => "Teaching marks are shown only during a session.".to_owned(),
            TeachError::Mark(n, why) => format!("Mark {n} {why}"),
        }
    }
}

/// Reads `TeachMarks`'s JSON: the marks to draw now, in order.
pub fn parse(json: &str) -> Result<Vec<TeachMark>, TeachError> {
    if json.len() > JSON_MAX {
        return Err(TeachError::TooLong);
    }
    let v: Value = serde_json::from_str(json).map_err(|_| TeachError::NotJson)?;
    let list = v
        .get("marks")
        .and_then(Value::as_array)
        .ok_or(TeachError::NoList)?;
    // Only what comes after the last clear is drawn.
    let start = list
        .iter()
        .rposition(|m| m.get("kind").and_then(Value::as_str) == Some("clear"))
        .map_or(0, |i| i + 1);
    if list.len() - start > MAX_MARKS {
        return Err(TeachError::TooMany);
    }
    list.iter()
        .enumerate()
        .skip(start)
        .map(|(i, m)| mark(m).map_err(|why| TeachError::Mark(i + 1, why)))
        .collect()
}

fn mark(m: &Value) -> Result<TeachMark, &'static str> {
    if !m.is_object() {
        return Err(NOT_A_MARK);
    }
    let kind = match m.get("kind").and_then(Value::as_str) {
        Some("arrow") => TeachKind::Arrow,
        Some("highlight") => TeachKind::Highlight,
        Some("note") => TeachKind::Note,
        Some("steps") => TeachKind::Steps,
        _ => return Err(BAD_KIND),
    };
    let rect = m.get("rect").and_then(rect).ok_or(BAD_RECT)?;
    let text = match m.get("text") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(BAD_TEXT),
    };
    let n = match m.get("n") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(BAD_STEP)?,
    };
    let (text, n) = match kind {
        TeachKind::Note => {
            let t = plain(&text);
            if t.is_empty() {
                return Err(EMPTY_NOTE);
            }
            (t, 0)
        }
        TeachKind::Steps => {
            if !(1..=STEP_MAX).contains(&n) {
                return Err(BAD_STEP);
            }
            (String::new(), n)
        }
        // Text and numbers mean nothing on the other kinds.
        TeachKind::Arrow | TeachKind::Highlight => (String::new(), 0),
    };
    Ok(TeachMark {
        kind,
        rect,
        text,
        n,
    })
}

fn rect(v: &Value) -> Option<TeachRect> {
    let f = |k: &str| {
        v.get(k)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && n.abs() <= COORD_MAX)
    };
    let r = TeachRect {
        x: f("x")?,
        y: f("y")?,
        w: f("w")?,
        h: f("h")?,
    };
    (r.w >= 0.0 && r.h >= 0.0).then_some(r)
}

/// A note's words as shown: control characters (line breaks among them)
/// become spaces, runs of spaces one, the ends trimmed, and at most
/// [`TEXT_MAX`] characters.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in s.chars() {
        if c.is_control() || c.is_whitespace() {
            space = true;
            continue;
        }
        if space && count > 0 {
            if count + 1 >= TEXT_MAX {
                break;
            }
            out.push(' ');
            count += 1;
        }
        space = false;
        out.push(c);
        count += 1;
        if count >= TEXT_MAX {
            break;
        }
    }
    out
}

/// How far past its rectangle a mark draws, in points: an arrow's body
/// (72) and a ring's edge (9) with room to spare.
const ARROW_REACH: f64 = 80.0;
const RING_REACH: f64 = 12.0;
/// A note's card: at most 320 wide, kept 8 from the screen's edges (so
/// shifted left near the right edge), below its target or above it. Its
/// height grows with the text scale; this box is generous (about a dozen
/// lines at three times the size). The page also measures the card it drew
/// and hides it if it touches a keep-clear rectangle, whatever this says.
const NOTE_WIDTH: f64 = 320.0;
const NOTE_EDGE: f64 = 8.0;
const NOTE_REACH: f64 = 300.0;

/// Where `m` may draw on `screen`, in the same points as its rectangle.
fn reach(m: &TeachMark, screen: TeachRect) -> TeachRect {
    let r = m.rect;
    let grow = |d: f64| TeachRect {
        x: r.x - d,
        y: r.y - d,
        w: r.w + 2.0 * d,
        h: r.h + 2.0 * d,
    };
    match m.kind {
        TeachKind::Arrow => grow(ARROW_REACH),
        TeachKind::Highlight | TeachKind::Steps => grow(RING_REACH),
        TeachKind::Note => {
            // As the page places it: its left edge kept on screen.
            let max_left = screen.x + screen.w - NOTE_EDGE - NOTE_WIDTH;
            let left = r.x.min(max_left).max(screen.x + NOTE_EDGE);
            let x = left.min(r.x) - NOTE_EDGE;
            let right = (left + NOTE_WIDTH).max(r.x + r.w) + NOTE_EDGE;
            TeachRect {
                x,
                y: r.y - NOTE_REACH,
                w: right - x,
                h: r.h + 2.0 * NOTE_REACH,
            }
        }
    }
}

fn overlap(a: TeachRect, b: TeachRect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// The marks that touch `screen` (in the same points), moved so the
/// screen's top-left corner is 0,0: what that screen's layer draws. A mark
/// that would draw over one of `protected` (Plutos's own surfaces: an
/// approval card, the bar, a prompt; screen points) is left out.
pub fn for_screen(
    marks: &[TeachMark],
    screen: TeachRect,
    protected: &[TeachRect],
) -> Vec<TeachMark> {
    marks
        .iter()
        .filter(|m| {
            let r = m.rect;
            r.x < screen.x + screen.w
                && r.x + r.w >= screen.x
                && r.y < screen.y + screen.h
                && r.y + r.h >= screen.y
        })
        .filter(|m| {
            let area = reach(m, screen);
            !protected.iter().any(|p| overlap(area, *p))
        })
        .map(|m| TeachMark {
            rect: TeachRect {
                x: m.rect.x - screen.x,
                y: m.rect.y - screen.y,
                ..m.rect
            },
            ..m.clone()
        })
        .collect()
}

/// Whether marks may be drawn now: only while a session shows its bar or a
/// look shows its dot. Once both are gone the marks are cleared (nothing
/// follows their nodes any more), so marks never outlive the helper.
pub fn marks_allowed(view: &crate::cc::BarView) -> bool {
    view.bar || view.looking
}

/// What `TeachHide` does with one teach layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HideAction {
    /// On screen: hidden, and shown again when the hold ends.
    Park,
    /// Its page still loads (it would show itself once loaded): closed, and
    /// opened again when the hold ends.
    Close,
    /// Hidden already by an earlier hide: left as it is.
    Keep,
}

pub fn on_hide(mapped: bool, parked: bool) -> HideAction {
    match (mapped, parked) {
        (true, _) => HideAction::Park,
        (false, false) => HideAction::Close,
        (false, true) => HideAction::Keep,
    }
}

/// Whether `TeachShow(asked)` ends the hold now running (whose `until`,
/// in Unix milliseconds, is `current`): only its own, so a picture never
/// uncovers another one's hold.
pub fn show_ends(current: Option<u64>, asked: u64) -> bool {
    current == Some(asked)
}

/// When a hide asked at `now` ends, given the end of one already running
/// (`prev`): never earlier than either.
pub fn hold_until(prev: Option<Instant>, now: Instant) -> Instant {
    let end = now + HIDE_FOR;
    prev.map_or(end, |p| p.max(end))
}

/// `until`, as the helper reads it: milliseconds since the Unix epoch, 0
/// for "the layer draws nothing, so there is nothing to wait for".
pub fn unix_ms(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> TeachRect {
        TeachRect { x, y, w, h }
    }

    #[test]
    fn every_kind_reads() {
        let m = parse(
            r#"{"marks":[
            {"kind":"arrow","rect":{"x":1,"y":2,"w":3,"h":4},"text":"ignored","n":5},
            {"kind":"highlight","rect":{"x":1.5,"y":2,"w":3,"h":4}},
            {"kind":"note","rect":{"x":1,"y":2,"w":0,"h":0},"text":"Press  Save\nnow"},
            {"kind":"steps","rect":{"x":-10,"y":2,"w":3,"h":4},"n":2}
        ]}"#,
        )
        .unwrap();
        assert_eq!(m.len(), 4);
        assert_eq!(m[0].kind, TeachKind::Arrow);
        assert_eq!((m[0].text.as_str(), m[0].n), ("", 0));
        assert_eq!(m[1].rect, r(1.5, 2.0, 3.0, 4.0));
        assert_eq!(m[2].text, "Press Save now");
        assert_eq!((m[3].kind, m[3].n), (TeachKind::Steps, 2));
        assert_eq!(m[3].rect.x, -10.0);
    }

    #[test]
    fn an_empty_list_and_a_clear_clear() {
        assert_eq!(parse(r#"{"marks":[]}"#).unwrap(), vec![]);
        assert_eq!(parse(r#"{"marks":[{"kind":"clear"}]}"#).unwrap(), vec![]);
        let m = parse(
            r#"{"marks":[
            {"kind":"arrow","rect":{"x":1,"y":2,"w":3,"h":4}},
            {"kind":"clear"},
            {"kind":"highlight","rect":{"x":5,"y":6,"w":7,"h":8}}
        ]}"#,
        )
        .unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].kind, TeachKind::Highlight);
    }

    #[test]
    fn bad_input_is_refused_in_words() {
        let words = |j: &str| parse(j).unwrap_err().words();
        assert_eq!(words("not json"), "The marks aren't JSON.");
        assert_eq!(
            words(r#"{"marks":"nope"}"#),
            "The marks must be a list called \"marks\"."
        );
        assert_eq!(words("[]"), "The marks must be a list called \"marks\".");
        assert_eq!(
            words(r#"{"marks":[{"kind":"circle","rect":{"x":0,"y":0,"w":1,"h":1}}]}"#),
            "Mark 1 is a kind of mark Plutos doesn't draw."
        );
        assert_eq!(
            words(r#"{"marks":[{"kind":"arrow","rect":{"x":0,"y":0,"w":-1,"h":1}}]}"#),
            "Mark 1 has no usable place on the screen."
        );
        assert_eq!(
            words(r#"{"marks":[{"kind":"arrow","rect":{"x":0,"y":0,"w":1}}]}"#),
            "Mark 1 has no usable place on the screen."
        );
        assert_eq!(
            words(r#"{"marks":[{"kind":"arrow","rect":{"x":1e9,"y":0,"w":1,"h":1}}]}"#),
            "Mark 1 has no usable place on the screen."
        );
        assert_eq!(
            words(
                r#"{"marks":[{"kind":"arrow","rect":{"x":0,"y":0,"w":1,"h":1}},{"kind":"note","rect":{"x":0,"y":0,"w":1,"h":1},"text":" \n "}]}"#
            ),
            "Mark 2 is a note with no words."
        );
        assert_eq!(
            words(r#"{"marks":[{"kind":"steps","rect":{"x":0,"y":0,"w":1,"h":1}}]}"#),
            "Mark 1 is a step without a number from 1 to 99."
        );
        assert_eq!(
            words(r#"{"marks":[{"kind":"steps","rect":{"x":0,"y":0,"w":1,"h":1},"n":-1}]}"#),
            "Mark 1 is a step without a number from 1 to 99."
        );
        assert_eq!(
            words(r#"{"marks":[{"kind":"note","rect":{"x":0,"y":0,"w":1,"h":1},"text":7}]}"#),
            "Mark 1 has text that isn't text."
        );
        assert_eq!(words(r#"{"marks":[3]}"#), "Mark 1 isn't a mark.");
        let many: Vec<String> = (0..=MAX_MARKS)
            .map(|_| r#"{"kind":"arrow","rect":{"x":0,"y":0,"w":1,"h":1}}"#.to_owned())
            .collect();
        assert_eq!(
            words(&format!(r#"{{"marks":[{}]}}"#, many.join(","))),
            "That's too many marks at once (32 at most)."
        );
        assert_eq!(
            words(&format!(
                r#"{{"marks":[],"pad":"{}"}}"#,
                "x".repeat(JSON_MAX)
            )),
            "The marks are too long."
        );
    }

    #[test]
    fn notes_stay_text_and_short() {
        let html = "<img src=x onerror=alert(1)> & <b>bold</b>";
        let j = serde_json::json!({"marks":[{"kind":"note","rect":{"x":0,"y":0,"w":1,"h":1},"text":html}]});
        let m = parse(&j.to_string()).unwrap();
        // Kept as written: the page shows it as text, never as markup.
        assert_eq!(m[0].text, html);
        let long = "a".repeat(TEXT_MAX + 50);
        let j = serde_json::json!({"marks":[{"kind":"note","rect":{"x":0,"y":0,"w":1,"h":1},"text":long}]});
        assert_eq!(
            parse(&j.to_string()).unwrap()[0].text.chars().count(),
            TEXT_MAX
        );
        let j = serde_json::json!({"marks":[{"kind":"note","rect":{"x":0,"y":0,"w":1,"h":1},"text":"a\u{0}b\u{1b}[31mc"}]});
        assert_eq!(parse(&j.to_string()).unwrap()[0].text, "a b [31mc");
    }

    #[test]
    fn each_screen_gets_the_marks_that_touch_it_in_its_own_points() {
        let marks = parse(
            r#"{"marks":[
            {"kind":"arrow","rect":{"x":100,"y":100,"w":10,"h":10}},
            {"kind":"highlight","rect":{"x":1500,"y":50,"w":20,"h":20}},
            {"kind":"highlight","rect":{"x":1430,"y":10,"w":20,"h":20}},
            {"kind":"note","rect":{"x":5000,"y":5000,"w":1,"h":1},"text":"Far away"}
        ]}"#,
        )
        .unwrap();
        let left = for_screen(&marks, r(0.0, 0.0, 1440.0, 900.0), &[]);
        let right = for_screen(&marks, r(1440.0, 0.0, 1440.0, 900.0), &[]);
        assert_eq!(left.len(), 2);
        assert_eq!(left[0].rect, r(100.0, 100.0, 10.0, 10.0));
        assert_eq!(left[1].rect, r(1430.0, 10.0, 20.0, 20.0));
        assert_eq!(right.len(), 2);
        assert_eq!(right[0].rect, r(60.0, 50.0, 20.0, 20.0));
        // Across the edge: drawn on both, each in its own points.
        assert_eq!(right[1].rect, r(-10.0, 10.0, 20.0, 20.0));
        assert!(for_screen(&marks, r(0.0, 900.0, 1440.0, 900.0), &[]).is_empty());
    }

    /// Review fix 1: a mark never covers one of Plutos's own protected
    /// surfaces (an approval card, the bar, a prompt), nor reaches over one
    /// with its arrow or its note.
    #[test]
    fn marks_over_a_protected_rect_are_dropped() {
        let marks = parse(
            r#"{"marks":[
            {"kind":"highlight","rect":{"x":100,"y":100,"w":50,"h":20}},
            {"kind":"arrow","rect":{"x":400,"y":400,"w":50,"h":20}},
            {"kind":"note","rect":{"x":800,"y":100,"w":50,"h":20},"text":"Here"},
            {"kind":"steps","rect":{"x":1200,"y":700,"w":50,"h":20},"n":1}
        ]}"#,
        )
        .unwrap();
        let screen = r(0.0, 0.0, 1440.0, 900.0);
        // A card right on the highlight.
        let on = for_screen(&marks, screen, &[r(90.0, 90.0, 100.0, 50.0)]);
        assert_eq!(kinds(&on), ["arrow", "note", "steps"]);
        // A bar where the arrow's body would be (left of its target).
        let arrow = for_screen(&marks, screen, &[r(340.0, 400.0, 20.0, 20.0)]);
        assert_eq!(kinds(&arrow), ["highlight", "note", "steps"]);
        // A card where the note's words would go (below its target).
        let note = for_screen(&marks, screen, &[r(900.0, 150.0, 100.0, 40.0)]);
        assert_eq!(kinds(&note), ["highlight", "arrow", "steps"]);
        // Far from everything: all stay.
        let none = for_screen(&marks, screen, &[r(0.0, 860.0, 50.0, 40.0)]);
        assert_eq!(none.len(), 4);
        // Protected rects are in screen points, like the marks: on a screen
        // to the right, the card is matched before the marks are moved.
        let moved =
            parse(r#"{"marks":[{"kind":"highlight","rect":{"x":1540,"y":100,"w":50,"h":20}}]}"#)
                .unwrap();
        let second = r(1440.0, 0.0, 1440.0, 900.0);
        assert!(for_screen(&moved, second, &[r(1530.0, 90.0, 80.0, 40.0)]).is_empty());
        assert_eq!(
            for_screen(&moved, second, &[r(100.0, 100.0, 50.0, 20.0)]).len(),
            1
        );
    }

    fn kinds(m: &[TeachMark]) -> Vec<&'static str> {
        m.iter()
            .map(|m| match m.kind {
                TeachKind::Arrow => "arrow",
                TeachKind::Highlight => "highlight",
                TeachKind::Note => "note",
                TeachKind::Steps => "steps",
            })
            .collect()
    }

    /// Re-review: a note is drawn left of its target near the right edge
    /// (the page keeps it on screen), so a card there keeps it away too.
    #[test]
    fn notes_near_the_right_edge_keep_clear_of_a_card() {
        let marks = parse(
            r#"{"marks":[{"kind":"note","rect":{"x":1400,"y":100,"w":30,"h":20},"text":"Here"}]}"#,
        )
        .unwrap();
        let screen = r(0.0, 0.0, 1440.0, 900.0);
        // A card where the shifted note goes: left of the target, below it.
        assert!(for_screen(&marks, screen, &[r(1100.0, 140.0, 60.0, 40.0)]).is_empty());
        // A card far below, where a tall note (large text) may still reach.
        assert!(for_screen(&marks, screen, &[r(1300.0, 330.0, 60.0, 40.0)]).is_empty());
        // Nowhere near: the note stays.
        assert_eq!(
            for_screen(&marks, screen, &[r(0.0, 800.0, 60.0, 40.0)]).len(),
            1
        );
    }

    /// Re-review: a `TeachShow` ends only the hold it was given (its
    /// `until`), never a later one.
    #[test]
    fn show_ends_only_its_own_hold() {
        assert!(show_ends(Some(1_000), 1_000));
        assert!(!show_ends(Some(2_000), 1_000));
        assert!(!show_ends(None, 1_000));
    }

    /// Review fix 2: marks only while a session or a look shows; a clear
    /// is always taken.
    #[test]
    fn marks_need_a_session() {
        use crate::cc::{BarState, BarView};
        let view = |state, bar, looking| BarView {
            state,
            bar,
            looking,
            ..BarView::default()
        };
        assert!(!marks_allowed(&view(BarState::Hidden, false, false)));
        assert!(marks_allowed(&view(BarState::Working, true, false)));
        assert!(marks_allowed(&view(BarState::Paused, true, false)));
        assert!(marks_allowed(&view(BarState::NeedsYou, true, false)));
        assert!(marks_allowed(&view(BarState::Looking, false, true)));
        assert_eq!(
            TeachError::NoSession.words(),
            "Teaching marks are shown only during a session."
        );
    }

    /// Review fix 4: the layer is hidden about as long as a picture takes.
    #[test]
    fn the_hide_is_short() {
        // The helper ends the hide as soon as its copy is done
        // (`TeachShow`); this is only the longest it lasts, for a helper
        // that never says so. Two slow copies in a row (the rig, a busy
        // laptop) fit in it; a frozen screen for a person does not.
        assert!(HIDE_FOR <= Duration::from_secs(1));
        assert!(HIDE_FOR >= Duration::from_millis(500));
    }

    /// Review fix 5: what `TeachHide` does with each layer, and how a second
    /// hide while hidden moves the end.
    #[test]
    fn hide_parks_shown_layers_and_closes_loading_ones() {
        // On screen: hidden, and shown again after.
        assert_eq!(on_hide(true, false), HideAction::Park);
        // Still loading: closed (it would show itself once loaded), and
        // opened again after.
        assert_eq!(on_hide(false, false), HideAction::Close);
        // Hidden already by an earlier hide: left as it is.
        assert_eq!(on_hide(false, true), HideAction::Keep);
        let now = std::time::Instant::now();
        let first = hold_until(None, now);
        assert_eq!(first, now + HIDE_FOR);
        // A second hide soon after pushes the end back, never forward.
        let later = now + Duration::from_millis(50);
        assert_eq!(hold_until(Some(first), later), later + HIDE_FOR);
        assert_eq!(hold_until(Some(first + HIDE_FOR), later), first + HIDE_FOR);
    }

    #[test]
    fn unix_ms_counts_from_the_epoch() {
        let t = std::time::UNIX_EPOCH + Duration::from_millis(1234);
        assert_eq!(unix_ms(t), 1234);
    }
}
