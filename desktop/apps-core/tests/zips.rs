//! Zip files, most of them made to do harm: each row of the table in
//! docs/superpowers/specs/2026-12-17-files-zip-design.md has a test here with
//! a zip made for it.

mod zipmaker;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use pikko_apps_core::zips::*;
use zipmaker::{Item, Maker, Sparse, UTF8, dos_time};

fn look_at(zip: &Maker, stem: &str) -> Result<Plan, ZipError> {
    look(&mut Cursor::new(zip.bytes()), stem, &|| true)
}

fn plan(items: impl IntoIterator<Item = Item>) -> Plan {
    look_at(&Maker::of(items), "x").unwrap()
}

fn names(p: &Plan) -> Vec<String> {
    p.first_names(1000)
}

/// The name a file gets, seen beside another one at the top.
fn name_of(file: Item) -> String {
    let p = plan([file, Item::stored("other", b"")]);
    names(&p).into_iter().find(|n| n != "other").unwrap()
}

/// What a person reads when this zip is looked at.
fn refused(zip: &Maker) -> String {
    look_at(zip, "x").unwrap_err().words().unwrap()
}

const CLIMBS: &str =
    "This zip tries to put files outside its own folder, so Plutos won't extract it.";
const TOO_MANY: &str = "This zip has too many files for Plutos to open.";
const TOO_DEEP: &str = "The folders in this zip go too deep for Plutos to open.";
const PASSWORD: &str = "This zip has a password. Plutos can't open those yet.";
const DAMAGED: &str = "This zip is damaged, so nothing was extracted.";
const PACKING: &str = "This zip is packed in a way Plutos can't open yet.";

// ------------------------------------------------------------ what is inside

#[test]
fn plain_zip() {
    let zip = Maker::of([
        Item::file("b/two.txt", b"two two"),
        Item::file("a/one.txt", b"one!"),
    ]);
    let p = look_at(&zip, "Goa trip").unwrap();
    assert_eq!((p.files(), p.folders(), p.size()), (2, 2, 11));
    assert_eq!(p.folder_name(), "Goa trip");
    assert_eq!(p.first_names(7), ["a/one.txt", "b/two.txt"]);
    assert_eq!(p.first_names(1), ["a/one.txt"]);
    assert_eq!(p.left_out(), None);
}

#[test]
fn names_come_in_the_order_people_count() {
    let p = plan(["img10.jpg", "img2.jpg", "IMG1.jpg"].map(|n| Item::stored(n, b"")));
    assert_eq!(names(&p), ["IMG1.jpg", "img2.jpg", "img10.jpg"]);
}

#[test]
fn one_folder_is_used_as_it_is() {
    for with_entry in [true, false] {
        let mut items = vec![
            Item::file("Trip/a.txt", b"a"),
            Item::file("Trip/day 1/b.txt", b"b"),
        ];
        if with_entry {
            items.insert(0, Item::folder("Trip/"));
        }
        let p = look_at(&Maker::of(items), "Goa trip").unwrap();
        assert_eq!(p.folder_name(), "Trip");
        assert_eq!((p.files(), p.folders()), (2, 1));
        assert_eq!(names(&p), ["a.txt", "day 1/b.txt"]);
    }
    // A second thing at the top, and the folder is one of two.
    let p = plan([Item::file("Trip/a.txt", b"a"), Item::file("b.txt", b"b")]);
    assert_eq!((p.folder_name(), p.folders()), ("x", 1));
}

#[test]
fn a_single_file_and_a_dot_folder_get_a_folder() {
    let one = [Item::file("note.txt", b"hi")];
    assert_eq!(plan(one.clone()).folder_name(), "x");
    assert_eq!(
        plan([Item::file(".config/autostart/a.desktop", b"hi")]).folder_name(),
        "x"
    );
    for (stem, want) in [(".profile", "profile"), ("...", "Archive"), ("", "Archive")] {
        let p = look_at(&Maker::of(one.clone()), stem).unwrap();
        assert_eq!(p.folder_name(), want, "{stem:?}");
    }
}

#[test]
fn the_name_without_zip() {
    assert_eq!(stem("Goa trip.zip"), "Goa trip");
    assert_eq!(stem("Goa trip.ZIP"), "Goa trip");
    assert_eq!(stem("v1.2.zip"), "v1.2");
    assert_eq!(stem("no ending"), "no ending");
    assert_eq!(stem(".zip"), "");
    assert_eq!(stem("é.zip"), "é");
}

#[test]
fn a_path_that_climbs_out_is_refused() {
    for bad in [
        "../x",
        "a/../../x",
        "a\\..\\x",
        "..",
        "a/..",
        "__MACOSX/../x",
        "/../x",
        "C:\\..\\x",
    ] {
        let zip = Maker::of([Item::file("fine.txt", b"a"), Item::file(bad, b"b")]);
        assert_eq!(refused(&zip), CLIMBS, "{bad}");
        // A link or a folder with such a name is no better.
        assert_eq!(refused(&Maker::of([Item::link(bad, "/etc")])), CLIMBS);
        assert_eq!(refused(&Maker::of([Item::folder(bad)])), CLIMBS);
    }
    // Two dots inside a name are only a name.
    assert_eq!(names(&plan([Item::file("a..b/..c", b"")])), ["..c"]);
}

#[test]
fn paths_from_the_root_are_ordinary() {
    let p = plan(
        [
            "/etc/passwd",
            "C:\\Users\\a.txt",
            "\\\\server\\b.txt",
            "./c//d.txt",
            "dir\\",
        ]
        .map(|n| Item::file(n, b"")),
    );
    assert_eq!(
        names(&p),
        ["c/d.txt", "etc/passwd", "server/b.txt", "Users/a.txt"]
    );
    assert_eq!(p.folders(), 5);
}

#[test]
fn links_and_devices_are_left_out() {
    let keep = Item::file("a.txt", b"a");
    let device = Item::stored("null", b"").mode(0o020666);
    let one = plan([keep.clone(), Item::link("l", "/etc/passwd")]);
    assert_eq!(one.files(), 1);
    assert_eq!(one.left_out().unwrap(), "1 link was left out.");
    let two = plan([keep.clone(), Item::link("l", "/"), Item::link("m", "..")]);
    assert_eq!(two.left_out().unwrap(), "2 links were left out.");
    let all = plan([
        keep.clone(),
        Item::link("l", "/"),
        Item::link("m", ".."),
        device.clone(),
    ]);
    assert_eq!(
        all.left_out().unwrap(),
        "2 links and 1 special file were left out."
    );
    for mode in [0o020666, 0o060666, 0o010666, 0o140666] {
        let p = plan([keep.clone(), Item::stored("s", b"").mode(mode)]);
        assert_eq!(p.left_out().unwrap(), "1 special file was left out.");
    }
    // Whatever system the entry says it came from.
    let sly = Item {
        system: 0,
        ..Item::link("l", "/etc/passwd")
    };
    assert_eq!(plan([keep, sly]).files(), 1);
}

#[test]
fn mac_notes_are_dropped() {
    let p = look_at(
        &Maker::of([
            Item::file("Trip/a.jpg", b"a"),
            Item::file("Trip/.DS_Store", b"notes"),
            Item::folder("__MACOSX/"),
            Item::file("__MACOSX/Trip/._a.jpg", b"notes"),
        ]),
        "x",
    )
    .unwrap();
    assert_eq!((p.files(), p.folder_name()), (1, "Trip"));
    assert_eq!(p.left_out(), None);
    // Deeper down it is someone's own folder.
    let p = plan([Item::file("a/__MACOSX/b", b"")]);
    assert_eq!(names(&p), ["__MACOSX/b"]);
}

#[test]
fn sizes_that_wrap_around_do_not() {
    let half = 1u64 << 63;
    let p = plan([
        Item::file("a", b"a").says(half),
        Item::file("b", b"b").says(half),
        Item::file("c", b"c"),
    ]);
    assert_eq!(p.size(), u64::MAX);
}

#[test]
fn too_many_files_is_refused() {
    let many = |n: usize| Maker::of((0..n).map(|i| Item::stored(format!("{i}"), b"")));
    assert_eq!(look_at(&many(100_000), "x").unwrap().files(), 100_000);
    assert_eq!(refused(&many(100_001)), TOO_MANY);
    // Folders that only appear in paths count too: 1,700 names make 103,700.
    let deep = "/d".repeat(59);
    let sneaky = Maker::of((0..1_700).map(|i| Item::stored(format!("{i}{deep}/f"), b"")));
    assert_eq!(refused(&sneaky), TOO_MANY);
}

#[test]
fn a_list_over_64_mb_is_refused_before_it_is_read() {
    let zip = |list: u64| {
        let end = Maker::default().end(0, list, 1_000);
        let len = list + end.len() as u64;
        let first = Item::stored("a", b"").entry(0);
        Sparse::new(len, vec![(0, first), (list, end)])
    };
    let mut too_long = zip(64_000_001);
    let e = look(&mut too_long, "x", &|| true).unwrap_err();
    assert_eq!(e.words().unwrap(), TOO_MANY);
    assert!(too_long.read.get() < 100_000, "{}", too_long.read.get());
    // One byte less is read (and is nonsense after its first entry).
    let e = look(&mut zip(64_000_000), "x", &|| true).unwrap_err();
    assert_eq!(e.words().unwrap(), DAMAGED);
}

#[test]
fn too_deep_is_refused() {
    let file = |folders: usize| Item::stored(format!("{}f", "d/".repeat(folders)), b"");
    assert_eq!(plan([file(64)]).files(), 1);
    assert_eq!(refused(&Maker::of([file(65)])), TOO_DEEP);
    let folder = |n: usize| Item::folder("d/".repeat(n));
    assert_eq!(plan([folder(64)]).files(), 0);
    assert_eq!(refused(&Maker::of([folder(65)])), TOO_DEEP);
    // Few folders with very long names: no program could open that path.
    let long = format!("{}/", "n".repeat(250)).repeat(20);
    assert_eq!(
        refused(&Maker::of([Item::stored(long + "f", b"")])),
        TOO_DEEP
    );
}

#[test]
fn a_password_is_said() {
    let a = Item::file("a.txt", b"a");
    let aes = Item {
        method: 99,
        ..a.clone()
    };
    for locked in [
        a.clone().flags(UTF8 | 1),
        a.clone().flags(UTF8 | (1 << 13)),
        aes,
    ] {
        let zip = Maker::of([Item::file("b.txt", b"b"), locked]);
        assert_eq!(refused(&zip), PASSWORD);
    }
}

#[test]
fn other_packing_is_said() {
    let a = Item::file("a.txt", b"a");
    for method in [1, 12, 14, 93, 95, 98] {
        let zip = Maker::of([Item {
            method,
            ..a.clone()
        }]);
        assert_eq!(refused(&zip), PACKING, "{method}");
    }
    let part_of_a_split_zip = Maker {
        disk: 1,
        ..Maker::of([a])
    };
    assert_eq!(refused(&part_of_a_split_zip), PACKING);
}

#[test]
fn damage_is_said() {
    let good = Maker::of([Item::file("a.txt", b"aaaa"), Item::file("b.txt", b"bbbb")]);
    let bytes = good.bytes();
    let of = |b: Vec<u8>| {
        look(&mut Cursor::new(b), "x", &|| true)
            .unwrap_err()
            .words()
            .unwrap()
    };
    assert_eq!(of(b"This is a letter, not a zip.".to_vec()), DAMAGED);
    assert_eq!(of(Vec::new()), DAMAGED);
    assert_eq!(of(bytes[..bytes.len() / 2].to_vec()), DAMAGED);
    assert_eq!(of(bytes[..bytes.len() - 1].to_vec()), DAMAGED);
    for (entries, list) in [
        (Some(3), None),
        (Some(1), None),
        (None, Some(90)),
        (None, Some(5_000)),
    ] {
        let zip = Maker {
            says_entries: entries,
            says_list_len: list,
            ..good.clone()
        };
        assert_eq!(refused(&zip), DAMAGED, "{entries:?} {list:?}");
    }
    // A file that lies in the list itself, or after the end.
    for at in [bytes.len() as u64 - 60, 1 << 40, u64::MAX] {
        let zip = Maker::of([Item {
            says_at: Some(at),
            ..Item::file("a.txt", b"aaaa")
        }]);
        assert_eq!(refused(&zip), DAMAGED, "{at}");
    }
    let too_long = Item {
        says_packed: 1 << 50,
        ..Item::file("a.txt", b"aaaa")
    };
    assert_eq!(refused(&Maker::of([too_long])), DAMAGED);
    // Bytes kept as they are have one size, not two.
    assert_eq!(
        refused(&Maker::of([Item::stored("a", b"aaaa").says(5)])),
        DAMAGED
    );
}

/// A small zip could keep a computer busy for hours if all its entries meant
/// the same bytes.
#[test]
fn parts_that_lie_over_each_other_are_damage() {
    let zip = |item: &Item, entries: usize| {
        let files = [item.head(), item.packed.clone()].concat();
        let list = item.entry(0).repeat(entries);
        let end = Maker::default().end(files.len() as u64, list.len() as u64, entries as u64);
        Cursor::new([files, list, end].concat())
    };
    for item in [
        Item::stored("a", b""),
        Item::stored("a", &[7; 1_000]),
        Item::file("a", &[7; 1_000]),
    ] {
        let one = look(&mut zip(&item, 1), "x", &|| true).unwrap();
        assert_eq!(one.files(), 1);
        for entries in [2, 1_000] {
            let e = look(&mut zip(&item, entries), "x", &|| true).unwrap_err();
            assert_eq!(e.words().unwrap(), DAMAGED, "{entries}");
        }
    }
    // Being left out is no excuse.
    let e = look(&mut zip(&Item::link("a", "/etc"), 1_000), "x", &|| true).unwrap_err();
    assert_eq!(e.words().unwrap(), DAMAGED);
}

#[test]
fn a_big_file_with_the_wrong_name_costs_nothing() {
    let mut film = Sparse::new(50_000_000_000, vec![]);
    let e = look(&mut film, "film", &|| true).unwrap_err();
    assert_eq!(e.words().unwrap(), DAMAGED);
    assert!(film.read.get() <= 70_000, "{}", film.read.get());
}

#[test]
fn names_in_other_alphabets() {
    let tamil = "படங்கள்/கடற்கரை 🏖.txt";
    let file = |name: &[u8], flags: u16| Item::file(name, b"").flags(flags);
    assert_eq!(name_of(file(tamil.as_bytes(), UTF8)), tamil);
    // No flag, but it can only be UTF-8 (zips made on a Mac).
    assert_eq!(name_of(file(tamil.as_bytes(), 0)), tamil);
    // The old letters of DOS: 0x81 is ü, 0x9B is ¢, 0xE1 is ß.
    assert_eq!(name_of(file(b"M\x81nchen \x9b \xe1", 0)), "München ¢ ß");
    // The Unicode name field, when it belongs to this name.
    let plain = file(b"a\x81.txt", 0);
    assert_eq!(
        name_of(plain.clone().unicode_name(tamil, b"a\x81.txt")),
        tamil
    );
    assert_eq!(name_of(plain.unicode_name(tamil, b"other")), "aü.txt");
    // Said to be UTF-8 and isn't: the bad bytes are cleaned, not refused.
    assert_eq!(name_of(file(b"a\xff.txt", UTF8)), "a_.txt");
}

#[test]
fn names_are_cleaned() {
    let one = |n: &str| name_of(Item::file(n, b""));
    assert_eq!(one("a\u{202e}gpj.exe"), "a_gpj.exe");
    assert_eq!(one("a\n.txt"), "a_.txt");
    assert_eq!(one("a\0b"), "a_b");
    assert_eq!(one("a/.../b"), "a/___/b");
    let long = one(&format!("{}.jpeg", "n".repeat(300)));
    assert_eq!((long.len(), long.ends_with("n.jpeg")), (255, true));
    // Cut between letters, not inside one.
    let long = one(&format!("{}.txt", "த".repeat(100)));
    assert_eq!(long, format!("{}.txt", "த".repeat(83)));
}

#[test]
fn zips_over_four_gigabytes() {
    // A file at 5 GB that says it is 6 GB long, in a zip that is mostly holes.
    let at = 5_000_000_000;
    let film = Item {
        says_packed: 6_000_000_000,
        ..Item::stored("film.mp4", b"").says(6_000_000_000)
    };
    let small = Item::stored("a.txt", b"a");
    let list = [small.entry(0), film.entry(at)].concat();
    let list_at = at + 7_000_000_000;
    let maker = Maker {
        big: true,
        ..Maker::default()
    };
    let end = maker.end(list_at, list.len() as u64, 2);
    let len = list_at + (list.len() + end.len()) as u64;
    let mut zip = Sparse::new(
        len,
        vec![
            (0, small.head()),
            (at, film.head()),
            (list_at, list.clone()),
            (list_at + list.len() as u64, end),
        ],
    );
    let p = look(&mut zip, "x", &|| true).unwrap();
    assert_eq!((p.files(), p.size()), (2, 6_000_000_001));

    // More entries than the old end record can count: with the larger record,
    // and as old programs wrote it (the count starts again at 65,536).
    let many = Maker::of((0..70_000).map(|i| Item::stored(format!("{i}"), b"")));
    assert_eq!(look_at(&many, "x").unwrap().files(), 70_000);
    let many = Maker { big: true, ..many };
    assert_eq!(look_at(&many, "x").unwrap().files(), 70_000);
}

#[test]
fn data_before_the_zip_and_a_comment() {
    let items = [Item::file("a.txt", b"a")];
    let mut comment = b"see PK\x05\x06".to_vec();
    comment.extend([0u8; 30]);
    for big in [false, true] {
        let zip = Maker {
            before: vec![7; 1000],
            comment: comment.clone(),
            big,
            ..Maker::of(items.clone())
        };
        assert_eq!(names(&look_at(&zip, "x").unwrap()), ["a.txt"], "{big}");
    }
    // Something after it (a download that went on too long).
    let zip = Maker {
        after: vec![0; 40],
        ..Maker::of(items)
    };
    assert_eq!(names(&look_at(&zip, "x").unwrap()), ["a.txt"]);
}

#[test]
fn a_zip_of_nothing_says_so() {
    assert_eq!(refused(&Maker::default()), "This zip is empty.");
    assert_eq!(
        refused(&Maker::of([Item::link("a", "b"), Item::link("c", "d")])),
        "There is nothing to extract in this zip. 2 links were left out."
    );
    // Only folders is something.
    let p = plan([Item::folder("a/"), Item::folder("b/")]);
    assert_eq!((p.files(), p.folders()), (0, 2));
    assert_eq!(names(&p), ["a", "b"]);
}

#[test]
fn a_look_can_be_stopped() {
    let zip = Maker::of((0..5_000).map(|i| Item::stored(format!("{i}"), b"")));
    let asked = Cell::new(0);
    let go_on = || {
        asked.set(asked.get() + 1);
        asked.get() < 3
    };
    let e = look(&mut Cursor::new(zip.bytes()), "x", &go_on).unwrap_err();
    assert!(matches!(e, ZipError::Stopped));
    // Few entries can be a long list too.
    let few = Maker::of((0..100).map(|i| Item::stored(format!("{i}"), b"").extra(9, &[0; 60_000])));
    asked.set(0);
    let e = look(&mut Cursor::new(few.bytes()), "x", &go_on).unwrap_err();
    assert!(matches!(e, ZipError::Stopped));
}

/// Every entry here has a name of 64 KB, and 7,000 more fields that each say
/// they know its checksum.
#[test]
fn a_list_made_to_be_slow_is_read_quickly() {
    let name = "n".repeat(65_000);
    let slow = (0..60).map(|_| {
        let mut item = Item::stored(&name, b"").flags(0);
        item.extra = [0x75, 0x70, 5, 0, 1, 0, 0, 0, 0].repeat(7_000);
        item
    });
    let zip = Maker::of(slow).bytes();
    let from = std::time::Instant::now();
    assert_eq!(
        look(&mut Cursor::new(zip), "x", &|| true).unwrap().files(),
        60
    );
    let took = from.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
}

#[test]
fn a_disk_that_fails_is_not_a_damaged_zip() {
    struct Pulled(Cursor<Vec<u8>>);
    impl Read for Pulled {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("pulled out"))
        }
    }
    impl Seek for Pulled {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }
    let zip = Maker::of([Item::file("a", b"a")]).bytes();
    let e = look(&mut Pulled(Cursor::new(zip)), "x", &|| true).unwrap_err();
    assert!(matches!(e, ZipError::Io(_)));
    assert_eq!(e.words(), None);
}

#[test]
fn size_words_are_short() {
    for (n, want) in [
        (0, "0 B"),
        (999, "999 B"),
        (1_000, "1 KB"),
        (1_234_567, "1.2 MB"),
        (2_000_000, "2 MB"),
        (486_000_000, "486 MB"),
        (999_999_999, "1 GB"),
        (1_500_000_000, "1.5 GB"),
        (40_000_000_000, "40 GB"),
        (u64::MAX, "18 EB"),
    ] {
        assert_eq!(size_words(n), want);
    }
}

// ------------------------------------------------------------- taking it out

/// The disk the tests run on. It never says how much is free.
struct Plain;

fn days_since_1970(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

impl Disk for Plain {
    fn free(&self, _: &Path) -> Option<u64> {
        None
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if fs::symlink_metadata(to).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(from, to)
    }
    fn local_time(&self, t: LocalTime) -> Option<i64> {
        if !(1..=12).contains(&t.month) || !(1..=31).contains(&t.day) {
            return None;
        }
        let days = days_since_1970(t.year.into(), t.month.into(), t.day.into());
        let seconds = i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second);
        Some(days * 86_400 + seconds)
    }
}

/// A folder to extract into, beside one that must never change.
struct Place {
    temp: tempfile::TempDir,
    dest: PathBuf,
}

impl Place {
    fn new() -> Place {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("dest");
        fs::create_dir(&dest).unwrap();
        fs::create_dir(temp.path().join("beside")).unwrap();
        fs::write(temp.path().join("beside/keep.txt"), "keep").unwrap();
        Place { temp, dest }
    }

    /// Everything in `dest`, as paths with the bytes of files.
    fn all(&self) -> BTreeMap<String, Option<Vec<u8>>> {
        tree(&self.dest)
    }

    fn is_empty(&self) -> bool {
        self.all().is_empty()
    }

    fn others_unchanged(&self) {
        let mut all = tree(self.temp.path());
        all.retain(|k, _| !k.starts_with("dest"));
        let want = [
            ("beside".to_owned(), None),
            ("beside/keep.txt".to_owned(), Some(b"keep".to_vec())),
        ];
        assert_eq!(all, BTreeMap::from(want));
    }
}

fn tree(top: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut left = vec![top.to_path_buf()];
    while let Some(dir) = left.pop() {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let kind = e.file_type().unwrap();
            assert!(kind.is_dir() || kind.is_file(), "{:?} is special", e.path());
            let name = e
                .path()
                .strip_prefix(top)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if kind.is_dir() {
                left.push(e.path());
                out.insert(name, None);
            } else {
                out.insert(name, Some(fs::read(e.path()).unwrap()));
            }
        }
    }
    out
}

fn take_from(
    zip: &mut (impl Read + Seek),
    stem: &str,
    place: &Place,
    disk: &dyn Disk,
    tick: &mut dyn FnMut(Progress) -> bool,
) -> Result<PathBuf, ZipError> {
    let plan = look(zip, stem, &|| true)?;
    let part = place.dest.join(part_name(plan.folder_name(), "1f2e"));
    extract(zip, &plan, &part, false, disk, tick)?;
    finish(&part, plan.folder_name(), disk, &|_| false).map_err(ZipError::Io)
}

fn take_on(zip: &Maker, place: &Place, disk: &dyn Disk) -> Result<PathBuf, ZipError> {
    let mut zip = Cursor::new(zip.bytes());
    take_from(&mut zip, "Goa trip", place, disk, &mut |_| true)
}

/// Extracts `items` and gives what is in the new folder.
fn taken(items: impl IntoIterator<Item = Item>) -> BTreeMap<String, Option<Vec<u8>>> {
    let place = Place::new();
    let to = take_on(&Maker::of(items), &place, &Plain).unwrap();
    place.others_unchanged();
    tree(&to)
}

fn kind(e: ZipError) -> io::ErrorKind {
    match e {
        ZipError::Io(e) => e.kind(),
        e => panic!("{e:?}"),
    }
}

#[test]
fn everything_comes_out() {
    let long: Vec<u8> = (0..400_000u32)
        .flat_map(|i| (i / 7).to_le_bytes())
        .collect();
    let zip = Maker::of([
        Item::file("one.txt", b"one"),
        Item::stored("day 1/two.bin", &long),
        Item::file("day 1/\u{1F3D6}/three.bin", &long),
        Item::file("empty", b""),
    ]);
    let place = Place::new();
    let mut seen = Vec::new();
    let to = take_from(
        &mut Cursor::new(zip.bytes()),
        "Goa trip",
        &place,
        &Plain,
        &mut |p| {
            seen.push(p);
            true
        },
    )
    .unwrap();
    assert_eq!(to, place.dest.join("Goa trip"));
    let want = [
        ("Goa trip", None),
        ("Goa trip/one.txt", Some(b"one".to_vec())),
        ("Goa trip/day 1", None),
        ("Goa trip/day 1/two.bin", Some(long.clone())),
        ("Goa trip/day 1/\u{1F3D6}", None),
        ("Goa trip/day 1/\u{1F3D6}/three.bin", Some(long.clone())),
        ("Goa trip/empty", Some(Vec::new())),
    ];
    let want: BTreeMap<_, _> = want.map(|(k, v)| (k.to_owned(), v)).into();
    assert!(place.all() == want, "{:?}", place.all().keys());
    place.others_unchanged();
    // It says how far it is, piece by piece, up to the end.
    let bytes = 3 + 2 * long.len() as u64;
    assert_eq!(seen.last(), Some(&Progress { files: 4, bytes }));
    assert!(seen.windows(2).all(|w| w[0].bytes <= w[1].bytes));
    assert!(
        seen.windows(2)
            .all(|w| w[1].bytes - w[0].bytes <= 128 * 1024)
    );
}

#[test]
fn dates_are_kept() {
    let at = |p: &Path| fs::metadata(p).unwrap().mtime();
    let ntfs = |unix: i64| {
        let t = ((unix + 11_644_473_600) * 10_000_000).to_le_bytes();
        [&[0u8, 0, 0, 0, 1, 0, 24, 0][..], &t, &t, &t].concat()
    };
    let unix = |t: i32| [&[1u8][..], &t.to_le_bytes()].concat();
    let dos = dos_time(2025, 7, 14, 9, 30, 20);
    assert_eq!(days_since_1970(2025, 7, 14), 20_283);
    let july = 20_283 * 86_400 + 9 * 3600 + 30 * 60 + 20;
    let zip = Maker::of([
        Item::folder("old/").extra(0x5455, &unix(1_000_000_000)),
        Item::file("dos", b""),
        Item::file("unix", b"").extra(0x5455, &unix(1_234_567_890)),
        Item::file("before 1970", b"").extra(0x5455, &unix(-86_400)),
        Item::file("ntfs", b"").extra(0x000A, &ntfs(1_500_000_000)),
        Item::file("both", b"")
            .extra(0x000A, &ntfs(1_500_000_000))
            .extra(0x5455, &unix(1_234_567_890)),
        Item::file("old/in it", b""),
    ]);
    assert_eq!(zip.items[1].dos_time, dos);
    let place = Place::new();
    let to = take_on(&zip, &place, &Plain).unwrap();
    for (name, want) in [
        ("dos", july),
        ("unix", 1_234_567_890),
        ("before 1970", -86_400),
        ("ntfs", 1_500_000_000),
        ("both", 1_234_567_890),
        ("old", 1_000_000_000),
    ] {
        assert_eq!(at(&to.join(name)), want, "{name}");
    }
    // A day that isn't there is left as it is: now.
    let odd = Item {
        dos_time: 15 << 21,
        ..Item::file("odd", b"")
    };
    let place = Place::new();
    let to = take_on(&Maker::of([odd]), &place, &Plain).unwrap();
    assert!(at(&to.join("odd")) > 1_700_000_000);
}

#[test]
fn empty_folders_come_out() {
    let got = taken([
        Item::folder("a/"),
        Item::folder("b/c/"),
        Item::link("l", "a"),
    ]);
    let names: Vec<_> = got.keys().map(String::as_str).collect();
    assert_eq!(names, ["a", "b", "b/c"]);
    // One empty folder is that folder.
    let place = Place::new();
    let to = take_on(&Maker::of([Item::folder("Trip/")]), &place, &Plain).unwrap();
    assert_eq!(to, place.dest.join("Trip"));
}

#[test]
fn nothing_is_replaced() {
    let place = Place::new();
    fs::create_dir(place.dest.join("Trip")).unwrap();
    fs::write(place.dest.join("Trip/a.txt"), "old").unwrap();
    fs::write(place.dest.join("Trip (2)"), "a file").unwrap();
    let zip = Maker::of([Item::file("Trip/a.txt", b"new")]);
    let to = take_on(&zip, &place, &Plain).unwrap();
    assert_eq!(to, place.dest.join("Trip (3)"));
    let all = place.all();
    assert_eq!(all["Trip/a.txt"].as_deref(), Some(&b"old"[..]));
    assert_eq!(all["Trip (2)"].as_deref(), Some(&b"a file"[..]));
    assert_eq!(all["Trip (3)/a.txt"].as_deref(), Some(&b"new"[..]));
    // A link with that name is there too, even one that leads nowhere.
    std::os::unix::fs::symlink("nowhere", place.dest.join("Trip (4)")).unwrap();
    let to = take_on(&zip, &place, &Plain).unwrap();
    assert_eq!(to, place.dest.join("Trip (5)"));
}

#[test]
fn finish_gives_the_first_free_name() {
    let place = Place::new();
    let part = place.dest.join(".x.pikko-part");
    let finish = |name: &str, taken: &dyn Fn(&str) -> bool| {
        fs::create_dir(&part).unwrap();
        let to = finish(&part, name, &Plain, taken).unwrap();
        assert!(!part.exists());
        to.file_name().unwrap().to_str().unwrap().to_owned()
    };
    assert_eq!(finish("bin", &|n| n == "bin"), "bin (2)");
    assert_eq!(finish("v1.2", &|_| false), "v1.2");
    // A folder has no ending to keep.
    assert_eq!(finish("v1.2", &|_| false), "v1.2 (2)");
    assert_eq!(finish("v1.2 (2)", &|_| false), "v1.2 (3)");
}

#[test]
fn a_jobs_own_name_is_hidden_and_plain() {
    assert_eq!(part_name("Goa trip", "1f2e"), ".Goa trip.1f2e.pikko-part");
    assert_eq!(part_name("a:b?", "1"), ".a_b_.1.pikko-part");
    assert!(part_name(&"n".repeat(255), "0123456789abcdef").len() <= 200);
}

#[test]
fn a_file_longer_than_it_said_is_stopped() {
    let place = Place::new();
    let zip = Maker::of([
        Item::file("a", b"first"),
        Item::file("b", &vec![0; 10_000_000]).says(10),
    ]);
    let mut most = 0;
    let e = take_from(
        &mut Cursor::new(zip.bytes()),
        "x",
        &place,
        &Plain,
        &mut |p| {
            most = p.bytes;
            true
        },
    );
    assert!(matches!(e, Err(ZipError::Damaged)), "{e:?}");
    assert!(most <= 1_000_000, "{most}");
    assert!(place.is_empty());
}

#[test]
fn a_shorter_file_and_a_wrong_checksum_are_damage() {
    let good = Item::file("a", b"0123456789");
    let wrong = Item {
        crc: 1,
        ..good.clone()
    };
    let cut = Item {
        packed: good.packed[..5].to_vec(),
        says_packed: 5,
        ..good.clone()
    };
    let stored_wrong = Item {
        crc: 1,
        ..Item::stored("a", b"0123456789")
    };
    for bad in [good.says(11), wrong, cut, stored_wrong] {
        let place = Place::new();
        let e = take_on(&Maker::of([bad.clone()]), &place, &Plain);
        assert!(matches!(e, Err(ZipError::Damaged)), "{bad:?} {e:?}");
        assert!(place.is_empty());
    }
}

#[test]
fn a_head_that_is_not_there_is_damage() {
    let zip = Maker::of([Item::file("a", b"aaaa"), Item::file("b", b"bbbb")]);
    let mut bytes = zip.bytes();
    bytes[0] = b'X';
    let place = Place::new();
    let e = take_from(&mut Cursor::new(bytes), "x", &place, &Plain, &mut |_| true);
    assert!(matches!(e, Err(ZipError::Damaged)));
    assert!(place.is_empty());
    // A head whose own fields are so long that the bytes lie in the list.
    let mut bytes = zip.bytes();
    bytes[28..30].copy_from_slice(&5_000u16.to_le_bytes());
    let e = take_from(&mut Cursor::new(bytes), "x", &place, &Plain, &mut |_| true);
    assert!(matches!(e, Err(ZipError::Damaged)));
    assert!(place.is_empty());
}

#[test]
fn the_same_name_twice_gets_a_number() {
    let got = taken([
        Item::file("a.txt", b"1"),
        Item::file("a.txt", b"2"),
        Item::file("a.txt", b"3"),
        Item::file("b", b"file"),
        Item::file("b/c.tar.gz", b"4"),
        Item::file("b/c.tar.gz", b"5"),
    ]);
    let want = [
        ("a.txt", Some("1")),
        ("a (2).txt", Some("2")),
        ("a (3).txt", Some("3")),
        ("b", Some("file")),
        ("b (2)", None),
        ("b (2)/c.tar.gz", Some("4")),
        ("b (2)/c (2).tar.gz", Some("5")),
    ];
    let want = want.map(|(k, v)| (k.to_owned(), v.map(|v| v.as_bytes().to_vec())));
    assert_eq!(got, BTreeMap::from(want));
    // A number no computer can count on from.
    let last = format!("a ({})", u64::MAX);
    let got = taken([Item::file(&last, b"1"), Item::file(&last, b"2")]);
    let names: Vec<_> = got.keys().map(String::as_str).collect();
    assert_eq!(names, [last.as_str(), "a (2)"]);
    // The longest name there can be still gets one.
    let long = "n".repeat(251) + ".txt";
    let got = taken([Item::file(&long, b"1"), Item::file(&long, b"2")]);
    assert_eq!(got.len(), 2);
    assert!(got.keys().all(|k| k.len() <= 255 && k.ends_with(".txt")));
}

/// A stick: `A.txt` and `a.txt` are one name, as are all that differ only in
/// letters whose big or small ones are the same. Some letters can't be in a
/// name. Counts the tries.
#[derive(Default)]
struct Stick {
    names: RefCell<std::collections::HashSet<String>>,
    tries: Cell<usize>,
}

impl Stick {
    fn check(&self, at: &Path) -> io::Result<()> {
        self.tries.set(self.tries.get() + 1);
        let name = at.file_name().unwrap().to_str().unwrap();
        if name.contains([':', '?', '*']) || name.ends_with([' ', '.']) {
            return Err(io::Error::from_raw_os_error(22)); // EINVAL
        }
        if !self
            .names
            .borrow_mut()
            .insert(at.to_str().unwrap().to_lowercase().to_uppercase())
        {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(())
    }
}

impl Disk for Stick {
    fn free(&self, _: &Path) -> Option<u64> {
        None
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.check(to)?;
        Plain.rename(from, to)
    }
    fn local_time(&self, _: LocalTime) -> Option<i64> {
        None
    }
    fn make_file(&self, at: &Path, mode: u32) -> io::Result<File> {
        self.check(at)?;
        Plain.make_file(at, mode)
    }
    fn make_folder(&self, at: &Path, mode: u32) -> io::Result<()> {
        self.check(at)?;
        Plain.make_folder(at, mode)
    }
}

#[test]
fn big_and_small_letters_on_a_stick() {
    let items = [
        Item::file("A.txt", b"1"),
        Item::file("a.txt", b"2"),
        Item::file("Photos/x", b"3"),
        Item::file("photos/x", b"4"),
    ];
    let place = Place::new();
    let to = take_on(&Maker::of(items.clone()), &place, &Stick::default()).unwrap();
    let names: Vec<_> = tree(&to).into_keys().collect();
    let want = [
        "A.txt",
        "Photos",
        "Photos/x",
        "a (2).txt",
        "photos (2)",
        "photos (2)/x",
    ];
    assert_eq!(names, want);
    // On this computer's own disk, whichever kind it is, all four are there.
    let files = taken(items).into_values().flatten().collect::<Vec<_>>();
    assert_eq!(files.len(), 4);
}

#[test]
fn equal_names_cost_about_one_try_each() {
    let n = 20_000;
    let items = (0..n).map(|i| match i % 4 {
        0 => Item::stored("a.txt", b""),
        1 => Item::stored("A (7).TXT", b""),
        2 => Item::stored("a (2).txt", b""),
        _ => Item::stored(format!("{}{i}", "n".repeat(250)), b""),
    });
    let (place, stick) = (Place::new(), Stick::default());
    let to = take_on(&Maker::of(items), &place, &stick).unwrap();
    assert_eq!(fs::read_dir(to).unwrap().count(), n);
    assert!(stick.tries.get() < 3 * n, "{}", stick.tries.get());
    // `s` and the old `ſ` have the same big letter, `k` and the sign for
    // Kelvin the same small one: 1,024 names that are all one on a stick.
    for (a, b) in [('s', 'ſ'), ('k', '\u{212A}')] {
        let items = (0..1_024u32).map(|i| {
            let letter = |bit: u32| if i >> bit & 1 == 0 { a } else { b };
            Item::stored((0..10).map(letter).collect::<String>(), b"")
        });
        let (place, stick) = (Place::new(), Stick::default());
        take_on(&Maker::of(items), &place, &stick).unwrap();
        assert!(stick.tries.get() < 3 * 1_024, "{}", stick.tries.get());
    }
}

#[test]
fn a_name_the_disk_refuses_is_cleaned() {
    let place = Place::new();
    let items = [
        Item::file("12:30?.txt", b"1"),
        Item::file("12_30_.txt", b"2"),
        Item::file("what? /a*b", b"3"),
        Item::file("fine.txt", b"4"),
        // Cut to 140 letters, these end with a space and with a dot.
        Item::file(format!(":{} {}", "s".repeat(138), "x".repeat(40)), b"5"),
        Item::file(format!(":{}.{}", "t".repeat(138), "x".repeat(40)), b"6"),
    ];
    let zip = Maker::of(items);
    let mut zip = Cursor::new(zip.bytes());
    let to = take_from(&mut zip, "Goa: 1?", &place, &Stick::default(), &mut |_| {
        true
    })
    .unwrap();
    assert_eq!(to, place.dest.join("Goa_ 1_"));
    let names: Vec<_> = tree(&to).into_keys().collect();
    let [space, dot] = ["s", "t"].map(|letter| format!("_{}", letter.repeat(138)));
    let want = [
        "12_30_ (2).txt",
        "12_30_.txt",
        space.as_str(),
        dot.as_str(),
        "fine.txt",
        "what_",
        "what_/a_b",
    ];
    assert_eq!(names, want);
}

/// What this person's settings take away from new files.
fn mask(place: &Place) -> u32 {
    use std::os::unix::fs::OpenOptionsExt;
    let probe = place.dest.join("probe");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o777)
        .open(&probe)
        .unwrap();
    let mode = fs::metadata(&probe).unwrap().permissions().mode() & 0o777;
    fs::remove_file(probe).unwrap();
    0o777 & !mode
}

#[test]
fn a_program_stays_one_without_extra_rights() {
    let place = Place::new();
    let mask = mask(&place);
    let file = |name: &str, mode| Item::file(name, b"#!").mode(mode);
    let zip = Maker::of([
        file("setuid", 0o104755),
        file("setgid and sticky", 0o103777),
        file("read only", 0o100444),
        file("nothing", 0o100000),
        file("from windows", 0),
        Item::folder("d/").mode(0o047000),
        Item::folder("w/").mode(0),
    ]);
    let to = take_on(&zip, &place, &Plain).unwrap();
    for (name, want) in [
        ("setuid", 0o755),
        ("setgid and sticky", 0o777),
        ("read only", 0o644),
        ("nothing", 0o600),
        ("from windows", 0o666),
        ("d", 0o700),
        ("w", 0o777),
    ] {
        let mode = fs::metadata(to.join(name)).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, want & !mask, "{name} {mode:o}");
    }
}

#[test]
fn a_folder_that_cannot_be_written_says_so() {
    let place = Place::new();
    let closed = fs::Permissions::from_mode(0o500);
    fs::set_permissions(&place.dest, closed).unwrap();
    if File::create(place.dest.join("probe")).is_ok() {
        return; // this is root, whom nothing stops
    }
    let e = take_on(&Maker::of([Item::file("a", b"a")]), &place, &Plain);
    assert_eq!(kind(e.unwrap_err()), io::ErrorKind::PermissionDenied);
    assert!(place.is_empty());
    let gone = Place {
        dest: place.dest.join("gone"),
        ..Place::new()
    };
    let e = take_on(&Maker::of([Item::file("a", b"a")]), &gone, &Plain);
    assert_eq!(kind(e.unwrap_err()), io::ErrorKind::NotFound);
}

// ---------------------------------------------------------------------- room

#[test]
fn it_has_to_fit() {
    const GB: u64 = 1_000_000_000;
    let of = |size: u64| plan([Item::file("a", b"").says(size)]);
    let words = |p: &Plan, free, own| p.fits(Some(free), own).err().map(|e| e.words().unwrap());
    // Whole blocks of 4,096 bytes.
    let p = of(10_000);
    assert_eq!(words(&p, 12_288, false), None);
    assert_eq!(
        words(&p, 12_287, false).unwrap(),
        "This zip needs 12 KB, and only 12 KB is free there."
    );
    assert_eq!(
        words(&of(40 * GB), 12 * GB, true).unwrap(),
        "This zip needs 40 GB, and only 12 GB is free there."
    );
    // Over 100 MB, the computer's own disk keeps 1 GB; a stick needn't.
    let p = of(101_000_000);
    let needed = 101_000_000u64.div_ceil(4096) * 4096;
    assert_eq!(words(&p, needed + GB, true), None);
    assert_eq!(
        words(&p, needed + GB - 1, true).unwrap(),
        "This zip needs 101 MB, which would leave less than 1 GB free on this computer."
    );
    assert_eq!(words(&p, needed, false), None);
    let small = of(99_000_000);
    assert_eq!(words(&small, 100_000_000, true), None);
    // Sizes made up so that their sum comes out small.
    let trick = plan([
        Item::file("a", b"").says(1 << 63),
        Item::file("b", b"").says(1 << 63),
    ]);
    for free in [None, Some(0), Some(u64::MAX)] {
        let e = trick.fits(free, false).unwrap_err();
        let want = "This zip needs more room than any disk has.";
        assert_eq!(e.words().unwrap(), want);
    }
    // A disk that doesn't say is tried.
    assert!(p.fits(None, true).is_ok());
}

#[test]
fn the_question() {
    let of = |size: u64| plan([Item::file("a", b"").says(size)]);
    assert_eq!(
        of(40_000_000_000).question(2_000_000).unwrap(),
        "This 2 MB zip holds 40 GB. Extract it anyway?"
    );
    assert_eq!(of(1_000_000_000).question(1_000), None);
    assert!(of(1_000_000_001).question(1_000).is_some());
    assert_eq!(of(2_000_000_000).question(20_000_000), None);
    assert!(of(2_000_000_001).question(20_000_000).is_some());
}

/// A disk that other programs fill while a job runs.
struct Filling(Cell<u64>);

impl Disk for Filling {
    fn free(&self, _: &Path) -> Option<u64> {
        let free = self.0.get();
        self.0.set(free / 1_000);
        Some(free)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        Plain.rename(from, to)
    }
    fn local_time(&self, _: LocalTime) -> Option<i64> {
        None
    }
}

#[test]
fn room_is_checked_while_writing() {
    // In the middle of one long file, and between many small ones.
    let long = Maker::of([Item::file("film", &vec![0; 80_000_000])]);
    let many = Maker::of((0..1_000).map(|i| Item::stored(format!("{i}"), &[1; 100])));
    for zip in [long, many] {
        let place = Place::new();
        let disk = Filling(Cell::new(10_000_000_000));
        let e = take_on(&zip, &place, &disk);
        assert_eq!(kind(e.unwrap_err()), io::ErrorKind::StorageFull);
        assert!(place.is_empty());
        assert!(disk.0.get() < 10_000_000_000);
    }
}

/// A disk whose files take no bytes.
#[cfg(target_os = "linux")]
struct Broken(fn() -> File);

#[cfg(target_os = "linux")]
impl Disk for Broken {
    fn free(&self, _: &Path) -> Option<u64> {
        None
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        Plain.rename(from, to)
    }
    fn local_time(&self, _: LocalTime) -> Option<i64> {
        None
    }
    fn make_file(&self, at: &Path, _: u32) -> io::Result<File> {
        File::create(at)?;
        Ok((self.0)())
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_leaves_nothing() {
    let full = Broken(|| OpenOptions::new().write(true).open("/dev/full").unwrap());
    let place = Place::new();
    let e = take_on(&Maker::of([Item::file("a", b"a")]), &place, &full);
    assert_eq!(kind(e.unwrap_err()), io::ErrorKind::StorageFull);
    assert!(place.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_the_disk_cannot_hold_says_so() {
    // The end of the longest file this disk takes: one more byte is too many.
    let end = Broken(|| {
        let mut f = tempfile::tempfile().unwrap();
        for longest in [i64::MAX as u64, 17_592_186_040_320] {
            if f.seek(SeekFrom::Start(longest)).is_ok() {
                break;
            }
        }
        f
    });
    let place = Place::new();
    let e = take_on(&Maker::of([Item::file("a", b"a")]), &place, &end);
    assert_eq!(kind(e.unwrap_err()), io::ErrorKind::FileTooLarge);
    assert!(place.is_empty());
}

// -------------------------------------------------------------------- cancel

#[test]
fn cancel_leaves_nothing() {
    let many = Maker::of((0..3).map(|i| Item::file(format!("d{i}/{i}.txt"), b"x")));
    let long = Maker::of([Item::file("film", &vec![0; 50_000_000])]);
    type GoOn = fn(Progress) -> bool;
    let stop: [(&Maker, GoOn); 3] = [
        (&many, |p| p.files < 1),
        (&long, |p| p.bytes < 20_000_000),
        (&many, |_| false),
    ];
    for (zip, go_on) in stop {
        let place = Place::new();
        let mut last = Progress::default();
        let mut tick = |p| {
            last = p;
            go_on(p)
        };
        let mut bytes = Cursor::new(zip.bytes());
        let e = take_from(&mut bytes, "x", &place, &Plain, &mut tick);
        assert!(matches!(e, Err(ZipError::Stopped)), "{e:?}");
        assert!(place.is_empty());
        place.others_unchanged();
        // At once, not at the end of the file.
        assert!(last.bytes < 20_200_000, "{last:?}");
    }
}

/// Two million bytes of nothing: 400,000 empty pieces, and the last one.
#[test]
fn a_file_that_gives_nothing_out_can_be_stopped() {
    let mut packed = [0, 0, 0, 0xFF, 0xFF].repeat(400_000);
    packed.extend([1, 0, 0, 0xFF, 0xFF]);
    let item = Item {
        says_packed: packed.len() as u64,
        packed,
        method: 8,
        ..Item::stored("a", b"")
    };
    let zip = Maker::of([item]).bytes();
    let take = |most: u32| {
        let place = Place::new();
        let mut zip = Sparse::new(zip.len() as u64, vec![(0, zip.clone())]);
        let mut asked = 0;
        let done = take_from(&mut zip, "x", &place, &Plain, &mut |_| {
            asked += 1;
            asked <= most
        });
        place.others_unchanged();
        (done.map(drop), place.all().len(), zip.read.get())
    };
    let (done, there, _) = take(u32::MAX);
    assert!(matches!((&done, there), (Ok(()), 2)), "{done:?} {there}");
    let (done, there, read) = take(3);
    assert!(
        matches!((&done, there), (Err(ZipError::Stopped), 0)),
        "{done:?} {there}"
    );
    // At once, not at its end.
    assert!(read < 500_000, "{read}");
}

// ------------------------------------------------------- zips made elsewhere

#[test]
fn a_file_at_five_gigabytes_comes_out() {
    let at = 5_000_000_000;
    let a = Item::file("a.txt", b"far away");
    let list = a.entry(at);
    let list_at = at + 1_000;
    let maker = Maker {
        big: true,
        ..Maker::default()
    };
    let end = maker.end(list_at, list.len() as u64, 1);
    let mut zip = Sparse::new(
        list_at + (list.len() + end.len()) as u64,
        vec![
            (at, [a.head(), a.packed.clone()].concat()),
            (list_at, [list, end].concat()),
        ],
    );
    let place = Place::new();
    let to = take_from(&mut zip, "x", &place, &Plain, &mut |_| true).unwrap();
    assert_eq!(fs::read(to.join("a.txt")).unwrap(), b"far away");
}

/// Takes out one of tests/data/zips, whose README says what made it.
fn sample(name: &str) -> (Place, PathBuf) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/zips");
    let mut zip = File::open(data.join(name)).unwrap();
    let place = Place::new();
    let to = take_from(&mut zip, "sample", &place, &Plain, &mut |_| true).unwrap();
    (place, to)
}

#[test]
fn zips_from_a_mac_windows_and_linux() {
    let file = |bytes: &str| Some(bytes.as_bytes().to_vec());
    let all = BTreeMap::from([
        ("notes.txt", file("Bring the blue towel.\n")),
        ("day 1", None),
        ("day 1/beach.txt", file(&"Sand everywhere.\n".repeat(200))),
        ("day 1/படங்கள்.txt", file("Photos\n")),
        ("empty", None),
    ]);
    let mut linux = all.clone();
    linux.insert("hello.sh", file("#!/bin/sh\necho hello\n"));
    linux.insert(".hidden", file("hidden\n"));
    for (zip, want) in [
        ("mac.zip", all.clone()),
        ("linux.zip", linux),
        ("powershell.zip", all),
    ] {
        let (place, to) = sample(zip);
        assert_eq!(to, place.dest.join("Goa trip"), "{zip}");
        let got = tree(&to);
        let got: BTreeMap<_, _> = got.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        assert_eq!(got, want, "{zip}");
        for name in want.iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k) {
            // 2025-07-14 09:30:20
            let at = fs::metadata(to.join(name)).unwrap().mtime();
            assert_eq!(at, 1_752_485_420, "{zip} {name}");
        }
        let mode = |name: &str| fs::metadata(to.join(name)).unwrap().permissions().mode();
        if zip == "linux.zip" {
            assert_eq!(mode("hello.sh") & 0o700, 0o700);
            assert_eq!(mode(".hidden") & 0o777, 0o600);
        }
    }
}

#[test]
fn deflate64_comes_out() {
    let one: String = (1..=9_000).map(|i| format!("{i}\n")).collect();
    let (_place, to) = sample("deflate64.zip");
    let got = fs::read_to_string(to.join("far.txt")).unwrap();
    assert!(got == one.repeat(3), "{} bytes", got.len());
}

#[test]
fn a_deflate64_file_that_ends_early_is_damage() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/zips");
    let whole = fs::read(data.join("deflate64.zip")).unwrap();
    // The bytes of `far.txt`, the one file in it.
    let packed = &whole[37..10_039];
    let first = |n: usize| Item {
        packed: packed[..n].to_vec(),
        says_packed: n as u64,
        method: 9,
        crc: 0xC94D_9E6F,
        ..Item::stored("far.txt", b"").says(131_679)
    };
    assert_eq!(taken([first(packed.len())]).len(), 1);
    for n in [0, 1, 100, 5_000, 9_000] {
        let place = Place::new();
        let e = take_on(&Maker::of([first(n)]), &place, &Plain);
        assert!(matches!(e, Err(ZipError::Damaged)), "{n} {e:?}");
        assert!(place.is_empty());
    }
}

/// The library that unpacks it is a small one: whatever it is given, it has to
/// come back with an answer.
#[test]
fn damaged_deflate64_leaves_nothing() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/zips");
    let whole = fs::read(data.join("deflate64.zip")).unwrap();
    let mut dice = Dice(20_261_218);
    let mut refused = 0;
    for round in 0..600 {
        let mut zip = whole.clone();
        for _ in 0..=dice.below(4) {
            let at = dice.below(zip.len());
            zip[at] = dice.below(256) as u8;
        }
        let place = Place::new();
        let mut bytes = Cursor::new(zip);
        let done = take_from(&mut bytes, "x", &place, &Plain, &mut |_| true);
        place.others_unchanged();
        assert_eq!(done.is_err(), place.is_empty(), "{round}");
        refused += usize::from(done.is_err());
    }
    assert!(refused > 400, "{refused}");
}

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn path(&mut self) -> String {
        const PARTS: [&str; 22] = [
            "a",
            "a",
            "A",
            "b",
            "b",
            "a.txt",
            "a.txt",
            "a (2).txt",
            "",
            ".",
            "...",
            "..",
            "C:",
            "c:d",
            "\u{202e}gpj.exe",
            "new\nline",
            "nul\0",
            "__MACOSX",
            ".DS_Store",
            ".profile",
            "\u{0BAA}\u{0B9F}\u{0BAE}\u{0BCD}",
            "long",
        ];
        let mut path = String::new();
        for _ in 0..=self.below(4) {
            match PARTS[self.below(PARTS.len())] {
                "long" => path += &"l".repeat(self.below(400)),
                part => path += part,
            }
            path += ["/", "/", "/", "\\"][self.below(4)];
        }
        if self.below(5) > 0 {
            path.pop();
        }
        path
    }

    fn item(&mut self) -> Item {
        let path = self.path();
        let bytes = vec![b'x'; self.below(3_000)];
        let item = match self.below(12) {
            0 => Item::link(&path, "../../beside/keep.txt"),
            1 => Item::folder(&path),
            2 => Item::stored(&path, b"").mode(0o020666),
            3..6 => Item::stored(&path, &bytes),
            _ => Item::file(&path, &bytes),
        };
        match self.below(10) {
            0 => item.flags(0),
            1 => item.says(self.0),
            2 => item.mode(0),
            _ => item,
        }
    }
}

#[test]
fn thousands_of_random_zips() {
    let mut dice = Dice(20_261_217);
    let (mut fine, mut refused) = (0, 0);
    for round in 0..4_000 {
        let place = Place::new();
        let items: Vec<_> = (0..=dice.below(5)).map(|_| dice.item()).collect();
        let mut zip = Maker::of(items).bytes();
        // Every other one gets some of its bytes changed, or is cut.
        if round % 2 == 1 {
            for _ in 0..=dice.below(4) {
                let at = dice.below(zip.len());
                zip[at] = dice.below(256) as u8;
            }
            if dice.below(8) == 0 {
                zip.truncate(dice.below(zip.len()));
            }
        }
        let mut bytes = Cursor::new(zip);
        let done = take_from(&mut bytes, "x", &place, &Plain, &mut |_| true);
        place.others_unchanged();
        let there = fs::read_dir(&place.dest).unwrap().count();
        match done {
            Ok(to) => {
                assert_eq!((there, to.parent()), (1, Some(&*place.dest)), "{round}");
                fine += 1;
            }
            Err(e) => {
                assert_eq!(there, 0, "{round} {e:?}");
                refused += 1;
            }
        }
    }
    assert!(fine > 800 && refused > 800, "{fine} {refused}");
}

/// The most memory this program has used, in MB.
#[cfg(target_os = "linux")]
fn most_memory() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    let kb = line.split_whitespace().nth(1).unwrap();
    kb.parse::<u64>().unwrap() / 1_000
}

/// Alone, as it writes 5 GB and measures the memory of the whole program:
/// `cargo test -p pikko-apps-core --test zips -- --ignored over_four`
#[cfg(target_os = "linux")]
#[test]
#[ignore = "writes 5 GB"]
fn over_four_gigabytes_in_little_memory() {
    const SIZE: u64 = 5_000_000_000;
    let mut zeros = crc32fast::Hasher::new();
    let mb = vec![0u8; 1_000_000];
    for _ in 0..SIZE / 1_000_000 {
        zeros.update(&mb);
    }
    let film = Item {
        crc: zeros.finalize(),
        says_packed: SIZE,
        ..Item::stored("film.mp4", b"").says(SIZE)
    };
    let small = Item::file("after it.txt", b"still here");
    let (film_end, list_at) = (SIZE + 1_000, SIZE + 2_000);
    let list = [film.entry(0), small.entry(film_end)].concat();
    let maker = Maker {
        big: true,
        ..Maker::default()
    };
    let end = maker.end(list_at, list.len() as u64, 2);
    let mut zip = Sparse::new(
        list_at + (list.len() + end.len()) as u64,
        vec![
            (0, film.head()),
            (film_end, [small.head(), small.packed.clone()].concat()),
            (list_at, [list, end].concat()),
        ],
    );
    let place = Place::new();
    let to = take_from(&mut zip, "x", &place, &Plain, &mut |_| true).unwrap();
    assert_eq!(fs::metadata(to.join("film.mp4")).unwrap().len(), SIZE);
    assert_eq!(fs::read(to.join("after it.txt")).unwrap(), b"still here");
    let used = most_memory();
    println!("5 GB: {used} MB of memory");
    assert!(used < 50, "{used} MB");
}

/// The zip that takes the most memory of all that are allowed: the bytes of
/// the zip itself are not counted, as Files never has them in memory.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "measures the whole program"]
fn the_longest_list_in_little_memory() {
    let path = tempfile::NamedTempFile::new().unwrap();
    {
        use std::io::Write;
        let mut out = io::BufWriter::new(path.as_file());
        let (mut at, mut len) = (0, 0);
        let mut list = tempfile::tempfile().unwrap();
        let mut to_list = io::BufWriter::new(&mut list);
        for i in 0..100_000 {
            let i = Item::stored(format!("{i:0>255}"), b"");
            let entry = i.entry(at);
            let head = i.head();
            to_list.write_all(&entry).unwrap();
            out.write_all(&head).unwrap();
            at += head.len() as u64;
            len += entry.len() as u64;
        }
        to_list.flush().unwrap();
        drop(to_list);
        list.seek(SeekFrom::Start(0)).unwrap();
        io::copy(&mut list, &mut out).unwrap();
        out.write_all(&Maker::default().end(at, len, 100_000))
            .unwrap();
        out.flush().unwrap();
    }
    let before = most_memory();
    let place = Place::new();
    let mut zip = File::open(path.path()).unwrap();
    let to = take_from(&mut zip, "x", &place, &Plain, &mut |_| true).unwrap();
    assert_eq!(fs::read_dir(to).unwrap().count(), 100_000);
    let used = most_memory();
    println!("100,000 long names: {used} MB of memory ({before} MB before)");
    assert!(used < 50, "{used} MB");
}
