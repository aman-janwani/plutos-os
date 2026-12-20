//! Card numbers are never read (Task 44f, design 6.5): in any text value a
//! mirror holds, a number that passes the card number check is written as
//! `*`s. Every mirror does it as a node comes in, so the helper never sends
//! one and agentd never keeps one, whatever app or page it came from.

use std::borrow::Cow;

/// What a hidden digit becomes: one code point, as the digit was, so
/// caret, selection and line offsets (code points) stay as the app sent
/// them, and later text edits still land.
const HIDDEN: char = '*';

/// Characters that may stand between the digit groups of one number
/// ("4111 1111 1111 1111", "4111-1111-1111-1111", "4111/1111/…"), and the
/// invisible ones a page may slip between them.
fn separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '-' | '.' | '/' | '\u{a0}' | '\u{ad}' | '\u{2009}' | '\u{202f}' | '\u{200b}'
            ..='\u{200d}' | '\u{2060}' | '\u{feff}'
    )
}

/// The zero of each run of ten decimal digits a card number may be written
/// in: ASCII, Arabic-Indic and Persian, NKo, the Indic scripts (Devanagari,
/// Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam,
/// Sinhala), Thai, Lao, Tibetan, Myanmar, Khmer, Mongolian, the Tai and
/// Balinese ones, and full-width.
const ZEROS: &[u32] = &[
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
    0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x19d0, 0x1a80, 0x1a90, 0x1b50,
    0xa8d0, 0xa900, 0xa9d0, 0xaa50, 0xabf0, 0xff10,
];

/// The value of `c` as a decimal digit in any of [`ZEROS`]' scripts.
fn digit(c: char) -> Option<u32> {
    let c = c as u32;
    ZEROS
        .iter()
        .find(|z| c >= **z && c < **z + 10)
        .map(|z| c - z)
}

/// At most this many separators in a row inside one number.
const MAX_GAP: usize = 3;
/// At most this many digit groups in one number are looked at.
const MAX_GROUPS: usize = 32;
/// The longest run of digits looked at: a card number (13 to 19) and a
/// security code of up to 4 written in the same run.
const MAX_RUN: usize = 23;

/// The spans (start, end, in chars) of `chars` holding a card number: a
/// span of 13 to 19 characters that `is_digit` takes, in groups apart by
/// separators, starting at its run's first group and ending where a group
/// does, for which `ok` holds. Only a run of at most [`MAX_RUN`] such
/// characters (a card and its code) is looked at: a longer one is a list of
/// numbers or a tracking number, however its groups add up.
fn card_spans(
    chars: &[char],
    is_digit: &dyn Fn(char) -> bool,
    ok: &dyn Fn(&[char]) -> bool,
) -> Vec<(usize, usize)> {
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_digit(chars[i]) {
            i += 1;
            continue;
        }
        // One run: digit groups with short gaps of separators between them.
        let mut groups: Vec<(usize, usize)> = Vec::new();
        let mut at = i;
        loop {
            let start = at;
            while at < chars.len() && is_digit(chars[at]) {
                at += 1;
            }
            groups.push((start, at));
            let mut gap = at;
            while gap < chars.len() && separator(chars[gap]) && gap - at < MAX_GAP {
                gap += 1;
            }
            if gap > at && gap < chars.len() && is_digit(chars[gap]) {
                at = gap;
            } else {
                break;
            }
        }
        i = at;
        let total: usize = groups.iter().map(|&(s, e)| e - s).sum();
        if groups.len() > MAX_GROUPS || total > MAX_RUN {
            continue;
        }
        let Some(&(start, _)) = groups.first() else {
            continue;
        };
        let mut digits: Vec<char> = Vec::new();
        for &(s, e) in &groups {
            digits.extend_from_slice(&chars[s..e]);
            if digits.len() > 19 {
                break;
            }
            if digits.len() >= 13 && ok(&digits) {
                found.push((start, e));
            }
        }
    }
    found
}

/// `text` with every card number in it hidden: 13 to 19 digits (in any
/// script of [`ZEROS`]) that pass the Luhn check, written whole or in groups
/// apart by spaces, dashes, dots, slashes or invisible characters, from the
/// start of their run to the end of a group, so a card written with its
/// code in the same run ("4111 1111 1111 1111 123") is hidden and the code
/// left. A run of more than [`MAX_RUN`] digits is never looked at: a list of
/// numbers or a long tracking number is left alone (a controller's ruling
/// during Task 44g). Borrowed when there is none.
pub fn hide_card_numbers(text: &str) -> Cow<'_, str> {
    let chars: Vec<char> = text.chars().collect();
    let luhn_ok = |d: &[char]| luhn(&d.iter().filter_map(|c| digit(*c)).collect::<Vec<_>>());
    let spans = card_spans(&chars, &|c| digit(c).is_some(), &luhn_ok);
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out: Vec<char> = chars;
    for (s, e) in spans {
        for c in &mut out[s..e] {
            if digit(*c).is_some() {
                *c = HIDDEN;
            }
        }
    }
    Cow::Owned(out.into_iter().collect())
}

/// The runs in `text` shaped like a card number a mirror hid (13 to 19
/// `*`s in groups), as written: what agentd remembers of the values it was
/// shown, so text that writes one back is refused (Task 44f). Text with
/// stars of its own is never refused unless a value shown held the same.
pub fn hidden_card_spans(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    card_spans(&chars, &|c| c == HIDDEN, &|_| true)
        .into_iter()
        .map(|(s, e)| chars[s..e].iter().collect())
        .collect()
}

/// Whether `digits` pass the Luhn check, as every card number does.
fn luhn(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                *d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luhn_reads_known_numbers() {
        let d = |s: &str| s.chars().filter_map(digit).collect::<Vec<_>>();
        assert!(luhn(&d("4111111111111111")));
        assert!(luhn(&d("378282246310005")));
        assert!(!luhn(&d("4111111111111112")));
        assert!(luhn(&d("४१११११११११११११११")));
    }
}
