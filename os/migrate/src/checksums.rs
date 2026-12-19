//! Per-file SHA-256 sums for a bundle, kept in `checksums.sha256` at its top.
//! The layout is the one `sha256sum -c` reads (`<64 hex>  <path>`), so anyone
//! can check a bundle by hand. The Windows assistant writes a sum for every
//! file it copies, after reading the copy back; the import on Plutos checks
//! each file against its sum before it places it.

use crate::manifest::Error;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// The file name, at the top of the bundle.
pub const CHECKSUMS_FILE: &str = "checksums.sha256";

/// Files at the top of a bundle that describe it and are not themselves listed.
pub const BUNDLE_NOTES: &[&str] = &["manifest.json", CHECKSUMS_FILE, LEFT_OUT_FILE];

/// The plain list of what could not be copied, and why (made by the assistant).
pub const LEFT_OUT_FILE: &str = "left-out.txt";

pub type Sum = [u8; 32];

pub fn to_hex(s: &Sum) -> String {
    s.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(t: &str) -> Option<Sum> {
    if t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&t[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn finish(h: Sha256) -> Sum {
    let mut s = [0u8; 32];
    s.copy_from_slice(&h.finalize());
    s
}

/// A reader that hashes what passes through it.
pub struct HashingReader<R> {
    inner: R,
    hasher: Sha256,
    bytes: u64,
}

impl<R: Read> HashingReader<R> {
    pub fn new(inner: R) -> Self {
        HashingReader {
            inner,
            hasher: Sha256::new(),
            bytes: 0,
        }
    }
    /// The sum and length of everything read so far.
    pub fn finish(self) -> (Sum, u64) {
        (finish(self.hasher), self.bytes)
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
}

pub fn hash_file(p: &Path) -> io::Result<Sum> {
    let mut r = HashingReader::new(File::open(p)?);
    io::copy(&mut r, &mut io::sink())?;
    Ok(r.finish().0)
}

/// Copies `src` to `dst` and proves the copy: the bytes read from `src` are
/// hashed on the way, `dst` is flushed to the disk and read back, and the two
/// sums must match. `src` is only ever opened for reading. `dst`'s modified
/// time is set to `src`'s, so photos keep their dates. On a mismatch `dst` is
/// removed and the error kind is `InvalidData`.
pub fn copy_checked(src: &Path, dst: &Path) -> io::Result<Sum> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let from = File::open(src)?;
    let modified = from.metadata().and_then(|m| m.modified()).ok();
    let mut reader = HashingReader::new(from);
    {
        let mut to = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(dst)?;
        io::copy(&mut reader, &mut to)?;
        to.flush()?;
        if let Some(t) = modified {
            // Best effort: a drive that keeps no times still gets the file.
            let _ = to.set_modified(t);
        }
        to.sync_all()?;
    }
    let (read_sum, _) = reader.finish();
    let written = hash_file(dst)?;
    if written != read_sum {
        let _ = fs::remove_file(dst);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the copy does not match the original",
        ));
    }
    Ok(read_sum)
}

/// A relative path that stays inside the bundle: `/` separators, no `..`, no
/// root, no drive letter, no line breaks.
pub fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains(['\\', ':', '\n', '\r', '\0'])
        && !rel
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == "..")
}

/// The sums of a bundle, by path relative to its top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checksums {
    map: BTreeMap<String, Sum>,
}

impl Checksums {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file. A path that is not safe is refused.
    pub fn insert(&mut self, rel: &str, sum: Sum) -> Result<(), Error> {
        if !safe_rel(rel) {
            return Err(Error::Parse(format!("not a bundle path: {rel}")));
        }
        self.map.insert(rel.to_string(), sum);
        Ok(())
    }

    pub fn get(&self, rel: &str) -> Option<&Sum> {
        self.map.get(rel)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Sum)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The text of `checksums.sha256`, sorted by path.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (rel, sum) in &self.map {
            out.push_str(&to_hex(sum));
            out.push_str("  ");
            out.push_str(rel);
            out.push('\n');
        }
        out
    }

    /// Reads `checksums.sha256`. A bad line, an unsafe path or a path listed
    /// twice makes the whole list damaged.
    pub fn parse(text: &str) -> Result<Checksums, Error> {
        let mut c = Checksums::new();
        for (n, line) in text.lines().enumerate() {
            if line.is_empty() {
                continue;
            }
            let bad = || Error::Parse(format!("line {} of the checksum list", n + 1));
            let (hex, rest) = line.split_at_checked(64).ok_or_else(bad)?;
            let rel = rest.strip_prefix("  ").ok_or_else(bad)?;
            let sum = from_hex(hex).ok_or_else(bad)?;
            if !safe_rel(rel) || c.map.contains_key(rel) {
                return Err(bad());
            }
            c.map.insert(rel.to_string(), sum);
        }
        Ok(c)
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let mut f = File::create(path).map_err(|e| Error::Io(e.to_string()))?;
        f.write_all(self.render().as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|e| Error::Io(e.to_string()))
    }

    pub fn load(path: &Path) -> Result<Checksums, Error> {
        let text = fs::read_to_string(path).map_err(|e| Error::Io(e.to_string()))?;
        Checksums::parse(&text)
    }
}

/// Every plain file under `root` as a `/` path, leaving out the notes at the top.
pub(crate) fn bundle_files(root: &Path) -> Result<Vec<String>, Error> {
    fn go(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), Error> {
        for e in fs::read_dir(dir).map_err(|e| Error::Io(e.to_string()))? {
            let e = e.map_err(|e| Error::Io(e.to_string()))?;
            let p: PathBuf = e.path();
            let ty = e.file_type().map_err(|e| Error::Io(e.to_string()))?;
            if ty.is_dir() {
                go(root, &p, out)?;
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                if !BUNDLE_NOTES.contains(&rel.as_str()) {
                    out.push(rel);
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(root, root, &mut out)?;
    out.sort();
    Ok(out)
}

/// The list matches the folder: every file in the bundle is listed, and every
/// listed file is there. (Sizes and sums are checked when each file is read.)
pub fn check_listing(root: &Path, sums: &Checksums) -> Result<(), Error> {
    let files = bundle_files(root)?;
    for rel in &files {
        if sums.get(rel).is_none() {
            return Err(Error::Damaged(format!("{rel} is not in the checksum list")));
        }
    }
    for (rel, _) in sums.iter() {
        if files.binary_search_by(|f| f.as_str().cmp(rel)).is_err() {
            return Err(Error::Damaged(format!("{rel} is missing")));
        }
    }
    Ok(())
}

/// Reads every listed file and compares its sum (for a full check by hand).
pub fn verify_all(root: &Path, sums: &Checksums) -> Result<(), Error> {
    check_listing(root, sums)?;
    for (rel, want) in sums.iter() {
        let got = hash_file(&root.join(rel)).map_err(|e| Error::Io(e.to_string()))?;
        if &got != want {
            return Err(Error::Damaged(format!("{rel} does not match its checksum")));
        }
    }
    Ok(())
}
