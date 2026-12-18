//! Making a zip of files and folders: what goes in, and how it is read.
//!
//! How a zip is written is in `pikko_apps_core::zips`. The job itself is the
//! same as for taking files out: one at a time, written beside its place
//! under a name of its own, and taken back with one press.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;

use pikko_apps_core::zips::Origin;
use rustix::fs::Dir;

use super::*;

pub(super) const DRIVE_GONE: &str = "The drive was removed, so no zip was made.";

/// What someone who makes a zip is told.
pub(super) fn words(e: &ZipError) -> String {
    match e {
        ZipError::Stopped => "Stopped. No zip was made.".to_owned(),
        // What is read has words of its own: this is about the new zip.
        ZipError::Io(e) => match e.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                "There wasn't enough room, so no zip was made.".to_owned()
            }
            io::ErrorKind::FileTooLarge => {
                "That disk can't hold a file this big, so no zip was made.".to_owned()
            }
            io::ErrorKind::NotFound => {
                "The folder isn't there any more, so no zip was made.".to_owned()
            }
            // It won't replace even the empty file that holds the name.
            io::ErrorKind::Unsupported => {
                "That disk can't give the zip its name, so no zip was made.".to_owned()
            }
            _ => io_words(e),
        },
        e => e.making_words().unwrap_or_default(),
    }
}

/// Starts making a zip of everything `tokens` name, beside the first of them.
pub fn compress(files: &Files, ctx: &AppCtx, tokens: &[String]) -> Result<ExtractReply, String> {
    let (mut items, mut seen) = (Vec::new(), HashSet::new());
    for token in tokens {
        // The item itself: where a link leads is never looked at, and the
        // link is left out and counted.
        let item = resolve(ctx, token, Via::Link)?;
        if seen.insert(item.clone()) {
            items.push(item);
        }
    }
    let Some(into) = items.first().and_then(|first| first.parent()) else {
        return Err("Nothing is selected.".to_owned());
    };
    let into = into.to_path_buf();
    let (title, folder) = match items.as_slice() {
        [one] => (
            one.file_name().map(display_name).unwrap_or_default(),
            fs::symlink_metadata(one).is_ok_and(|m| m.is_dir()),
        ),
        all => (format!("{} items", all.len()), false),
    };
    let task = Task {
        own_disk: !on_drive(ctx, &into),
        on_drive: items.iter().any(|item| on_drive(ctx, item)),
        home: into == ctx.roots.home,
        anyway: false,
        title: format!("Compressing {title}"),
        name: zips::zip_name(&items, folder),
        work: Work::Compress(items),
        into,
    };
    files.jobs.add(files.hub(ctx), ctx, task, Far::default())?;
    Ok(ExtractReply::Started)
}

/// The folder everything chosen is in, held open while it is read. All of it
/// is found from there, and never through a link: another program can put one
/// in the place of a folder or a file at any moment, and a private file from
/// somewhere else would be in a zip that is sent to someone.
pub(super) struct Held {
    at: PathBuf,
    folder: OwnedFd,
}

impl Held {
    /// The folder around `items`, which have no links on their way.
    pub(super) fn of(items: &[PathBuf]) -> io::Result<Held> {
        let mut folders = items.iter().filter_map(|item| item.parent());
        let first = folders.next().ok_or(io::ErrorKind::NotFound)?;
        let mut at = first.to_path_buf();
        for folder in folders {
            while !folder.starts_with(&at) {
                at.pop();
            }
        }
        let folder = open_folder(CWD, &at, OFlags::PATH, NO_LINKS)?;
        Ok(Held { at, folder })
    }

    fn reach(&self, at: &Path, how: OFlags) -> io::Result<File> {
        let below = at
            .strip_prefix(&self.at)
            .map_err(|_| io::ErrorKind::NotFound)?;
        let how = how | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        Ok(openat2(&self.folder, below, how, Mode::empty(), BELOW)?.into())
    }
}

impl Origin for Held {
    fn facts(&self, at: &Path) -> io::Result<Metadata> {
        self.reach(at, OFlags::PATH)?.metadata()
    }

    fn list(&self, at: &Path, each: &mut dyn FnMut(OsString, Metadata) -> bool) -> io::Result<()> {
        let folder = self.reach(at, OFlags::RDONLY | OFlags::DIRECTORY)?;
        let mut all = Dir::new(folder)?;
        while let Some(entry) = all.read() {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            let how = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let of = match openat(all.fd()?, name, how, Mode::empty()) {
                Ok(it) => File::from(it).metadata()?,
                // Deleted since the folder was read: it isn't in it any more.
                Err(Errno::NOENT) => continue,
                Err(e) => return Err(e.into()),
            };
            if !each(name.to_owned(), of) {
                break;
            }
        }
        Ok(())
    }

    fn open(&self, at: &Path) -> io::Result<File> {
        // A pipe in a file's place isn't waited for.
        self.reach(at, OFlags::RDONLY | OFlags::NONBLOCK)
    }
}
