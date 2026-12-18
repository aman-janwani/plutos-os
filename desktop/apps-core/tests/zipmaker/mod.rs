//! Writes zip files byte by byte, for tests only. Every field can be made to
//! lie, which no ordinary zip program allows.
#![allow(dead_code)] // each test file uses its own part of this

use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const UTF8: u16 = 1 << 11;

/// One file, folder or link in a zip, as it will be written.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: Vec<u8>,
    /// The bytes as they lie in the zip (already squeezed).
    pub packed: Vec<u8>,
    pub method: u16,
    pub flags: u16,
    pub crc: u32,
    /// What the list says the sizes are.
    pub says_size: u64,
    pub says_packed: u64,
    /// The Unix type and rights (the upper half of the attributes).
    pub mode: u16,
    /// The lower half (DOS).
    pub dos_attributes: u16,
    /// The system it was made on: 3 is Unix, 0 is DOS and Windows.
    pub system: u8,
    /// DOS time (low half) and date (high half): 2025-07-14 09:30:20.
    pub dos_time: u32,
    /// More fields for the list.
    pub extra: Vec<u8>,
    /// Where the list says the file starts; the true place when none.
    pub says_at: Option<u64>,
}

pub fn dos_time(y: u32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> u32 {
    ((y - 1980) << 25) | (mo << 21) | (d << 16) | (h << 11) | (mi << 5) | (s / 2)
}

pub fn deflate(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

impl Item {
    pub fn stored(name: impl AsRef<[u8]>, bytes: &[u8]) -> Item {
        Item {
            name: name.as_ref().to_vec(),
            packed: bytes.to_vec(),
            method: 0,
            flags: UTF8,
            crc: crc32fast::hash(bytes),
            says_size: bytes.len() as u64,
            says_packed: bytes.len() as u64,
            mode: 0o100644,
            dos_attributes: 0,
            system: 3,
            dos_time: dos_time(2025, 7, 14, 9, 30, 20),
            extra: Vec::new(),
            says_at: None,
        }
    }

    pub fn file(name: impl AsRef<[u8]>, bytes: &[u8]) -> Item {
        let packed = deflate(bytes);
        Item {
            says_packed: packed.len() as u64,
            packed,
            method: 8,
            ..Item::stored(name, bytes)
        }
    }

    pub fn folder(name: impl AsRef<[u8]>) -> Item {
        Item {
            mode: 0o040755,
            dos_attributes: 0x10,
            ..Item::stored(name, b"")
        }
    }

    pub fn link(name: impl AsRef<[u8]>, to: &str) -> Item {
        Item::stored(name, to.as_bytes()).mode(0o120777)
    }

    pub fn mode(self, mode: u16) -> Item {
        Item { mode, ..self }
    }

    pub fn flags(self, flags: u16) -> Item {
        Item { flags, ..self }
    }

    /// Says it holds `size` bytes, whatever it holds.
    pub fn says(self, size: u64) -> Item {
        Item {
            says_size: size,
            ..self
        }
    }

    pub fn extra(mut self, id: u16, body: &[u8]) -> Item {
        self.extra.extend(id.to_le_bytes());
        self.extra.extend((body.len() as u16).to_le_bytes());
        self.extra.extend(body);
        self
    }

    /// The Unicode name field, with the checksum of the plain name.
    pub fn unicode_name(self, name: &str, checksum_of: &[u8]) -> Item {
        let mut body = vec![1u8];
        body.extend(crc32fast::hash(checksum_of).to_le_bytes());
        body.extend(name.as_bytes());
        self.extra(0x7075, &body)
    }

    /// What stands before the bytes of the file.
    pub fn head(&self) -> Vec<u8> {
        let mut b = b"PK\x03\x04".to_vec();
        b.extend(20u16.to_le_bytes());
        b.extend(self.flags.to_le_bytes());
        b.extend(self.method.to_le_bytes());
        b.extend(self.dos_time.to_le_bytes());
        b.extend(self.crc.to_le_bytes());
        b.extend(small(self.says_packed).to_le_bytes());
        b.extend(small(self.says_size).to_le_bytes());
        b.extend((self.name.len() as u16).to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(&self.name);
        b
    }

    /// Its entry in the list. `at`: where its head is.
    pub fn entry(&self, at: u64) -> Vec<u8> {
        let at = self.says_at.unwrap_or(at);
        let mut big = Vec::new();
        for n in [self.says_size, self.says_packed, at] {
            if n >= u64::from(u32::MAX) {
                big.extend(n.to_le_bytes());
            }
        }
        let mut extra = Vec::new();
        if !big.is_empty() {
            extra.extend(1u16.to_le_bytes());
            extra.extend((big.len() as u16).to_le_bytes());
            extra.extend(big);
        }
        extra.extend(&self.extra);
        let mut b = b"PK\x01\x02".to_vec();
        b.extend([20, self.system]);
        b.extend(20u16.to_le_bytes());
        b.extend(self.flags.to_le_bytes());
        b.extend(self.method.to_le_bytes());
        b.extend(self.dos_time.to_le_bytes());
        b.extend(self.crc.to_le_bytes());
        b.extend(small(self.says_packed).to_le_bytes());
        b.extend(small(self.says_size).to_le_bytes());
        b.extend((self.name.len() as u16).to_le_bytes());
        b.extend((extra.len() as u16).to_le_bytes());
        b.extend(0u16.to_le_bytes()); // comment
        b.extend(0u16.to_le_bytes()); // disk
        b.extend(0u16.to_le_bytes()); // internal attributes
        b.extend(self.dos_attributes.to_le_bytes());
        b.extend(self.mode.to_le_bytes());
        b.extend(small(at).to_le_bytes());
        b.extend(&self.name);
        b.extend(extra);
        b
    }
}

fn small(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// A whole zip.
#[derive(Clone, Debug, Default)]
pub struct Maker {
    /// Bytes in front of the zip that its places don't count.
    pub before: Vec<u8>,
    pub items: Vec<Item>,
    pub comment: Vec<u8>,
    /// How many entries the end record says there are, when not the truth.
    pub says_entries: Option<u64>,
    /// How long the end record says the list is.
    pub says_list_len: Option<u64>,
    /// Writes the larger end record that zips over 4 GB have.
    pub big: bool,
    /// The number of this disk of a split zip.
    pub disk: u16,
    /// Bytes after the end record.
    pub after: Vec<u8>,
}

impl Maker {
    pub fn of(items: impl IntoIterator<Item = Item>) -> Maker {
        Maker {
            items: items.into_iter().collect(),
            ..Maker::default()
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        let mut list = Vec::new();
        for i in &self.items {
            list.extend(i.entry(b.len() as u64));
            b.extend(i.head());
            b.extend(&i.packed);
        }
        let at = b.len() as u64;
        b.extend(&list);
        let end = self.end(at, list.len() as u64, self.items.len() as u64);
        [self.before.clone(), b, end, self.after.clone()].concat()
    }

    /// The end record(s) for a list of `len` bytes at `at`.
    pub fn end(&self, at: u64, len: u64, entries: u64) -> Vec<u8> {
        let len = self.says_list_len.unwrap_or(len);
        let entries = self.says_entries.unwrap_or(entries);
        let mut b = Vec::new();
        if self.big {
            b.extend(b"PK\x06\x06");
            b.extend(44u64.to_le_bytes());
            b.extend([45, 3, 45, 0]);
            b.extend([0u8; 8]); // disks
            for n in [entries, entries, len, at] {
                b.extend(n.to_le_bytes());
            }
            b.extend(b"PK\x06\x07");
            b.extend(0u32.to_le_bytes());
            b.extend((at + len).to_le_bytes());
            b.extend(1u32.to_le_bytes());
        }
        b.extend(b"PK\x05\x06");
        b.extend(self.disk.to_le_bytes());
        b.extend(self.disk.to_le_bytes());
        let short = if self.big { u16::MAX } else { entries as u16 };
        b.extend(short.to_le_bytes());
        b.extend(short.to_le_bytes());
        for n in [len, at] {
            let n = if self.big { u32::MAX } else { small(n) };
            b.extend(n.to_le_bytes());
        }
        b.extend((self.comment.len() as u16).to_le_bytes());
        b.extend(&self.comment);
        b
    }
}

/// A file of any length that is zeros but for a few pieces, and counts what
/// is read of it.
pub struct Sparse {
    pub len: u64,
    pub pieces: Vec<(u64, Vec<u8>)>,
    pub at: u64,
    pub read: Cell<u64>,
}

impl Sparse {
    pub fn new(len: u64, pieces: Vec<(u64, Vec<u8>)>) -> Sparse {
        Sparse {
            len,
            pieces,
            at: 0,
            read: Cell::new(0),
        }
    }
}

impl Read for Sparse {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (buf.len() as u64).min(self.len.saturating_sub(self.at)) as usize;
        let buf = &mut buf[..n];
        buf.fill(0);
        for (from, bytes) in &self.pieces {
            let first = self.at.max(*from);
            let last = (self.at + n as u64).min(from + bytes.len() as u64);
            if first < last {
                let piece = &bytes[(first - from) as usize..(last - from) as usize];
                let to = (first - self.at) as usize;
                buf[to..to + piece.len()].copy_from_slice(piece);
            }
        }
        self.at += n as u64;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

impl Seek for Sparse {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to {
            SeekFrom::Start(n) => n,
            SeekFrom::End(n) => self.len.checked_add_signed(n).unwrap(),
            SeekFrom::Current(n) => self.at.checked_add_signed(n).unwrap(),
        };
        Ok(self.at)
    }
}
