//! Copying a bundle into the home folder. Nothing here overwrites or deletes a
//! user file: a name clash becomes `name (from Windows).ext`. When the bundle
//! has a checksum for a file, the bytes are checked before the file is placed,
//! and a file that does not match is never placed.

use pikko_migrate::checksums::{HashingReader, Sum};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// Written at the wanted name.
    AsIs(PathBuf),
    /// The wanted name was taken by something different; written beside it.
    Renamed(PathBuf),
    /// The same bytes were already there (a resumed copy); nothing written.
    AlreadyThere(PathBuf),
}

impl Placed {
    pub fn path(&self) -> &Path {
        match self {
            Placed::AsIs(p) | Placed::Renamed(p) | Placed::AlreadyThere(p) => p,
        }
    }
}

/// `name.ext` -> `name (from Windows).ext`, then `name (from Windows 2).ext`...
pub fn clash_name(file_name: &str, n: u32) -> String {
    let tag = if n <= 1 {
        "(from Windows)".to_string()
    } else {
        format!("(from Windows {n})")
    };
    match file_name.rfind('.') {
        Some(i) if i > 0 => format!("{} {tag}{}", &file_name[..i], &file_name[i..]),
        _ => format!("{file_name} {tag}"),
    }
}

fn present(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

fn hash_file(p: &Path) -> io::Result<[u8; 32]> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

fn same_content(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else {
        return false;
    };
    if !ma.is_file() || !mb.is_file() || ma.len() != mb.len() {
        return false;
    }
    matches!((hash_file(a), hash_file(b)), (Ok(x), Ok(y)) if x == y)
}

fn temp_name(dest: &Path) -> PathBuf {
    let mut h = Sha256::new();
    h.update(dest.as_os_str().as_encoded_bytes());
    let hex: String = h.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    dest.with_file_name(format!(".pikko-import-{hex}.part"))
}

/// Copies `src` to `dest` without ever replacing something that exists. The bytes
/// go to a private temporary file in the same folder first and are then linked
/// into place (`link` fails if the name exists), so a crash leaves either nothing
/// or a whole file. Only our own temporary file is ever removed.
///
/// With `expected`, the bytes read must have that SHA-256, or nothing is placed
/// and the error kind is `InvalidData`. The file keeps `src`'s modified time.
pub fn copy_no_clobber(src: &Path, dest: &Path, expected: Option<&Sum>) -> io::Result<Placed> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_name(dest);
    {
        let from = File::open(src)?;
        let modified = from.metadata().and_then(|m| m.modified()).ok();
        let mut reader = HashingReader::new(from);
        // The temporary name is ours alone; recreate it if an earlier run died.
        let _ = fs::remove_file(&tmp);
        let mut to = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        io::copy(&mut reader, &mut to)?;
        to.flush()?;
        if let Some(t) = modified {
            let _ = to.set_modified(t);
        }
        to.sync_all()?;
        if let Some(want) = expected
            && reader.finish().0 != *want
        {
            drop(to);
            let _ = fs::remove_file(&tmp);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "does not match its checksum",
            ));
        }
    }
    let result = place(&tmp, dest);
    let _ = fs::remove_file(&tmp);
    result
}

fn place(tmp: &Path, dest: &Path) -> io::Result<Placed> {
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad file name"))?
        .to_string();
    for n in 0u32..10_000 {
        let candidate = if n == 0 {
            dest.to_path_buf()
        } else {
            dest.with_file_name(clash_name(&name, n))
        };
        if present(&candidate) {
            if same_content(tmp, &candidate) {
                return Ok(Placed::AlreadyThere(candidate));
            }
            continue;
        }
        match fs::hard_link(tmp, &candidate) {
            Ok(()) => {
                return Ok(if n == 0 {
                    Placed::AsIs(candidate)
                } else {
                    Placed::Renamed(candidate)
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many name clashes"))
}

/// Every plain file under `dir`: `(path, path relative to dir with '/')`. Links
/// and anything unreadable are left out (the second value counts them).
pub fn walk_files(dir: &Path) -> (Vec<(PathBuf, String)>, u64) {
    let mut out = Vec::new();
    let mut skipped = 0;
    fn go(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, String)>, skipped: &mut u64) {
        let Ok(rd) = fs::read_dir(dir) else {
            *skipped += 1;
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let Ok(ty) = e.file_type() else {
                *skipped += 1;
                continue;
            };
            if ty.is_symlink() {
                *skipped += 1;
            } else if ty.is_dir() {
                go(root, &p, out, skipped);
            } else if ty.is_file() {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((p, rel));
            }
        }
    }
    go(dir, dir, &mut out, &mut skipped);
    (out, skipped)
}

/// The SHA-256 of a whole file.
pub fn sum_of(p: &Path) -> io::Result<Sum> {
    pikko_migrate::checksums::hash_file(p)
}

/// A relative path that stays inside its folder: no `..`, no root, no drive.
pub fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains(':')
        && !rel
            .split(['/', '\\'])
            .any(|c| c == ".." || c.contains('\0'))
}
