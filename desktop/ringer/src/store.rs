//! The file the alarms and timers are kept in: `clock.json`, in a folder only the person can
//! open, written in one step. One that can't be used is set aside, never deleted.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use pikko_apps_core::clock::Now;
use pikko_apps_core::clock::keeper::Book;
use pikko_apps_core::private;
use rustix::fs::OFlags;

const FILE: &str = "clock.json";
/// As many alarms and timers as fit, with the longest names, are under 100 KB.
const MAX_BYTES: u64 = 1024 * 1024;

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn at(dir: PathBuf) -> Store {
        Store { dir }
    }

    /// The alarms and timers as they were left. When the file can't be used it is set aside and
    /// the book says so to the person ([`Book::note_lost`]).
    pub fn load(&self, now: &Now) -> Book {
        let file = self.dir.join(FILE);
        match read(&file) {
            Ok(Some(book)) => book,
            Ok(None) => Book::default(),
            Err(why) => {
                let aside = self
                    .dir
                    .join(format!("{FILE}.broken-{}", now.wall.timestamp()));
                match fs::rename(&file, &aside) {
                    Ok(()) => eprintln!("pikko-ringer: {why}; kept as {}", aside.display()),
                    Err(e) => eprintln!("pikko-ringer: {why}; can't be set aside: {e}"),
                }
                let mut book = Book::default();
                book.note_lost(now.wall);
                book
            }
        }
    }

    pub fn save(&self, book: &Book) -> io::Result<()> {
        private::write(&self.dir.join(FILE), &serde_json::to_vec(book)?)
    }
}

/// `None` when there is no file yet.
fn read(file: &Path) -> Result<Option<Book>, String> {
    let text = match read_private(file, MAX_BYTES) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the alarms can't be read: {e}")),
    };
    let book: Book =
        serde_json::from_slice(&text).map_err(|e| format!("the alarms' file is broken: {e}"))?;
    if book.is_sound() {
        Ok(Some(book))
    } else {
        Err("the alarms' file isn't one of ours".to_owned())
    }
}

/// What is in `file`, if that is an ordinary one of at most `most` bytes. A pipe in its place would
/// keep whoever opens it waiting for good, so it is opened without waiting.
pub(crate) fn read_private(file: &Path, most: u64) -> io::Result<Vec<u8>> {
    let open = OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits() as i32)
        .open(file)?;
    if !open.metadata()?.is_file() {
        return Err(io::Error::other("it isn't a file"));
    }
    let mut bytes = Vec::new();
    open.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::Error::other("it is far too big"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use std::sync::mpsc::channel;
    use std::thread;
    use std::time::Duration;

    use chrono::{TimeZone, Utc};
    use pikko_apps_core::clock::keeper::{AlarmEdit, Keeper, Why};
    use pikko_apps_core::clock::{Days, MAX_ALARMS, MAX_TIMERS};
    use uuid::Uuid;

    fn now() -> Now {
        Now {
            wall: Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap(),
            boot: Uuid::from_u128(1),
            up_ms: 60_000,
        }
    }

    /// As much as fits, with names as long as they may be.
    fn full_book() -> Book {
        let mut k = Keeper::new(Book::default());
        let name = "ழ".repeat(60);
        for i in 0..MAX_ALARMS {
            let edit = AlarmEdit {
                id: None,
                hour: (i % 24) as u8,
                minute: (i % 60) as u8,
                days: Days::EVERY,
                date: None,
                name: name.clone(),
                on: true,
            };
            k.set_alarm(edit, &now(), &Utc).expect("an alarm");
        }
        for _ in 0..MAX_TIMERS {
            k.start_timer(600, &name, &now()).expect("a timer");
        }
        k.book().clone()
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).expect("there").permissions().mode() & 0o777
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut all: Vec<String> = fs::read_dir(dir)
            .expect("a folder")
            .map(|e| {
                e.expect("an entry")
                    .file_name()
                    .into_string()
                    .expect("a name")
            })
            .collect();
        all.sort();
        all
    }

    fn make_pipe(at: &Path) {
        let made = Command::new("mkfifo").arg(at).status().expect("mkfifo");
        assert!(made.success());
    }

    /// What `f` gives. Opening a pipe that nobody else has open would never end.
    fn soon<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tell, told) = channel();
        thread::spawn(move || tell.send(f()));
        told.recv_timeout(Duration::from_secs(5))
            .expect("it doesn't wait")
    }

    #[test]
    fn what_was_saved_reads_back() {
        let tmp = tempfile::tempdir().expect("a folder");
        let store = Store::at(tmp.path().join("pikko/clock"));
        assert_eq!(store.load(&now()), Book::default(), "nothing yet");
        let book = full_book();
        store.save(&book).expect("saved");
        assert_eq!(store.load(&now()), book);
        // Again, over the one that is there.
        store.save(&Book::default()).expect("saved");
        assert_eq!(store.load(&now()), Book::default());
        assert_eq!(names(&tmp.path().join("pikko/clock")), ["clock.json"]);
    }

    #[test]
    fn only_the_person_can_read_it() {
        let tmp = tempfile::tempdir().expect("a folder");
        let dir = tmp.path().join("pikko/clock");
        // A folder someone made too open is closed.
        fs::create_dir_all(&dir).expect("made");
        fs::set_permissions(&dir, Permissions::from_mode(0o755)).expect("set");
        let store = Store::at(dir.clone());
        store.save(&Book::default()).expect("saved");
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("clock.json")), 0o600);
    }

    #[test]
    fn half_a_new_file_changes_nothing() {
        let tmp = tempfile::tempdir().expect("a folder");
        let store = Store::at(tmp.path().to_owned());
        let book = full_book();
        store.save(&book).expect("saved");
        // What a computer that lost power while writing leaves behind.
        fs::write(tmp.path().join("clock.json.new"), b"{\"version\":1,\"al").expect("written");
        assert_eq!(store.load(&now()), book);
        store.save(&book).expect("saved over it");
        assert_eq!(names(tmp.path()), ["clock.json"]);
    }

    #[test]
    fn a_file_it_cant_use_is_set_aside_and_said() {
        let good = serde_json::to_value(full_book()).expect("JSON");
        let with = |change: fn(&mut serde_json::Value)| {
            let mut v = good.clone();
            change(&mut v);
            serde_json::to_vec(&v).expect("JSON")
        };
        let too_many = with(|v| {
            let mut one = v["alarms"][0].clone();
            one["id"] = 500.into();
            v["next_id"] = 501.into();
            v["alarms"].as_array_mut().expect("a list").push(one);
        });
        for (what, text) in [
            ("empty", Vec::new()),
            ("cut off", b"{\"version\":1,\"next_id\":3,\"al".to_vec()),
            ("not JSON", b"\0\x01\x02".to_vec()),
            ("from a newer Plutos", with(|v| v["version"] = 2.into())),
            (
                "with a field it doesn't know",
                with(|v| v["extra"] = 1.into()),
            ),
            ("with 101 alarms", too_many),
            ("of 2 MB", vec![b' '; 2 * 1024 * 1024]),
        ] {
            let tmp = tempfile::tempdir().expect("a folder");
            fs::write(tmp.path().join("clock.json"), &text).expect("written");
            let store = Store::at(tmp.path().to_owned());
            let book = store.load(&now());
            assert!(book.alarms.is_empty() && book.timers.is_empty(), "{what}");
            assert_eq!(book.missed.len(), 1, "{what}");
            assert_eq!(book.missed[0].why, Why::Lost, "{what}");
            let kept = tmp.path().join("clock.json.broken-1797508800");
            assert_eq!(fs::read(kept).expect("kept"), text, "{what}");
            // The next one starts clean, and the old one stays.
            store.save(&book).expect("saved");
            assert_eq!(store.load(&now()), book, "{what}");
            assert_eq!(names(tmp.path()).len(), 2, "{what}");
        }
    }

    #[test]
    fn what_isnt_a_file_is_set_aside_too() {
        for what in ["a pipe", "a folder"] {
            let tmp = tempfile::tempdir().expect("a folder");
            let file = tmp.path().join("clock.json");
            if what == "a pipe" {
                make_pipe(&file);
            } else {
                fs::create_dir(&file).expect("made");
            }
            let store = Store::at(tmp.path().to_owned());
            let book = soon(move || store.load(&now()));
            assert_eq!(book.missed[0].why, Why::Lost, "{what}");
            let store = Store::at(tmp.path().to_owned());
            store.save(&book).expect("saved");
            assert_eq!(store.load(&now()), book, "{what}");
        }
    }

    #[test]
    fn a_pipe_where_the_new_file_goes_holds_nothing_up() {
        let tmp = tempfile::tempdir().expect("a folder");
        make_pipe(&tmp.path().join("clock.json.new"));
        let store = Store::at(tmp.path().to_owned());
        soon(move || store.save(&full_book())).expect("saved");
        assert_eq!(names(tmp.path()), ["clock.json"]);
    }

    #[test]
    fn a_folder_that_cant_be_made_is_an_error() {
        let tmp = tempfile::tempdir().expect("a folder");
        // A file stands where the folder would be. (Tests run as root in the rig, so taking away
        // the right to write would not do.)
        fs::write(tmp.path().join("pikko"), b"").expect("written");
        let store = Store::at(tmp.path().join("pikko/clock"));
        assert!(store.save(&Book::default()).is_err());
        assert_eq!(
            store.load(&now()).missed[0].why,
            Why::Lost,
            "and it doesn't pretend that there are no alarms"
        );
    }
}
