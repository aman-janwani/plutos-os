//! Zip files: what is inside one, taking the files out, and making one.
//!
//! A zip comes from anyone, so nothing it says is believed. The list at its
//! end is read within fixed limits, before anything is kept in memory
//! ([`look`]), and becomes a [`Plan`]: plain names in folders below one new
//! folder, with no links, no `..` and no path from the root. Only a plan is
//! written out ([`extract`]), into a folder the job makes itself, where every
//! file and folder is new: nothing is followed, replaced or left half done.
//! A zip is made the same way ([`gather`], then [`compress`]), as one new
//! file that [`extract`] can take out again.
//!
//! The zip's list is read by the code here; the bytes of a file go through
//! flate2 or deflate64. There is no window and no GTK: Files gives what
//! differs between computers (free room, the time zone, a way to write that
//! follows no link) as a [`Disk`], so every rule is tested with a zip made to
//! break it.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, DirBuilder, File, FileTimes, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::files::{is_hostile, name_cmp, split_counter, split_ext};

mod make;

pub use make::{Load, Origin, compress, gather, zip_name};

/// Files and folders together, with the folders that only appear in paths.
pub const MAX_ENTRIES: usize = 100_000;
/// The zip's list of what is in it.
pub const MAX_LIST_BYTES: u64 = 64_000_000;
/// Folders in folders.
pub const MAX_DEPTH: usize = 64;
/// A path below the new folder. The system takes 4,096 bytes with everything
/// before it, so no program could open a longer one.
const MAX_PATH_BYTES: usize = 3_000;

/// What a name may have on the disks people use.
const NAME_BYTES: usize = 255;
/// The same for a disk that refused a name (some encrypted folders take 143).
const PLAIN_NAME_BYTES: usize = 140;
/// The new folder's name leaves room for a number and for the job's own name.
const FOLDER_NAME_BYTES: usize = 200;
/// An ending longer than this is no ending (`.jpeg`, `.tar.gz`).
const MAX_ENDING: usize = 32;

const MB: u64 = 1_000_000;
const GB: u64 = 1_000 * MB;
/// What a job over [`SMALL_JOB`] leaves free on the computer's own disk: a
/// full one stops the desktop.
const KEEP_FREE: u64 = GB;
const SMALL_JOB: u64 = 100 * MB;
/// Disks give room in blocks.
const BLOCK: u64 = 4096;
/// The room is looked at again after this much.
const ROOM_BYTES: u64 = 16 * MB;
const ROOM_FILES: u32 = 256;

const LIST_BUFFER: usize = 64 * 1024;
const FILE_BUFFER: usize = 128 * 1024;

const NONE: u32 = u32::MAX;

// ------------------------------------------------------------------- errors

/// Why a zip wasn't looked at, taken out or made.
#[derive(Debug)]
pub enum ZipError {
    Damaged,
    /// A path that leaves its folder with `..`.
    Climbs,
    TooMany,
    TooDeep,
    Password,
    /// A way of squeezing that isn't known here, or one part of a split zip.
    Packing,
    /// Nothing to take out or to put in: there is nothing, or all of it is
    /// left out.
    Nothing {
        links: u32,
        special: u32,
    },
    NoRoom {
        needed: u64,
        free: u64,
    },
    /// It fits, but would leave less than 1 GB on the computer's own disk.
    TooTight {
        needed: u64,
    },
    /// Something that was to go into a zip.
    Unreadable {
        name: String,
    },
    /// It became another while it was read.
    Changed {
        name: String,
    },
    Stopped,
    /// The disk, not the zip.
    Io(io::Error),
}

impl ZipError {
    /// The words for the person who opens a zip; none for
    /// [`ZipError::Stopped`] and [`ZipError::Io`], which the caller knows
    /// more about.
    pub fn words(&self) -> Option<String> {
        Some(match self {
            ZipError::Damaged => "This zip is damaged, so nothing was extracted.".into(),
            ZipError::Climbs => "This zip tries to put files outside its own folder, so Plutos \
                                 won't extract it."
                .into(),
            ZipError::TooMany => "This zip has too many files for Plutos to open.".into(),
            ZipError::TooDeep => "The folders in this zip go too deep for Plutos to open.".into(),
            ZipError::Password => "This zip has a password. Plutos can't open those yet.".into(),
            ZipError::Packing => "This zip is packed in a way Plutos can't open yet.".into(),
            ZipError::Nothing { links, special } => match left_out(*links, *special) {
                None => "This zip is empty.".into(),
                Some(what) => format!("There is nothing to extract in this zip. {what}"),
            },
            ZipError::NoRoom {
                needed: u64::MAX, ..
            } => "This zip needs more room than any disk has.".into(),
            ZipError::NoRoom { needed, free } => format!(
                "This zip needs {}, and only {} is free there.",
                size_words(*needed),
                size_words(*free)
            ),
            ZipError::TooTight { needed } => format!(
                "This zip needs {}, which would leave less than 1 GB free on this computer.",
                size_words(*needed)
            ),
            // Only where a zip is made.
            ZipError::Unreadable { .. } | ZipError::Changed { .. } => return self.making_words(),
            ZipError::Stopped | ZipError::Io(_) => return None,
        })
    }

    /// The same for the person who makes one.
    pub fn making_words(&self) -> Option<String> {
        Some(match self {
            ZipError::Unreadable { name } => {
                format!("Plutos couldn't read {name}, so no zip was made.")
            }
            ZipError::Changed { name } => {
                format!("{name} changed while Plutos was reading it, so no zip was made.")
            }
            ZipError::TooMany => "There are too many files for one zip, so no zip was made.".into(),
            ZipError::TooDeep => "The folders go too deep for one zip, so no zip was made.".into(),
            ZipError::Nothing { links, special } => match left_out(*links, *special) {
                None => "There is nothing to compress here.".into(),
                Some(what) => format!("There is nothing to compress here. {what}"),
            },
            // How small the files get is known only at the end.
            ZipError::NoRoom { needed, free } if *needed < u64::MAX => format!(
                "This zip needs at least {}, and only {} is free there.",
                size_words(*needed),
                size_words(*free)
            ),
            ZipError::TooTight { needed } => format!(
                "This zip needs at least {}, which would leave less than 1 GB free on this \
                 computer.",
                size_words(*needed)
            ),
            _ => return self.words(),
        })
    }

    /// Reading failed: the zip ends too early or makes no sense, the disk it
    /// is on failed, or [`Asking`] was told to stop.
    fn reading(e: io::Error) -> ZipError {
        match e.kind() {
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::InvalidData
            | io::ErrorKind::InvalidInput => ZipError::Damaged,
            _ if e.get_ref().is_some_and(|e| e.is::<Stop>()) => ZipError::Stopped,
            _ => ZipError::Io(e),
        }
    }
}

/// `2 links and 1 special file were left out.`
fn left_out(links: u32, special: u32) -> Option<String> {
    let count = |n: u32, one: &str, more: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {more}"),
    };
    let links_words = count(links, "link", "links");
    let special_words = count(special, "special file", "special files");
    let what = match (links, special) {
        (0, 0) => return None,
        (_, 0) => links_words,
        (0, _) => special_words,
        _ => format!("{links_words} and {special_words}"),
    };
    let were = if links.saturating_add(special) == 1 {
        "was"
    } else {
        "were"
    };
    Some(format!("{what} {were} left out."))
}

/// A size in a sentence: `2 MB`, `1.5 GB`.
pub fn size_words(n: u64) -> String {
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if v < 999.5 {
            break;
        }
        v /= 1000.0;
        unit = next;
    }
    let number = if v < 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    };
    format!("{} {unit}", number.strip_suffix(".0").unwrap_or(&number))
}

// --------------------------------------------------------------------- names

/// A zip's name without its `.zip`.
pub fn stem(name: &str) -> &str {
    let cut = name.len().saturating_sub(4);
    match name.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(".zip") => &name[..cut],
        _ => name,
    }
}

/// The start of `s`, at most `max` bytes, never half a letter.
fn cut(s: &str, max: usize) -> &str {
    &s[..s.floor_char_boundary(max)]
}

/// `name` in at most `max` bytes, with its ending.
fn shorten(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_owned();
    }
    let (start, ending) = match split_ext(name) {
        (_, e) if e.len() > MAX_ENDING => (name, ""),
        parts => parts,
    };
    format!("{}{ending}", cut(start, max - ending.len()))
}

/// A name that every disk takes, for one that refused `name`: a stick can't
/// hold `12:30?.txt`.
fn plain_name(name: &str) -> String {
    let name = name.replace([':', '*', '?', '"', '<', '>', '|', '\\'], "_");
    // A shorter one can end with a dot or a space again.
    let name = shorten(name.trim_end_matches(['.', ' ']), PLAIN_NAME_BYTES);
    match name.trim_end_matches(['.', ' ']) {
        "" => "_".to_owned(),
        name => name.to_owned(),
    }
}

/// Whether a disk said no to a name, not to the file.
fn refuses_name(e: &io::Error) -> bool {
    // The system's "illegal byte sequence".
    const ILSEQ: i32 = if cfg!(target_os = "linux") { 84 } else { 92 };
    matches!(
        e.kind(),
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidFilename | io::ErrorKind::NotFound
    ) || e.raw_os_error() == Some(ILSEQ)
}

/// `name` without the difference between big and small letters. Both ways, as
/// a disk may compare either: `s` and `ſ` have the same big letter, `k` and the
/// sign for Kelvin the same small one.
fn one_case(name: &str) -> String {
    name.to_lowercase().to_uppercase()
}

/// More tries than a folder of one zip can have names: a disk that says
/// every name is taken can't keep [`Names::find`] going for ever.
const MOST_TRIES: usize = MAX_ENTRIES + 2;

/// Names that are taken get a number. One counter for each folder and name,
/// so a zip with the same name 100,000 times is no slower than another.
#[derive(Default)]
struct Names {
    next: HashMap<u64, u64>,
    hasher: RandomState,
}

impl Names {
    /// `make`s something called `wanted` in folder `place`, or the first of
    /// `wanted (2)`, `wanted (3)`… that is free; `make` says which are
    /// taken. A name the disk refuses is made plainer once. Also gives the
    /// name it got. After [`MOST_TRIES`] names that are taken it gives up.
    fn find<T>(
        &mut self,
        place: u32,
        wanted: &str,
        folder: bool,
        make: &mut dyn FnMut(&str) -> io::Result<T>,
    ) -> io::Result<(T, String)> {
        // `x (18446744073709551615)` can be there too.
        let after = |n: u64| n.checked_add(1).unwrap_or(2).max(2);
        let mut name = wanted.to_owned();
        let mut most = NAME_BYTES;
        let mut number = None;
        let mut tries = 0;
        loop {
            // `photo.jpg`, `photo (2).jpg` -> `photo`, `.jpg` and 2.
            let (stem, ending) = match split_ext(&name) {
                (stem, e) if !folder && e.len() <= MAX_ENDING => (stem, e),
                _ => (name.as_str(), ""),
            };
            let (start, first) = split_counter(stem);
            // Room for any number, so the counter's key never changes.
            let start = cut(start, most - ending.len() - " (18446744073709551615)".len());
            let key = (place, one_case(start), one_case(ending));
            let key = self.hasher.hash_one(key);
            let this = match number {
                None => name.clone(),
                Some(n) => format!("{start} ({n}){ending}"),
            };
            match make(&this) {
                Ok(made) => {
                    if let Some(n) = number {
                        self.next.insert(key, after(n));
                    }
                    return Ok((made, this));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    tries += 1;
                    if tries == MOST_TRIES {
                        return Err(e);
                    }
                    number = Some(match number {
                        Some(n) => after(n),
                        None => self.next.get(&key).copied().unwrap_or(2).max(after(first)),
                    });
                }
                Err(e) if most == NAME_BYTES && refuses_name(&e) => {
                    name = plain_name(&name);
                    most = PLAIN_NAME_BYTES;
                    number = None;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// One part of a path as a name a disk can hold: no control characters and
/// none that turn the text around (`photo…gpj.exe`), not only dots, not too
/// long.
fn clean(part: &str) -> String {
    let only_dots = part.bytes().all(|b| b == b'.');
    let name: String = part
        .chars()
        .map(|c| {
            if only_dots || is_hostile(c) || c == '\u{FFFD}' {
                '_'
            } else {
                c
            }
        })
        .collect();
    shorten(&name, NAME_BYTES)
}

/// What a new folder is called after the zip it comes from, and a new zip
/// after what is in it.
fn folder_name(stem: &str) -> String {
    // A name that starts with a dot is hidden, and can change how programs
    // start.
    let name = clean(stem.trim_start_matches('.'));
    match name.trim() {
        "" => "Archive".to_owned(),
        _ => shorten(&name, FOLDER_NAME_BYTES),
    }
}

/// The upper half of code page 437, the letters of the first PCs: a zip's
/// names when nothing says otherwise.
const OLD_LETTERS: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐\
                           └┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{A0}";

fn old_text(raw: &[u8]) -> String {
    let upper: Vec<char> = OLD_LETTERS.chars().collect();
    raw.iter()
        .map(|&b| match b.checked_sub(0x80) {
            None => char::from(b),
            Some(i) => upper.get(usize::from(i)).copied().unwrap_or('_'),
        })
        .collect()
}

// ---------------------------------------------------------------- the plan

/// A date as the zip gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Never,
    /// Seconds since 1970.
    Unix(i64),
    /// DOS time and date, in whatever time zone it was made.
    Local(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Stored,
    Deflate,
    Deflate64,
}

/// Where the bytes of a file are.
#[derive(Debug, Clone, Copy)]
struct Packed {
    /// Its head, from the start of the zip.
    at: u64,
    packed: u64,
    size: u64,
    crc: u32,
    method: Method,
}

#[derive(Debug, Clone, Copy)]
enum What {
    /// `at` is its head, as for a file; used only where a zip is made.
    Folder {
        at: u64,
    },
    File(Packed),
}

#[derive(Debug)]
struct Node {
    /// Always earlier in the list, so a folder is made before what is in it.
    parent: u32,
    /// Its name in `Plan::names`.
    start: u32,
    len: u16,
    /// The zip's Unix type and rights, 0 when it has none.
    mode: u16,
    /// The next folder with the same hash.
    next: u32,
    when: When,
    what: What,
}

/// What will be taken out of a zip, and where: made by [`look`], which has
/// checked all of it.
#[derive(Debug)]
pub struct Plan {
    nodes: Vec<Node>,
    /// Every name, one after the other.
    names: String,
    /// The one folder everything is in, used as it is.
    root: u32,
    name: String,
    files: u32,
    folders: u32,
    size: u64,
    /// The room it takes on a disk, in whole blocks.
    needed: u64,
    links: u32,
    special: u32,
    /// Where the list starts; every file's bytes are before it.
    list: u64,
}

impl Plan {
    pub fn files(&self) -> u32 {
        self.files
    }

    /// Without the one that becomes the new folder.
    pub fn folders(&self) -> u32 {
        self.folders
    }

    /// All files together. A sum too large to count is the largest number.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// What the new folder is called, before any number.
    pub fn folder_name(&self) -> &str {
        &self.name
    }

    /// `2 links were left out.`
    pub fn left_out(&self) -> Option<String> {
        left_out(self.links, self.special)
    }

    /// The first few files, in the order people count, as paths in the new
    /// folder. Folders when there are no files.
    pub fn first_names(&self, most: usize) -> Vec<String> {
        let mut first: Vec<String> = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let i = i as u32;
            if i == self.root || matches!(node.what, What::File(_)) != (self.files > 0) {
                continue;
            }
            let path = self.path(i);
            let at = first.partition_point(|p| name_cmp(p, &path) != Ordering::Greater);
            if at < most {
                first.insert(at, path);
                first.truncate(most);
            }
        }
        first
    }

    /// Whether there is room for it where `free` bytes are free (none: the
    /// disk doesn't say). `own_disk`: the computer's own, which has to keep
    /// some.
    pub fn fits(&self, free: Option<u64>, own_disk: bool) -> Result<(), ZipError> {
        fits(self.needed, free, own_disk)
    }

    /// What to ask before a small zip that grows huge is taken out: over
    /// 1 GB, and over 100 times the `zip_bytes` it has itself.
    pub fn question(&self, zip_bytes: u64) -> Option<String> {
        (self.size > GB && self.size > zip_bytes.saturating_mul(100)).then(|| {
            format!(
                "This {} zip holds {}. Extract it anyway?",
                size_words(zip_bytes),
                size_words(self.size)
            )
        })
    }

    fn name(&self, node: u32) -> &str {
        name_in(&self.names, &self.nodes[node as usize])
    }

    /// `node` and the folders it is in, the innermost first, without the one
    /// that becomes the new folder.
    fn up(&self, node: u32) -> impl Iterator<Item = u32> {
        up(&self.nodes, node, self.root)
    }

    fn path(&self, node: u32) -> String {
        path_of(&self.nodes, &self.names, node, self.root)
    }
}

/// [`Plan::fits`], for anything that needs `needed` bytes.
fn fits(needed: u64, free: Option<u64>, own_disk: bool) -> Result<(), ZipError> {
    // A sum too large to count fits nowhere.
    if needed == u64::MAX {
        let free = free.unwrap_or(0);
        return Err(ZipError::NoRoom { needed, free });
    }
    let Some(free) = free else {
        return Ok(());
    };
    match free.checked_sub(needed) {
        None => Err(ZipError::NoRoom { needed, free }),
        Some(left) if left < keep_free(needed, own_disk) => Err(ZipError::TooTight { needed }),
        Some(_) => Ok(()),
    }
}

fn keep_free(needed: u64, own_disk: bool) -> u64 {
    if own_disk && needed > SMALL_JOB {
        KEEP_FREE
    } else {
        0
    }
}

fn name_in<'a>(names: &'a str, node: &Node) -> &'a str {
    let start = node.start as usize;
    &names[start..start + usize::from(node.len)]
}

/// `node` and the folders it is in, the innermost first, as far as `root`.
fn up(nodes: &[Node], node: u32, root: u32) -> impl Iterator<Item = u32> {
    std::iter::successors(Some(node), move |n| {
        nodes.get(*n as usize).map(|n| n.parent)
    })
    .take_while(move |n| *n != NONE && *n != root)
}

/// The path of `node` below `root`.
fn path_of(nodes: &[Node], names: &str, node: u32, root: u32) -> String {
    let mut parts: Vec<&str> = up(nodes, node, root)
        .map(|n| name_in(names, &nodes[n as usize]))
        .collect();
    parts.reverse();
    parts.join("/")
}

/// The plan while the list is read. Folders are found by a hash with a key
/// of its own, so no zip can make them all meet.
#[derive(Debug, Default)]
struct Tree {
    nodes: Vec<Node>,
    names: String,
    /// The first folder with a hash; `Node::next` leads to the others.
    heads: HashMap<u64, u32>,
    hasher: RandomState,
    files: u32,
    size: u64,
    needed: u64,
}

impl Tree {
    fn push(&mut self, parent: u32, name: &str, next: u32, what: What) -> Result<u32, ZipError> {
        if self.nodes.len() >= MAX_ENTRIES {
            return Err(ZipError::TooMany);
        }
        let start = self.names.len() as u32;
        self.names.push_str(name);
        self.nodes.push(Node {
            parent,
            start,
            len: name.len() as u16,
            mode: 0,
            next,
            when: When::Never,
            what,
        });
        Ok(self.nodes.len() as u32 - 1)
    }

    /// The folder `name` in `parent`, made when it is new.
    fn folder(&mut self, parent: u32, name: &str) -> Result<u32, ZipError> {
        let hash = self.hasher.hash_one((parent, name));
        let first = self.heads.get(&hash).copied().unwrap_or(NONE);
        let mut at = first;
        while at != NONE {
            let node = &self.nodes[at as usize];
            if node.parent == parent && name_in(&self.names, node) == name {
                return Ok(at);
            }
            at = node.next;
        }
        let new = self.push(parent, name, first, What::Folder { at: 0 })?;
        self.heads.insert(hash, new);
        self.needed = self.needed.saturating_add(BLOCK);
        Ok(new)
    }

    fn add(&mut self, parts: &[String], what: What, mode: u16, when: When) -> Result<(), ZipError> {
        let Some((last, folders)) = parts.split_last() else {
            return Ok(());
        };
        let mut parent = NONE;
        for name in folders {
            parent = self.folder(parent, name)?;
        }
        let node = match what {
            What::Folder { .. } => self.folder(parent, last)?,
            What::File(file) => {
                self.files += 1;
                self.size = self.size.saturating_add(file.size);
                let blocks = file.size.div_ceil(BLOCK).saturating_mul(BLOCK);
                self.needed = self.needed.saturating_add(blocks);
                self.push(parent, last, NONE, what)?
            }
        };
        let node = &mut self.nodes[node as usize];
        node.mode = mode;
        node.when = when;
        Ok(())
    }

    /// The one folder at the top, when there is nothing beside it and its
    /// name is not one that hides it.
    fn only_folder(&self) -> u32 {
        let mut top = (0..).zip(&self.nodes).filter(|(_, n)| n.parent == NONE);
        match (top.next(), top.next()) {
            (Some((i, n)), None)
                if matches!(n.what, What::Folder { .. })
                    && !name_in(&self.names, n).starts_with('.') =>
            {
                i
            }
            _ => NONE,
        }
    }
}

// ------------------------------------------------------------ reading the list

const END_SIGN: [u8; 4] = *b"PK\x05\x06";
const END_LEN: usize = 22;
const BIG_END_SIGN: [u8; 4] = *b"PK\x06\x06";
const BIG_END_LEN: u64 = 56;
const BIG_PLACE_SIGN: [u8; 4] = *b"PK\x06\x07";
const BIG_PLACE_LEN: u64 = 20;
const ENTRY_SIGN: [u8; 4] = *b"PK\x01\x02";
const ENTRY_LEN: usize = 46;
const HEAD_LEN: u64 = 30;

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from(u16_at(b, at)) | u32::from(u16_at(b, at + 2)) << 16
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

fn read_at<R: Read + Seek>(zip: &mut R, at: u64, buf: &mut [u8]) -> Result<(), ZipError> {
    zip.seek(SeekFrom::Start(at)).map_err(ZipError::reading)?;
    zip.read_exact(buf).map_err(ZipError::reading)
}

/// What [`Asking`] gives when it is told to stop.
#[derive(Debug)]
struct Stop;

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stopped")
    }
}

impl std::error::Error for Stop {}

/// Asks before every piece it reads whether to go on, whatever comes of the
/// piece: a zip can hold a lot and give nothing out.
struct Asking<R, F> {
    from: R,
    go_on: F,
}

impl<R: Read, F: FnMut() -> bool> Read for Asking<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !(self.go_on)() {
            return Err(io::Error::other(Stop));
        }
        self.from.read(buf)
    }
}

/// Where the list is.
struct List {
    start: u64,
    len: u64,
    entries: u64,
    /// How many bytes stand in front of the zip itself (a program that
    /// unpacks itself): every place in the list is this much further on.
    shift: u64,
}

/// Finds the list from the end record, which is looked for only where it can
/// be: in the last 64 KB, before a comment.
fn find_list<R: Read + Seek>(zip: &mut R) -> Result<List, ZipError> {
    let len = zip.seek(SeekFrom::End(0)).map_err(ZipError::reading)?;
    let tail_len = len.min(END_LEN as u64 + u64::from(u16::MAX));
    let mut tail = vec![0u8; tail_len as usize];
    read_at(zip, len - tail_len, &mut tail)?;
    // The record whose comment ends where the file does, else the last one
    // with something after it.
    let mut found = None;
    for at in (0..(tail.len() + 1).saturating_sub(END_LEN)).rev() {
        if tail[at..at + 4] != END_SIGN {
            continue;
        }
        let comment = usize::from(u16_at(&tail, at + 20));
        match (at + END_LEN + comment).cmp(&tail.len()) {
            Ordering::Equal => {
                found = Some(at);
                break;
            }
            Ordering::Less => found = found.or(Some(at)),
            Ordering::Greater => {}
        }
    }
    let at = found.ok_or(ZipError::Damaged)?;
    let end = &tail[at..at + END_LEN];
    let mut list_end = len - tail_len + at as u64;
    let mut disks = (u32::from(u16_at(end, 4)), u32::from(u16_at(end, 6)));
    let mut entries = u64::from(u16_at(end, 10));
    let mut size = u64::from(u32_at(end, 12));
    let mut start = u64::from(u32_at(end, 16));
    if let Some((big_at, big)) = big_end(zip, list_end)? {
        // Only where the small numbers are full.
        if disks == (0xFFFF, 0xFFFF) {
            disks = (u32_at(&big, 16), u32_at(&big, 20));
        }
        if entries == 0xFFFF {
            entries = u64_at(&big, 32);
        }
        if size == u64::from(u32::MAX) {
            size = u64_at(&big, 40);
        }
        if start == u64::from(u32::MAX) {
            start = u64_at(&big, 48);
        }
        list_end = big_at;
    }
    if disks != (0, 0) {
        return Err(ZipError::Packing);
    }
    let mut shift = 0;
    let fits = start.checked_add(size).is_some_and(|e| e <= list_end);
    if !fits || !is_list(zip, start, size)? {
        let place = list_end.checked_sub(size).ok_or(ZipError::Damaged)?;
        shift = place.checked_sub(start).ok_or(ZipError::Damaged)?;
        if !is_list(zip, place, size)? {
            return Err(ZipError::Damaged);
        }
        start = place;
    }
    if size > MAX_LIST_BYTES {
        return Err(ZipError::TooMany);
    }
    Ok(List {
        start,
        len: size,
        entries,
        shift,
    })
}

fn is_list<R: Read + Seek>(zip: &mut R, at: u64, len: u64) -> Result<bool, ZipError> {
    if len < ENTRY_LEN as u64 {
        return Ok(len == 0);
    }
    let mut sign = [0u8; 4];
    read_at(zip, at, &mut sign)?;
    Ok(sign == ENTRY_SIGN)
}

/// The larger end record that stands before the small one at `end` in zips
/// over 4 GB or 65,535 entries, and where it is.
fn big_end<R: Read + Seek>(
    zip: &mut R,
    end: u64,
) -> Result<Option<(u64, [u8; BIG_END_LEN as usize])>, ZipError> {
    let Some(place_at) = end.checked_sub(BIG_PLACE_LEN) else {
        return Ok(None);
    };
    let mut place = [0u8; BIG_PLACE_LEN as usize];
    read_at(zip, place_at, &mut place)?;
    if place[..4] != BIG_PLACE_SIGN {
        return Ok(None);
    }
    // Where it says, or right before when something stands in front of the zip.
    let says = u64_at(&place, 8);
    for at in [Some(says), place_at.checked_sub(BIG_END_LEN)]
        .into_iter()
        .flatten()
    {
        if at.checked_add(BIG_END_LEN).is_some_and(|e| e <= place_at) {
            let mut big = [0u8; BIG_END_LEN as usize];
            read_at(zip, at, &mut big)?;
            if big[..4] == BIG_END_SIGN {
                return Ok(Some((at, big)));
            }
        }
    }
    Err(ZipError::Damaged)
}

/// The extra fields of an entry: an id and some bytes each.
fn fields(mut rest: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let (head, after) = rest.split_at_checked(4)?;
        let (body, after) = after.split_at_checked(usize::from(u16_at(head, 2)))?;
        rest = after;
        Some((u16_at(head, 0), body))
    })
}

/// The name of an entry as text.
fn decode(raw: &[u8], flags: u16, extra: &[u8]) -> String {
    if flags & (1 << 11) != 0 {
        return String::from_utf8_lossy(raw).into_owned();
    }
    // A second name in UTF-8, which names the first by its checksum. That is
    // counted once: there is room for thousands of such fields.
    let mut sum = None;
    let second = fields(extra).find_map(|(id, body)| {
        let (head, name) = body.split_at_checked(5)?;
        let this = id == 0x7075
            && head[0] == 1
            && u32_at(head, 1) == *sum.get_or_insert_with(|| crc32fast::hash(raw));
        this.then(|| std::str::from_utf8(name).ok()).flatten()
    });
    match second.or_else(|| std::str::from_utf8(raw).ok()) {
        Some(name) => name.to_owned(),
        None => old_text(raw),
    }
}

/// The folders and the name a path leads to. Whatever it looks like, what
/// comes back lies below the new folder.
fn parts(path: &str) -> Result<Vec<String>, ZipError> {
    let mut out = Vec::new();
    for (i, part) in path.split(['/', '\\']).enumerate() {
        if part == ".." {
            return Err(ZipError::Climbs);
        }
        let drive = i == 0 && matches!(part.as_bytes(), [l, b':'] if l.is_ascii_alphabetic());
        if !(part.is_empty() || part == "." || drive) {
            out.push(clean(part));
        }
    }
    Ok(out)
}

/// When the entry was changed: the fields that say it exactly first, then the
/// DOS date every entry has.
fn changed(extra: &[u8], dos: u32) -> When {
    let mut best = None;
    for (id, b) in fields(extra) {
        let found = match id {
            0x5455 if b.len() >= 5 && b[0] & 1 != 0 => Some((0, i64::from(u32_at(b, 1) as i32))),
            0x000A if b.len() >= 16 && u16_at(b, 4) == 1 => {
                // Tenths of a millionth of a second since 1601.
                let t = u64_at(b, 8);
                (t != 0).then_some((1, (t / 10_000_000) as i64 - 11_644_473_600))
            }
            0x5855 if b.len() >= 8 => Some((2, i64::from(u32_at(b, 4) as i32))),
            _ => None,
        };
        if let Some(f) = found
            && best.is_none_or(|b: (u8, i64)| f.0 < b.0)
        {
            best = Some(f);
        }
    }
    match best {
        Some((_, t)) => When::Unix(t),
        None if dos == 0 => When::Never,
        None => When::Local(dos),
    }
}

/// Reads the list of a zip, and nothing else of it. `stem` is its name
/// without `.zip` ([`stem`]), which the new folder gets. `go_on` is asked
/// before every piece of the list; false stops the look.
pub fn look<R: Read + Seek>(
    zip: &mut R,
    stem: &str,
    go_on: &dyn Fn() -> bool,
) -> Result<Plan, ZipError> {
    let list = find_list(zip)?;
    zip.seek(SeekFrom::Start(list.start))
        .map_err(ZipError::reading)?;
    let from = zip.take(list.len);
    let mut from = BufReader::with_capacity(LIST_BUFFER, Asking { from, go_on });
    let mut left = list.len;
    let mut seen = 0u64;
    // What the entries say they take up in front of the list.
    let mut taken = 0u64;
    let mut tree = Tree::default();
    let (mut links, mut special) = (0u32, 0u32);
    let mut head = [0u8; ENTRY_LEN];
    let mut rest = Vec::new();
    while left > 0 {
        seen += 1;
        from.read_exact(&mut head).map_err(ZipError::reading)?;
        if head[..4] != ENTRY_SIGN {
            return Err(ZipError::Damaged);
        }
        let lens = [28, 30, 32].map(|at| usize::from(u16_at(&head, at)));
        rest.resize(lens.iter().sum(), 0);
        from.read_exact(&mut rest).map_err(ZipError::reading)?;
        left = left
            .checked_sub((ENTRY_LEN + rest.len()) as u64)
            .ok_or(ZipError::Damaged)?;
        let (raw, extra) = rest.split_at(lens[0]);
        let extra = &extra[..lens[1]];

        let flags = u16_at(&head, 8);
        let name = decode(raw, flags, extra);
        // Refused as a whole, also for something that would be left out.
        let mut parts = parts(&name)?;

        let attributes = u32_at(&head, 38);
        let mode = (attributes >> 16) as u16;
        let mut packed = u64::from(u32_at(&head, 20));
        let mut size = u64::from(u32_at(&head, 24));
        let mut at = u64::from(u32_at(&head, 42));
        if let Some((_, mut big)) = fields(extra).find(|(id, _)| *id == 1) {
            for small in [&mut size, &mut packed, &mut at] {
                if *small == u64::from(u32::MAX)
                    && let Some((n, after)) = big.split_at_checked(8)
                {
                    *small = u64_at(n, 0);
                    big = after;
                }
            }
        }
        // Every entry has bytes of its own. If many could share them, a small
        // zip would keep a computer busy for hours.
        taken = taken.saturating_add(HEAD_LEN).saturating_add(packed);
        if taken > list.start {
            return Err(ZipError::Damaged);
        }
        let folder = match mode & 0o170000 {
            0o120000 => {
                links += 1;
                continue;
            }
            0o020000 | 0o060000 | 0o010000 | 0o140000 => {
                special += 1;
                continue;
            }
            0o040000 => true,
            0 if attributes & 0x10 != 0 && size == 0 => true,
            _ => name.ends_with(['/', '\\']),
        };
        // What a Mac writes beside the files, for itself.
        if parts.first().is_some_and(|p| p == "__MACOSX")
            || !folder && parts.last().is_some_and(|p| p == ".DS_Store")
        {
            continue;
        }
        if parts.is_empty() {
            if folder {
                continue;
            }
            parts.push("_".to_owned());
        }
        if parts.len() - usize::from(!folder) > MAX_DEPTH
            || parts.iter().map(|p| p.len() + 1).sum::<usize>() > MAX_PATH_BYTES
        {
            return Err(ZipError::TooDeep);
        }
        let what = if folder {
            What::Folder { at: 0 }
        } else {
            let method = u16_at(&head, 10);
            if flags & (1 | 1 << 6 | 1 << 13) != 0 || method == 99 {
                return Err(ZipError::Password);
            }
            let method = match method {
                0 => Method::Stored,
                8 => Method::Deflate,
                9 => Method::Deflate64,
                _ => return Err(ZipError::Packing),
            };
            let at = at.checked_add(list.shift).ok_or(ZipError::Damaged)?;
            let end = at.checked_add(HEAD_LEN).and_then(|e| e.checked_add(packed));
            if end.is_none_or(|e| e > list.start) || method == Method::Stored && packed != size {
                return Err(ZipError::Damaged);
            }
            What::File(Packed {
                at,
                packed,
                size,
                crc: u32_at(&head, 16),
                method,
            })
        };
        tree.add(&parts, what, mode, changed(extra, u32_at(&head, 12)))?;
    }
    // Old programs count the entries in 16 bits and start again at 65,536.
    if seen % 65_536 != list.entries % 65_536 {
        return Err(ZipError::Damaged);
    }
    if tree.nodes.is_empty() {
        return Err(ZipError::Nothing { links, special });
    }
    let root = tree.only_folder();
    let name = match root {
        NONE => folder_name(stem),
        _ => shorten(
            name_in(&tree.names, &tree.nodes[root as usize]),
            FOLDER_NAME_BYTES,
        ),
    };
    Ok(Plan {
        folders: tree.nodes.len() as u32 - tree.files - u32::from(root != NONE),
        files: tree.files,
        size: tree.size,
        needed: tree.needed,
        nodes: tree.nodes,
        names: tree.names,
        root,
        name,
        links,
        special,
        list: list.start,
    })
}

// -------------------------------------------------------------- taking it out

/// What differs between disks and computers. Files gives the real one; tests
/// give ones that are full, or refuse names.
pub trait Disk {
    /// The bytes that are free where `at` is; none when the disk doesn't say.
    fn free(&self, at: &Path) -> Option<u64>;

    /// Gives `from` the name `to` and never replaces anything:
    /// `AlreadyExists` when there is something.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;

    /// Seconds since 1970 for a date with no time zone, which is the
    /// computer's own; none for a day that isn't there.
    fn local_time(&self, t: LocalTime) -> Option<i64>;

    /// The other way round: what this computer's clock showed at `unix`
    /// seconds since 1970; none when that can't be said.
    fn clock(&self, unix: i64) -> Option<LocalTime>;

    /// A new file, never one that is there. This plain way follows a link in
    /// the place of a folder before the name, as do the ones below; the one
    /// that Files gives follows none.
    fn make_file(&self, at: &Path, mode: u32) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(at)
    }

    /// A new folder, never one that is there.
    fn make_folder(&self, at: &Path, mode: u32) -> io::Result<()> {
        DirBuilder::new().mode(mode).create(at)
    }

    /// Gives the folder `at` its date.
    fn date_folder(&self, at: &Path, when: SystemTime) -> io::Result<()> {
        File::open(at)?.set_times(FileTimes::new().set_modified(when))
    }

    /// Takes away the folder `at`, which isn't whole, and all that is in it.
    /// On a stick that was pulled out this can't be done now; Files has a list
    /// of such things.
    fn remove_folder(&self, at: &Path) {
        let _ = fs::remove_dir_all(at);
    }

    /// The same for the file `at`.
    fn remove_file(&self, at: &Path) {
        let _ = fs::remove_file(at);
    }
}

/// A date and time as DOS wrote them, on the clock of some place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl LocalTime {
    fn of(dos: u32) -> LocalTime {
        let bits = |from: u32, count: u32| (dos >> from & ((1 << count) - 1)) as u8;
        LocalTime {
            year: 1980 + u16::from(bits(25, 7)),
            month: bits(21, 4),
            day: bits(16, 5),
            hour: bits(11, 5),
            minute: bits(5, 6),
            second: bits(0, 5) * 2,
        }
    }

    /// As DOS wrote it: two seconds at a time, and nothing before 1980.
    fn dos(self) -> u32 {
        let Some(year) = self.year.checked_sub(1980) else {
            return FIRST_DAY;
        };
        u32::from(year.min(127)) << 25
            | u32::from(self.month) << 21
            | u32::from(self.day) << 16
            | u32::from(self.hour) << 11
            | u32::from(self.minute) << 5
            | (u32::from(self.second) / 2)
    }
}

/// 1 January 1980, where DOS begins.
const FIRST_DAY: u32 = 1 << 21 | 1 << 16;

/// How far a job is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// Files that are whole.
    pub files: u32,
    /// Bytes of files taken out or put in, also of the file it is at.
    pub bytes: u64,
}

/// What a file or folder may do: what the zip says, but never to run as
/// someone else, and the person can always read and change it. The system
/// takes away what the person's own settings do.
fn rights(mode: u16, plain: u32, always: u32) -> u32 {
    match mode {
        0 => plain,
        _ => u32::from(mode) & 0o777 | always,
    }
}

fn folder_rights(mode: u16) -> u32 {
    rights(mode, 0o777, 0o700)
}

/// Writes everything in `plan` into the new folder `part`, which must not be
/// there yet. `tick` hears how far it is before and after every piece and says
/// whether to go on. On any error, and when `tick` says stop, `part` is removed
/// again.
pub fn extract<R: Read + Seek>(
    zip: &mut R,
    plan: &Plan,
    part: &Path,
    own_disk: bool,
    disk: &dyn Disk,
    tick: &mut dyn FnMut(Progress) -> bool,
) -> Result<(), ZipError> {
    let mode = match plan.root {
        NONE => 0,
        root => plan.nodes[root as usize].mode,
    };
    disk.make_folder(part, folder_rights(mode))
        .map_err(ZipError::Io)?;
    let done = Job {
        zip,
        plan,
        part,
        disk,
        names: Names::default(),
        renamed: HashMap::new(),
        buffer: vec![0; FILE_BUFFER],
        watch: Watch {
            part,
            rest: plan.size,
            // Half of what is kept free is for what the disk needs for itself.
            keep: keep_free(plan.needed, own_disk) / 2,
            disk,
            tick,
            done: Progress::default(),
            room_seen: Progress::default(),
        },
    }
    .run();
    if done.is_err() {
        disk.remove_folder(part);
    }
    done
}

/// Gives what is whole in `part`, a folder or a file, its name, or that name
/// with a number when it is taken or `taken` says so. Where it is now.
/// `go_on` is asked before every name it tries; false stops it
/// (`Interrupted`).
pub fn finish(
    part: &Path,
    name: &str,
    folder: bool,
    disk: &dyn Disk,
    taken: &dyn Fn(&str) -> bool,
    go_on: &dyn Fn() -> bool,
) -> io::Result<PathBuf> {
    let beside = part.parent().ok_or(io::ErrorKind::NotFound)?;
    let (to, _) = Names::default().find(NONE, name, folder, &mut |name| {
        if !go_on() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if taken(name) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let to = beside.join(name);
        disk.rename(part, &to)?;
        Ok(to)
    })?;
    Ok(to)
}

/// The name of a job's folder or file until it is whole: hidden, taken by
/// every disk, and never one a person has (`id` is random).
pub fn part_name(name: &str, id: &str) -> String {
    format!(".{}.{id}{PART}", plain_name(name))
}

/// How the name of everything that isn't whole yet ends.
pub const PART: &str = ".pikko-part";

/// Says how far the job is, and hears when it has to stop: the person said
/// so, or the room is gone.
struct Watch<'a> {
    part: &'a Path,
    /// The bytes that are still to be written, as far as that is known.
    rest: u64,
    /// What has to stay free besides.
    keep: u64,
    disk: &'a dyn Disk,
    tick: &'a mut dyn FnMut(Progress) -> bool,
    done: Progress,
    /// How far it was when the room was last looked at.
    room_seen: Progress,
}

impl Watch<'_> {
    fn go_on(&mut self) -> bool {
        (self.tick)(self.done)
    }

    fn add(&mut self, files: u32, bytes: u64) -> Result<(), ZipError> {
        self.done.files += files;
        self.done.bytes += bytes;
        if !self.go_on() {
            return Err(ZipError::Stopped);
        }
        // The room is looked at again now and then: other programs use it too.
        let (now, seen) = (self.done, self.room_seen);
        if now.bytes - seen.bytes < ROOM_BYTES && now.files - seen.files < ROOM_FILES {
            return Ok(());
        }
        self.room()
    }

    /// Fails when what is still to be written, with what has to stay free
    /// besides, is more than is free.
    fn room(&mut self) -> Result<(), ZipError> {
        self.room_seen = self.done;
        let least = self.rest.saturating_add(self.keep);
        match self.disk.free(self.part) {
            Some(free) if free < least => Err(ZipError::Io(io::ErrorKind::StorageFull.into())),
            _ => Ok(()),
        }
    }
}

struct Job<'a, R> {
    zip: &'a mut R,
    plan: &'a Plan,
    part: &'a Path,
    disk: &'a dyn Disk,
    names: Names,
    /// Folders that got another name than the zip's.
    renamed: HashMap<u32, String>,
    buffer: Vec<u8>,
    watch: Watch<'a>,
}

impl<R: Read + Seek> Job<'_, R> {
    fn run(&mut self) -> Result<(), ZipError> {
        let plan = self.plan;
        let mut place = (NONE, self.part.to_path_buf());
        for (i, node) in (0u32..).zip(&plan.nodes) {
            if i == plan.root {
                continue;
            }
            if node.parent != place.0 {
                place = (node.parent, self.folder(node.parent));
            }
            match node.what {
                What::Folder { .. } => {
                    let mode = folder_rights(node.mode);
                    let (disk, at) = (self.disk, &place.1);
                    let wanted = plan.name(i);
                    let ((), name) = self
                        .names
                        .find(node.parent, wanted, true, &mut |name| {
                            disk.make_folder(&at.join(name), mode)
                        })
                        .map_err(ZipError::Io)?;
                    if name != wanted {
                        self.renamed.insert(i, name);
                    }
                    self.watch.add(0, 0)?;
                }
                What::File(file) => self.file(i, &place.1, file)?,
            }
        }
        // Dates last: writing into a folder changes its own.
        for (i, node) in plan.nodes.iter().enumerate().rev() {
            if matches!(node.what, What::Folder { .. })
                && let Some(when) = self.moment(node.when)
            {
                let _ = self.disk.date_folder(&self.folder(i as u32), when);
            }
        }
        Ok(())
    }

    /// Where the folder `node` is.
    fn folder(&self, node: u32) -> PathBuf {
        let names: Vec<&str> = self
            .plan
            .up(node)
            .map(|n| match self.renamed.get(&n) {
                Some(name) => name.as_str(),
                None => self.plan.name(n),
            })
            .collect();
        let mut path = self.part.to_path_buf();
        path.extend(names.iter().rev());
        path
    }

    fn moment(&self, when: When) -> Option<SystemTime> {
        let t = match when {
            When::Never => return None,
            When::Unix(t) => t,
            When::Local(dos) => self.disk.local_time(LocalTime::of(dos))?,
        };
        let d = Duration::from_secs(t.unsigned_abs());
        if t < 0 {
            SystemTime::UNIX_EPOCH.checked_sub(d)
        } else {
            SystemTime::UNIX_EPOCH.checked_add(d)
        }
    }

    fn file(&mut self, node: u32, folder: &Path, file: Packed) -> Result<(), ZipError> {
        // What stands before the bytes matters only for how long it is.
        let mut head = [0u8; HEAD_LEN as usize];
        read_at(self.zip, file.at, &mut head)?;
        let extra = u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28));
        let start = file.at + HEAD_LEN + extra;
        if head[..4] != *b"PK\x03\x04" || start + file.packed > self.plan.list {
            return Err(ZipError::Damaged);
        }
        self.zip
            .seek(SeekFrom::Start(start))
            .map_err(ZipError::reading)?;

        let (disk, plan) = (self.disk, self.plan);
        let of = &plan.nodes[node as usize];
        let mode = rights(of.mode, 0o666, 0o600);
        let (mut out, _) = self
            .names
            .find(of.parent, plan.name(node), false, &mut |name| {
                disk.make_file(&folder.join(name), mode)
            })
            .map_err(ZipError::Io)?;

        let watch = RefCell::new(&mut self.watch);
        let packed = Asking {
            from: self.zip.by_ref().take(file.packed),
            go_on: || watch.borrow_mut().go_on(),
        };
        let packed = BufReader::with_capacity(LIST_BUFFER, packed);
        let mut from: Box<dyn Read + '_> = match file.method {
            Method::Stored => Box::new(packed),
            Method::Deflate => Box::new(flate2::bufread::DeflateDecoder::new(packed)),
            Method::Deflate64 => Box::new(deflate64::Deflate64Decoder::with_buffer(packed)),
        };
        let mut crc = crc32fast::Hasher::new();
        let mut left = file.size;
        loop {
            let n = match from.read(&mut self.buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(ZipError::reading(e)),
            };
            // More than it said: nothing of that is written.
            left = left.checked_sub(n as u64).ok_or(ZipError::Damaged)?;
            let bytes = &self.buffer[..n];
            crc.update(bytes);
            out.write_all(bytes).map_err(ZipError::Io)?;
            let mut watch = watch.borrow_mut();
            watch.rest = watch.rest.saturating_sub(n as u64);
            watch.add(0, n as u64)?;
        }
        drop(from);
        if left != 0 || crc.finalize() != file.crc {
            return Err(ZipError::Damaged);
        }
        if let Some(when) = self.moment(of.when) {
            let _ = out.set_times(FileTimes::new().set_modified(when));
        }
        self.watch.add(1, 0)
    }
}
