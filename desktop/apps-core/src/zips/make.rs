//! Making a zip of files and folders.
//!
//! [`gather`] looks at everything first, so a new zip is never put in
//! itself, and [`compress`] then reads one file after the other. The zip is
//! written by the code here: the list kept for it is the one a zip is read
//! with, and its size is known. (The `zip` library keeps every path three
//! times, more than the 50 MB a job may use.) Nothing is made that
//! [`extract`] would refuse to take out again.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{Metadata, Permissions};
use std::io::BufWriter;
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::*;

/// The largest number that still fits in the 32 bits of a small zip.
const FULL: u64 = u32::MAX as u64;
/// The sizes of a file stand before its bytes, in a room that is chosen
/// before anyone knows how long it is once squeezed, which can be a little
/// longer. So the larger room is taken well below 4 GB.
const BIG_FILE: u64 = 4_000_000_000;
/// The most that stands behind a name: its date, and three large numbers.
const MOST_EXTRA: usize = 9 + 28;
/// Version 4.5 of the format, on Unix.
const MADE_BY: u16 = 3 << 8 | 45;
const HEAD_SIGN: [u8; 4] = *b"PK\x03\x04";
/// A path longer than this is said without its folders.
const MAX_SAID: usize = 80;
/// The names kept while a zip is made: as they are in it and, where that
/// differs, as they are on the disk. With the most files there can be, this
/// keeps a job under its 50 MB.
const MAX_NAME_BYTES: usize = 32_000_000;

/// Where the files of a new zip come from. Another program can put a link in
/// the place of a folder or a file at any moment, so the one Files gives
/// never follows any: a private file from somewhere else would be in a zip
/// that is sent to someone.
pub trait Origin {
    /// What is at `at` itself, also when that is a link.
    fn facts(&self, at: &Path) -> io::Result<Metadata>;

    /// Everything in the folder `at`, in whatever order, as long as `each`
    /// says to go on.
    fn list(&self, at: &Path, each: &mut dyn FnMut(OsString, Metadata) -> bool) -> io::Result<()>;

    /// Opens the file `at` to read it, and doesn't wait for a pipe.
    fn open(&self, at: &Path) -> io::Result<File>;
}

/// Whether the bytes of a file called `name` are squeezed already: doing it
/// again takes long and gains nothing.
fn squeezed(name: &str) -> bool {
    const ENDINGS: &str = " jpg jpeg png gif webp heic heif avif jxl \
                           mp4 m4v mov mkv webm avi mpg mpeg 3gp \
                           mp3 m4a aac ogg oga opus flac wma \
                           zip gz tgz bz2 xz zst 7z rar jar apk \
                           docx xlsx pptx odt ods odp epub woff woff2 ";
    let ending = Path::new(name).extension().and_then(OsStr::to_str);
    ending.is_some_and(|e| ENDINGS.contains(&format!(" {} ", e.to_ascii_lowercase())))
}

/// What something is called in a zip: as on the disk, but for what would be
/// another name or place to the programs that open it.
fn in_zip(name: &OsStr) -> String {
    let name = clean(&name.to_string_lossy().replace('\\', "_"));
    match name.as_bytes() {
        // Not a drive of Windows.
        [l, b':'] if l.is_ascii_alphabetic() => name.replace(':', "_"),
        _ => name,
    }
}

/// What a zip of `items` is called, before any number: after the only one,
/// which can be a `folder`, or `Archive.zip`.
pub fn zip_name(items: &[PathBuf], folder: bool) -> String {
    let name = match items {
        [one] => {
            let name = one.file_name().unwrap_or_default().to_string_lossy();
            match split_ext(&name) {
                // `Dr. Rao` has no ending, and a folder never has one.
                (start, ending)
                    if !folder && ending.len() <= MAX_ENDING && !ending.contains(' ') =>
                {
                    folder_name(start)
                }
                _ => folder_name(&name),
            }
        }
        _ => folder_name(""),
    };
    format!("{name}.zip")
}

/// What goes into a zip: made by [`gather`], which has looked at all of it.
#[derive(Debug, Default)]
pub struct Load {
    tree: Tree,
    /// What things are called on the disk where that isn't their name in the
    /// zip, and the whole paths of what was chosen, one after the other.
    disk_names: Vec<u8>,
    /// Whose those are: `Node::start`, which only grows, and where the name
    /// is in `disk_names`.
    on_disk: Vec<(u32, u32, u32)>,
    /// What waits for its name in the zip until all of its folder is seen.
    waiting: Waiting,
    /// The bytes of the files that are put in as they are.
    stored: u64,
    /// What the list takes at most.
    list: u64,
    links: u32,
    special: u32,
    /// What others may not do with something that goes in, and so with the
    /// zip: see [`shut`].
    shut: u32,
}

/// What is kept of a file or folder until it is in the zip.
#[derive(Debug, Clone, Copy)]
struct Facts {
    folder: bool,
    len: u64,
    mode: u32,
    mtime: i64,
}

impl Facts {
    fn of(of: &Metadata) -> Facts {
        Facts {
            folder: of.is_dir(),
            len: of.len(),
            mode: of.mode(),
            mtime: of.mtime(),
        }
    }
}

/// Something whose name has to change in the zip, until all of its folder is
/// seen: where its name on the disk is in `Load::disk_names`, and the facts.
struct Odd {
    name: Range<u32>,
    of: Facts,
}

impl Odd {
    fn name<'a>(&self, all: &'a [u8]) -> &'a [u8] {
        &all[self.name.start as usize..self.name.end as usize]
    }
}

/// What the things that wait will take in the list and in names: it counts
/// toward the limits at once.
#[derive(Debug, Default)]
struct Waiting {
    things: usize,
    list: u64,
    names: usize,
}

/// What others may not do with a zip that `of` goes in: read or change it,
/// for the group and for everyone else. A folder they can't look into or
/// open keeps all that is in it from them.
fn shut(of: Facts) -> u32 {
    let open = match of.folder {
        false => of.mode & 0o066,
        true => {
            let group = if of.mode & 0o050 == 0o050 { 0o060 } else { 0 };
            let others = if of.mode & 0o005 == 0o005 { 0o006 } else { 0 };
            group | others
        }
    };
    0o066 & !open
}

/// A folder in the zip, and what its own path takes.
#[derive(Clone, Copy)]
struct Inside {
    folder: u32,
    depth: usize,
    bytes: usize,
}

impl Load {
    pub fn files(&self) -> u32 {
        self.tree.files
    }

    /// All files together, before they are squeezed.
    pub fn size(&self) -> u64 {
        self.tree.size
    }

    /// `2 links were left out.`
    pub fn left_out(&self) -> Option<String> {
        left_out(self.links, self.special)
    }

    /// Whether what is known of the zip's size fits where `free` bytes are
    /// free, as in [`Plan::fits`]. How far the rest is squeezed shows only
    /// while it is written.
    pub fn fits(&self, free: Option<u64>, own_disk: bool) -> Result<(), ZipError> {
        // Every name stands before its file, and again in the list.
        let needed = self.stored.saturating_add(2 * self.list);
        fits(needed, free, own_disk)
    }

    fn node(&self, node: u32) -> &Node {
        &self.tree.nodes[node as usize]
    }

    /// What `node` is called on the disk: for what was chosen, all of its
    /// path.
    fn called(&self, node: u32) -> &Path {
        let node = self.node(node);
        match self
            .on_disk
            .binary_search_by_key(&node.start, |&(start, ..)| start)
        {
            Ok(i) => {
                let (_, from, to) = self.on_disk[i];
                let name = &self.disk_names[from as usize..to as usize];
                Path::new(OsStr::from_bytes(name))
            }
            Err(_) => Path::new(name_in(&self.tree.names, node)),
        }
    }

    /// `node` is called what is at `name` in `disk_names` on the disk.
    fn disk_name(&mut self, node: u32, name: Range<u32>) {
        let start = self.node(node).start;
        self.on_disk.push((start, name.start, name.end));
    }

    /// Where the folder `node` is.
    fn place(&self, node: u32) -> PathBuf {
        let parts: Vec<&Path> = up(&self.tree.nodes, node, NONE)
            .map(|n| self.called(n))
            .collect();
        parts.iter().rev().collect()
    }

    /// `node` as a person finds it: with the folders it is in, when that
    /// isn't too long to read.
    fn said(&self, node: u32) -> String {
        let path = path_of(&self.tree.nodes, &self.tree.names, node, NONE);
        match path.chars().nth(MAX_SAID) {
            None => path,
            Some(_) => name_in(&self.tree.names, self.node(node)).to_owned(),
        }
    }

    fn unreadable(&self, node: u32) -> ZipError {
        ZipError::Unreadable {
            name: self.said(node),
        }
    }

    fn changed(&self, node: u32) -> ZipError {
        ZipError::Changed {
            name: self.said(node),
        }
    }

    /// Whether something is left out, which is counted.
    fn leaves_out(&mut self, of: &Metadata) -> bool {
        let kind = of.file_type();
        if kind.is_dir() || kind.is_file() {
            return false;
        }
        if kind.is_symlink() {
            self.links += 1;
        } else {
            self.special += 1;
        }
        true
    }

    /// Puts one thing in, called `name` there.
    fn push(&mut self, to: Inside, name: &str, of: Facts) -> Result<u32, ZipError> {
        // The limits a zip is read with.
        let bytes = to.bytes + name.len() + 1;
        if to.depth + usize::from(of.folder) > MAX_DEPTH || bytes > MAX_PATH_BYTES {
            return Err(ZipError::TooDeep);
        }
        self.list += (ENTRY_LEN + bytes + MOST_EXTRA) as u64;
        // With what waits to be put in.
        let waiting = &self.waiting;
        let names = self.tree.names.len() + name.len() + self.disk_names.len();
        if self.list + waiting.list > MAX_LIST_BYTES
            || self.tree.nodes.len() + waiting.things >= MAX_ENTRIES
            || names + waiting.names > MAX_NAME_BYTES
        {
            return Err(ZipError::TooMany);
        }
        let what = if of.folder {
            What::Folder { at: 0 }
        } else {
            self.tree.files += 1;
            self.tree.size = self.tree.size.saturating_add(of.len);
            if squeezed(name) {
                self.stored = self.stored.saturating_add(of.len);
            }
            What::File(Packed {
                at: 0,
                packed: 0,
                size: of.len,
                crc: 0,
                method: Method::Stored,
            })
        };
        let new = self.tree.push(to.folder, name, NONE, what)?;
        self.date(new, of);
        Ok(new)
    }

    /// Keeps `called`, whose name in the zip is found once all of its folder
    /// is seen: `name`, or that with a number. What it will take counts now.
    fn wait(&mut self, to: Inside, called: &OsStr, name: &str, of: Facts) -> Result<Odd, ZipError> {
        let raw = called.as_bytes();
        let waiting = &mut self.waiting;
        waiting.things += 1;
        waiting.list += (ENTRY_LEN + to.bytes + name.len() + 1 + MOST_EXTRA) as u64;
        waiting.names += name.len();
        let names = self.tree.names.len() + waiting.names + self.disk_names.len() + raw.len();
        if self.tree.nodes.len() + waiting.things > MAX_ENTRIES
            || self.list + waiting.list > MAX_LIST_BYTES
            || names > MAX_NAME_BYTES
        {
            return Err(ZipError::TooMany);
        }
        let from = self.disk_names.len() as u32;
        self.disk_names.extend_from_slice(raw);
        let name = from..self.disk_names.len() as u32;
        Ok(Odd { name, of })
    }

    fn date(&mut self, node: u32, of: Facts) {
        self.shut |= shut(of);
        let node = &mut self.tree.nodes[node as usize];
        // Without any right to run as someone else.
        node.mode = (of.mode & 0o170_777) as u16;
        node.when = When::Unix(of.mtime);
    }

    /// Puts in everything that is in the folder `node`.
    fn folder(
        &mut self,
        node: u32,
        from: &dyn Origin,
        go_on: &dyn Fn() -> bool,
    ) -> Result<(), ZipError> {
        let mut to = Inside {
            folder: node,
            depth: 0,
            bytes: 0,
        };
        for n in up(&self.tree.nodes, node, NONE) {
            to.depth += 1;
            to.bytes += usize::from(self.node(n).len) + 1;
        }
        let place = self.place(node);
        let first = self.tree.nodes.len();
        let mut odd = Vec::new();
        let mut done = Ok(());
        let listed = from.list(&place, &mut |called, of| {
            if !go_on() {
                done = Err(ZipError::Stopped);
            } else if !self.leaves_out(&of) {
                let name = in_zip(&called);
                done = if called.to_str() == Some(name.as_str()) {
                    self.push(to, &name, Facts::of(&of)).map(|_| ())
                } else {
                    // Only its name on the disk and a few facts are kept.
                    let waits = self.wait(to, &called, &name, Facts::of(&of));
                    waits.map(|one| odd.push(one))
                };
            }
            done.is_ok()
        });
        done?;
        listed.map_err(|_| self.unreadable(node))?;
        self.waiting = Waiting::default();
        // A name that had to change must not be one that is there, and the
        // same names go to the same ones whatever order the disk has.
        let all = &self.disk_names;
        odd.sort_unstable_by(|a, b| a.name(all).cmp(b.name(all)));
        let (mut names, mut given, hasher) = (Names::default(), HashSet::new(), RandomState::new());
        for one in odd {
            let name = in_zip(OsStr::from_bytes(one.name(&self.disk_names)));
            let ((), name) = names
                .find(node, &name, one.of.folder, &mut |name| {
                    let there = from.facts(&place.join(name)).is_ok();
                    if there || !given.insert(hasher.hash_one(name)) {
                        return Err(io::ErrorKind::AlreadyExists.into());
                    }
                    Ok(())
                })
                .map_err(ZipError::Io)?;
            let new = self.push(to, &name, one.of)?;
            self.disk_name(new, one.name);
        }
        // The same folder makes the same zip, in whatever order the disk has
        // it.
        let (nodes, names) = (&mut self.tree.nodes, &self.tree.names);
        nodes[first..].sort_unstable_by(|a, b| name_in(names, a).cmp(name_in(names, b)));
        // A file that went away between the list and the look for a free name
        // leaves one name twice, which no zip may have.
        let same = |w: &[Node]| name_in(names, &w[0]) == name_in(names, &w[1]);
        if nodes[first..].windows(2).any(same) {
            return Err(self.changed(node));
        }
        Ok(())
    }
}

/// Looks at everything that goes into a zip of `items`: files, and folders
/// with all that is in them, also what is hidden. Links are left out and
/// counted. `go_on` is asked at every step; false stops it.
pub fn gather(
    items: &[PathBuf],
    from: &dyn Origin,
    go_on: &dyn Fn() -> bool,
) -> Result<Load, ZipError> {
    let mut load = Load::default();
    // Two folders can each have a `report.pdf`.
    let (mut names, mut given) = (Names::default(), HashSet::new());
    let top = Inside {
        folder: NONE,
        depth: 0,
        bytes: 0,
    };
    for item in items {
        if !go_on() {
            return Err(ZipError::Stopped);
        }
        let name = in_zip(item.file_name().unwrap_or(item.as_os_str()));
        let Ok(of) = from.facts(item) else {
            return Err(ZipError::Unreadable { name });
        };
        if load.leaves_out(&of) {
            continue;
        }
        let ((), name) = names
            .find(NONE, &name, of.is_dir(), &mut |name| {
                if given.insert(name.to_owned()) {
                    Ok(())
                } else {
                    Err(io::ErrorKind::AlreadyExists.into())
                }
            })
            .map_err(ZipError::Io)?;
        let begin = load.disk_names.len() as u32;
        load.disk_names
            .extend_from_slice(item.as_os_str().as_bytes());
        let path = begin..load.disk_names.len() as u32;
        let new = load.push(top, &name, Facts::of(&of))?;
        load.disk_name(new, path);
    }
    // What is in a folder comes after it, and is looked at in its turn.
    let mut at = 0;
    while at < load.tree.nodes.len() {
        if matches!(load.tree.nodes[at].what, What::Folder { .. }) {
            load.folder(at as u32, from, go_on)?;
        }
        at += 1;
    }
    if load.tree.nodes.is_empty() {
        return Err(ZipError::Nothing {
            links: load.links,
            special: load.special,
        });
    }
    Ok(load)
}

/// Writes a zip of everything in `load` to the new file `part`, which must
/// not be there yet. `tick` hears how far it is after every piece and says
/// whether to go on. If a file can't be read, or changes while it is read,
/// there is no zip: one with something missing would be worse. On any error,
/// and when `tick` says stop, `part` is removed again. Nobody may read or
/// change the zip who may not read or change all that is in it.
pub fn compress(
    load: Load,
    from: &dyn Origin,
    part: &Path,
    own_disk: bool,
    disk: &dyn Disk,
    tick: &mut dyn FnMut(Progress) -> bool,
) -> Result<(), ZipError> {
    let file = disk
        .make_file(part, 0o666 & !load.shut)
        .map_err(ZipError::Io)?;
    let done = Packer {
        watch: Watch {
            part,
            // The list comes last, and is never squeezed.
            rest: load.stored.saturating_add(load.list),
            keep: 0,
            disk,
            tick,
            done: Progress::default(),
            room_seen: Progress::default(),
        },
        load,
        from,
        own_disk,
        disk,
        out: Out {
            file: BufWriter::with_capacity(FILE_BUFFER, file),
            at: 0,
            deflate: DeflateEncoder::new(Vec::new(), Compression::default()),
        },
        buffer: vec![0; FILE_BUFFER],
    }
    .run();
    if done.is_err() {
        disk.remove_file(part);
    }
    done
}

/// The zip as it is written.
struct Out {
    file: BufWriter<File>,
    /// How long it is so far.
    at: u64,
    deflate: DeflateEncoder<Vec<u8>>,
}

impl Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(())
    }

    /// Writes `bytes` squeezed.
    fn squeeze(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.deflate.write_all(bytes)?;
        let ready = self.deflate.get_mut();
        self.file.write_all(ready)?;
        self.at += ready.len() as u64;
        ready.clear();
        Ok(())
    }

    /// Writes what is left of a file that was squeezed.
    fn end_squeeze(&mut self) -> io::Result<()> {
        let rest = self.deflate.reset(Vec::new())?;
        self.write(&rest)
    }

    /// Writes over what stands at `at`.
    fn again(&mut self, at: u64, bytes: &[u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(at))?;
        self.file.write_all(bytes)?;
        self.file.seek(SeekFrom::Start(self.at))?;
        Ok(())
    }
}

struct Packer<'a> {
    load: Load,
    from: &'a dyn Origin,
    own_disk: bool,
    disk: &'a dyn Disk,
    out: Out,
    buffer: Vec<u8>,
    watch: Watch<'a>,
}

impl Packer<'_> {
    fn run(mut self) -> Result<(), ZipError> {
        let count = self.load.tree.nodes.len() as u32;
        let mut place = (NONE, PathBuf::new());
        for i in 0..count {
            let node = &mut self.load.tree.nodes[i as usize];
            if let What::Folder { at } = &mut node.what {
                *at = self.out.at;
                let head = self.head(i, false);
                self.out.write(&head).map_err(ZipError::Io)?;
                self.step(0, 0)?;
                continue;
            }
            let folder = node.parent;
            if folder != place.0 {
                place = (folder, self.load.place(folder));
            }
            self.file(i, &place.1.join(self.load.called(i)))?;
        }
        // The list can be long, and there has to be room for all of it.
        self.keep();
        self.watch.room()?;
        let start = self.out.at;
        for i in 0..count {
            let entry = self.head(i, true);
            self.out.write(&entry).map_err(ZipError::Io)?;
            self.step(0, 0)?;
        }
        let end = end(start, self.out.at - start, u64::from(count));
        self.out.write(&end).map_err(ZipError::Io)?;
        self.out.file.flush().map_err(ZipError::Io)?;
        // What was read can have been made more private meanwhile. (A drive
        // without rights of its own says no to this, and that is all right.)
        let zip = self.out.file.get_ref();
        if let Ok(of) = zip.metadata()
            && of.mode() & self.load.shut != 0
        {
            let mode = of.mode() & 0o7777 & !self.load.shut;
            let _ = zip.set_permissions(Permissions::from_mode(mode));
        }
        Ok(())
    }

    fn step(&mut self, files: u32, bytes: u64) -> Result<(), ZipError> {
        self.keep();
        self.watch.add(files, bytes)
    }

    /// What has to stay free besides: how long the zip gets shows only now.
    fn keep(&mut self) {
        let least = self.out.at.saturating_add(self.watch.rest);
        self.watch.keep = keep_free(least, self.own_disk);
    }

    fn file(&mut self, i: u32, at: &Path) -> Result<(), ZipError> {
        let unreadable = |_| self.load.unreadable(i);
        let mut from = self.from.open(at).map_err(unreadable)?;
        let before = from.metadata().map_err(unreadable)?;
        if !before.is_file() {
            return Err(self.load.unreadable(i));
        }
        // What it is now counts, not what it was when the job began.
        self.load.date(i, Facts::of(&before));
        let name = name_in(&self.load.tree.names, self.load.node(i));
        let stored = before.len() == 0 || squeezed(name);
        let mut file = Packed {
            at: self.out.at,
            packed: 0,
            size: before.len(),
            crc: 0,
            method: if stored {
                Method::Stored
            } else {
                Method::Deflate
            },
        };
        self.load.tree.nodes[i as usize].what = What::File(file);
        let head = self.head(i, false);
        self.out.write(&head).map_err(ZipError::Io)?;

        let start = self.out.at;
        let mut crc = crc32fast::Hasher::new();
        let mut left = file.size;
        loop {
            let n = match from.read(&mut self.buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(self.load.unreadable(i)),
            };
            // More than it was.
            let Some(rest) = left.checked_sub(n as u64) else {
                return Err(self.load.changed(i));
            };
            left = rest;
            let bytes = &self.buffer[..n];
            crc.update(bytes);
            if stored {
                self.out.write(bytes).map_err(ZipError::Io)?;
                self.watch.rest = self.watch.rest.saturating_sub(n as u64);
            } else {
                self.out.squeeze(bytes).map_err(ZipError::Io)?;
            }
            self.step(0, n as u64)?;
        }
        if !stored {
            self.out.end_squeeze().map_err(ZipError::Io)?;
        }
        // A file written over can keep its length, and a program can set its
        // date back; not the time of the change. A name more or less for it
        // changes that too, and not what is in it.
        let after = from.metadata().map_err(|_| self.load.unreadable(i))?;
        let state = |of: &Metadata| (of.len(), of.mtime(), of.mtime_nsec());
        let touched = |of: &Metadata| (of.ctime(), of.ctime_nsec());
        let links = after.nlink() == before.nlink();
        if left != 0
            || state(&after) != state(&before)
            || (links && touched(&after) != touched(&before))
        {
            return Err(self.load.changed(i));
        }
        file.packed = self.out.at - start;
        file.crc = crc.finalize();
        self.load.tree.nodes[i as usize].what = What::File(file);
        let head = self.head(i, false);
        self.out.again(file.at, &head).map_err(ZipError::Io)?;
        self.step(1, 0)
    }

    /// What stands before the bytes of `node`, or what the `list` says of it.
    fn head(&self, node: u32, list: bool) -> Vec<u8> {
        let of = self.load.node(node);
        let mut name = path_of(&self.load.tree.nodes, &self.load.tree.names, node, NONE);
        let (dos_kind, file) = match of.what {
            What::Folder { at } => {
                name.push('/');
                let none = Packed {
                    at,
                    packed: 0,
                    size: 0,
                    crc: 0,
                    method: Method::Stored,
                };
                (0x10, none)
            }
            What::File(file) => (0, file),
        };
        // A large number stands behind the name, and the small one is full.
        // The list has only those that need it; before a file that may end
        // over 4 GB both sizes are large, whatever they are.
        let mut large = Vec::new();
        let mut small = |n: u64| {
            if n < FULL && (list || file.size < BIG_FILE) {
                return n as u32;
            }
            large.extend(n.to_le_bytes());
            u32::MAX
        };
        let (size, packed) = (small(file.size), small(file.packed));
        let at = if list { small(file.at) } else { 0 };
        let mut extra = Vec::new();
        if !large.is_empty() {
            extra.extend(1u16.to_le_bytes());
            extra.extend((large.len() as u16).to_le_bytes());
            extra.extend(&large);
        }
        let when = match of.when {
            When::Unix(t) => Some(t),
            When::Local(_) | When::Never => None,
        };
        // The date to the second, whatever the time zone; it ends in 2038.
        if let Some(t) = when.and_then(|t| i32::try_from(t).ok()) {
            extra.extend(0x5455u16.to_le_bytes());
            extra.extend(5u16.to_le_bytes());
            extra.push(1);
            extra.extend(t.to_le_bytes());
        }
        let clock = when.and_then(|t| self.disk.clock(t));

        let version: u16 = if large.is_empty() { 20 } else { 45 };
        let flags: u16 = if name.is_ascii() { 0 } else { 1 << 11 };
        let method: u16 = match file.method {
            Method::Stored => 0,
            Method::Deflate => 8,
            Method::Deflate64 => 9,
        };
        let date = clock.map_or(FIRST_DAY, LocalTime::dos);
        let mut b = Vec::with_capacity(ENTRY_LEN + name.len() + extra.len());
        if list {
            b.extend(ENTRY_SIGN);
            b.extend(MADE_BY.to_le_bytes());
        } else {
            b.extend(HEAD_SIGN);
        }
        for n in [version, flags, method] {
            b.extend(n.to_le_bytes());
        }
        for n in [date, file.crc, packed, size] {
            b.extend(n.to_le_bytes());
        }
        b.extend((name.len() as u16).to_le_bytes());
        b.extend((extra.len() as u16).to_le_bytes());
        if list {
            // No comment, the first disk, and nothing said about its bytes.
            b.extend([0u8; 6]);
            b.extend((u32::from(of.mode) << 16 | dos_kind).to_le_bytes());
            b.extend(at.to_le_bytes());
        }
        b.extend(name.as_bytes());
        b.extend(extra);
        b
    }
}

/// What stands behind a list of `count` entries that takes `size` bytes from
/// `start` on.
fn end(start: u64, size: u64, count: u64) -> Vec<u8> {
    const MOST: u64 = u16::MAX as u64;
    let mut b = Vec::new();
    if count >= MOST || size >= FULL || start >= FULL {
        b.extend(BIG_END_SIGN);
        // Its own length, from here on.
        b.extend((BIG_END_LEN - 12).to_le_bytes());
        b.extend(MADE_BY.to_le_bytes());
        b.extend(45u16.to_le_bytes());
        b.extend([0u8; 8]); // the first disk
        for n in [count, count, size, start] {
            b.extend(n.to_le_bytes());
        }
        b.extend(BIG_PLACE_SIGN);
        b.extend([0u8; 4]);
        b.extend((start + size).to_le_bytes());
        b.extend(1u32.to_le_bytes());
    }
    b.extend(END_SIGN);
    b.extend([0u8; 4]);
    let count = count.min(MOST) as u16;
    b.extend(count.to_le_bytes());
    b.extend(count.to_le_bytes());
    for n in [size, start] {
        b.extend((n.min(FULL) as u32).to_le_bytes());
    }
    b.extend([0u8; 2]); // no comment
    b
}
