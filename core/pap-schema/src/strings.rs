//! The per-stream string table behind every `*_ref` field.
//!
//! One table per stream (one per provider ring, one per fd 3 response, one
//! per fd 4 stream). Refs are 1-based; 0 means the empty string. A frame's
//! `new_strings` append to the table in order, and a resync clears it.

use std::collections::HashMap;

use crate::header::FrameError;

/// At most this many strings in one table.
pub const MAX_STRINGS: usize = 65_536;
/// At most this many bytes (UTF-8) in one string.
pub const MAX_STRING_BYTES: usize = 4_096;
/// At most this many string bytes in one table, so a hostile producer can't
/// make a reader hold 65,536 × 4 KiB.
pub const MAX_STRING_TABLE_BYTES: usize = 8 * 1024 * 1024;

/// A table is used on one side only: a producer calls [`Self::intern`] and
/// [`Self::take_new`], a consumer calls [`Self::extend`] and [`Self::get`].
#[derive(Debug, Default, Clone)]
pub struct StringTable {
    strings: Vec<String>,
    /// Producer side only: string -> ref, filled by `intern`.
    index: HashMap<String, u32>,
    bytes: usize,
    /// Producer side: how many of `strings` (at the end) are not sent yet.
    pending: usize,
}

impl StringTable {
    /// Producer side: the ref of `s`, adding it if new. A new string is
    /// collected for the next frame's `new_strings` ([`Self::take_new`]).
    ///
    /// A string over [`MAX_STRING_BYTES`] is cut at a character boundary.
    /// When the table is full it returns 0 (the empty string); the producer
    /// should then resync ([`Self::clear`] and a fresh snapshot).
    pub fn intern(&mut self, s: &str) -> u32 {
        let s = truncate(s, MAX_STRING_BYTES);
        if let Some(&r) = self.index.get(s) {
            return r;
        }
        if self.strings.len() >= MAX_STRINGS || self.bytes + s.len() > MAX_STRING_TABLE_BYTES {
            return 0;
        }
        self.push(s.to_string());
        let r = self.strings.len() as u32;
        self.index.insert(s.to_string(), r);
        self.pending += 1;
        r
    }

    /// Producer side: the strings added since the last call, for the next
    /// frame's `new_strings`.
    pub fn take_new(&mut self) -> Vec<String> {
        let start = self.strings.len() - self.pending;
        self.pending = 0;
        self.strings[start..].to_vec()
    }

    /// Consumer side: appends a frame's `new_strings`. All or nothing: a
    /// frame that would break a limit adds nothing and is refused.
    pub fn extend(&mut self, new: &[String]) -> Result<(), FrameError> {
        if new.len() > MAX_STRINGS - self.strings.len() {
            return Err(FrameError::Body(format!(
                "string table over {MAX_STRINGS} strings"
            )));
        }
        let mut added = 0usize;
        for s in new {
            if s.len() > MAX_STRING_BYTES {
                return Err(FrameError::Body(format!(
                    "string of {} bytes is over {MAX_STRING_BYTES}",
                    s.len()
                )));
            }
            added += s.len();
        }
        if added > MAX_STRING_TABLE_BYTES - self.bytes {
            return Err(FrameError::Body(format!(
                "string table over {MAX_STRING_TABLE_BYTES} bytes"
            )));
        }
        for s in new {
            self.push(s.clone());
        }
        Ok(())
    }

    /// The string behind a ref; `None` for 0 and for refs past the end.
    pub fn get(&self, r: u32) -> Option<&str> {
        let i = (r as usize).checked_sub(1)?;
        self.strings.get(i).map(String::as_str)
    }

    /// Empties the table (a resync).
    pub fn clear(&mut self) {
        self.strings.clear();
        self.index.clear();
        self.bytes = 0;
        self.pending = 0;
    }

    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// About how many bytes a consumer's table takes in memory.
    pub fn memory(&self) -> usize {
        self.bytes + self.strings.len() * 2 * std::mem::size_of::<String>()
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    /// Appends without indexing: only [`Self::intern`] (the producer side)
    /// needs the reverse index, so a consumer's table holds each string once.
    fn push(&mut self, s: String) {
        self.bytes += s.len();
        self.strings.push(s);
    }
}

/// `s` cut to at most `max` bytes at a character boundary.
pub(crate) fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
