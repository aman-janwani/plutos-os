//! Private browser windows, known by their titles in every language the
//! browsers ship. `NeverShow::hides` asks this, so the screenshot loop, the
//! PAP bridge, the Mac's reader and the judge all read the same list.
//!
//! The title is all there is: on Wayland a private window has the same app
//! id as any other (Firefox and Chromium alike), and neither browser marks it
//! for assistive apps except in its name. Firefox puts the words in the
//! window's title, Chrome and the browsers built on it only in the window's
//! accessible name, which the readers check too.
//!
//! The words are looked for only where the browsers put them, so an ordinary
//! window whose page or file is about private windows isn't hidden.

#[cfg(test)]
mod samples;
mod words;

use words::{BEFORE_PROFILE, HEADS, OPENINGS, TAILS};

/// What separates the parts of an ordinary window's title.
const SEPARATORS: [&str; 4] = [" — ", " – ", " - ", " | "];

/// True if `title` is one a browser gives a private window.
pub(super) fn is_private(title: &str) -> bool {
    let title = clean(title);
    let t = title.trim();
    // "page - Google Chrome (anonym)", "page — Navigation privée".
    TAILS.iter().any(|w| {
        t.strip_suffix(w)
            .is_some_and(|before| w.starts_with(['(', '（']) || ends_a_word(before, w))
    })
    // "page — Navigation privée de Mozilla Firefox": after the words comes
    // the browser's name and nothing else; or, for BEFORE_PROFILE, a
    // profile's name, then the browser's.
    || HEADS.iter().any(|w| names_follow(t, w, 0))
    || BEFORE_PROFILE.iter().any(|w| names_follow(t, w, 1))
    // "Priwatny modus page – Mozilla Firefox" (older Firefox in a few
    // languages), and Safari in Thai.
    || OPENINGS.iter().any(|w| t.starts_with(w))
}

/// Whether `t` has `w` starting a word, then names with `separators`
/// separators between them (and none right after `w`).
fn names_follow(t: &str, w: &str, separators: usize) -> bool {
    t.rfind(w).is_some_and(|at| {
        let names = &t[at + w.len()..];
        let count: usize = SEPARATORS.iter().map(|s| names.matches(s).count()).sum();
        ends_a_word(&t[..at], w)
            && count == separators
            && !names.trim_start().starts_with(['—', '–', '-', '|'])
    })
}

/// Whether `words` can start after `before`: after anything but a letter
/// or digit, and anywhere when they are written without spaces (Chinese,
/// Japanese, Korean, Thai), as some translations join them straight onto
/// the browser's name.
fn ends_a_word(before: &str, words: &str) -> bool {
    !before.ends_with(char::is_alphanumeric) || words.starts_with(unspaced)
}

/// A letter of a script written without spaces between words.
fn unspaced(c: char) -> bool {
    matches!(c,
        '\u{0e00}'..='\u{0eff}' // Thai, Lao
        | '\u{1000}'..='\u{109f}' // Myanmar
        | '\u{1780}'..='\u{17ff}' // Khmer
        | '\u{3040}'..='\u{30ff}' // Hiragana, Katakana
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' // CJK
        | '\u{ac00}'..='\u{d7af}' // Hangul
        | '\u{ff00}'..='\u{ffef}') // full width
}

/// Small letters with their accents joined to them (NFC), no marks for
/// writing direction, single spaces (the words are written so too).
fn clean(title: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out = String::with_capacity(title.len());
    for c in title.nfc() {
        match c {
            '\u{61c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => {}
            c if c.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_are_written_as_titles_are_read() {
        for w in [TAILS, HEADS, OPENINGS, BEFORE_PROFILE].concat() {
            assert_eq!(clean(w), w);
            assert!(w.chars().filter(|c| c.is_alphabetic()).count() > 1, "{w}");
        }
    }

    #[test]
    fn every_browsers_own_title_is_private() {
        // The English words are rules.rs's (`NeverShow::title_words`).
        let english = |t: &str| {
            ["private", "incognito"]
                .iter()
                .any(|w| clean(t).contains(w))
        };
        let missed: Vec<String> = samples::SAMPLES
            .iter()
            .filter(|(_, t)| !is_private(t) && !english(t))
            .map(|(from, t)| format!("{from}: {t}"))
            .collect();
        assert!(missed.is_empty(), "{}", missed.join("\n"));
        assert!(samples::SAMPLES.len() > 900);
    }

    #[test]
    fn every_word_is_found_where_the_browsers_put_it() {
        for w in TAILS {
            assert!(is_private(&format!("Page - Browser {w}")), "{w}");
            assert!(is_private(w), "{w}");
        }
        for w in HEADS {
            assert!(is_private(&format!("Page — {w}Browser")), "{w}");
        }
        for w in BEFORE_PROFILE {
            assert!(is_private(&format!("Page — {w}Work — Browser")), "{w}");
        }
        for w in OPENINGS {
            assert!(is_private(&format!("{w}Page")), "{w}");
        }
    }
}
