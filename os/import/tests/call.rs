//! The calls the first-start screen makes.

use pikko_import::drives::{Candidate, Opened, worth_opening};
use pikko_import::{Dirs, ImportCall, ImportReply, Machine, handle_call};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// A machine whose drive opening is recorded and whose mounts are given.
struct Fake {
    mounts: String,
    asked: RefCell<Vec<bool>>,
    locked: u32,
}

impl Machine for Fake {
    fn mounts(&self) -> String {
        self.mounts.clone()
    }
    fn open_drives(&self, ask: bool) -> Opened {
        self.asked.borrow_mut().push(ask);
        Opened {
            opened: 1,
            locked: self.locked,
            failed: 0,
        }
    }
}

fn dirs(base: &Path) -> Dirs {
    Dirs {
        home: base.join("home"),
        state: base.join("state"),
    }
}

#[test]
fn find_never_asks_for_a_password_and_find_asking_may() {
    let dir = tempfile::tempdir().unwrap();
    let m = Fake {
        mounts: String::new(),
        asked: RefCell::new(vec![]),
        locked: 1,
    };
    let exe = PathBuf::from("/nonexistent");
    match handle_call(ImportCall::Find, &dirs(dir.path()), &m, &exe) {
        ImportReply::Found { bundles, locked } => {
            assert!(bundles.is_empty());
            assert_eq!(locked, 1);
        }
        r => panic!("{r:?}"),
    }
    handle_call(ImportCall::FindAsking, &dirs(dir.path()), &m, &exe);
    assert_eq!(*m.asked.borrow(), vec![false, true]);
}

#[test]
fn calls_from_the_page_are_only_the_known_ones() {
    for ok in [
        r#""Find""#,
        r#""FindAsking""#,
        r#""Status""#,
        r#"{"Run":{"token":"ab"}}"#,
    ] {
        assert!(serde_json::from_str::<ImportCall>(ok).is_ok(), "{ok}");
    }
    for bad in [
        r#"{"Run":{"token":"ab","bundle":"/etc"}}"#,
        r#"{"Run":{"path":"/"}}"#,
        r#""Delete""#,
    ] {
        assert!(serde_json::from_str::<ImportCall>(bad).is_err(), "{bad}");
    }
}

#[test]
fn run_with_an_unknown_token_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let m = Fake {
        mounts: String::new(),
        asked: RefCell::new(vec![]),
        locked: 0,
    };
    let r = handle_call(
        ImportCall::Run {
            token: "nope".into(),
        },
        &dirs(dir.path()),
        &m,
        Path::new("/nonexistent"),
    );
    assert!(matches!(r, ImportReply::NotFound));
    // The mount table is only read: drives are not opened for a run.
    assert!(m.asked.borrow().is_empty());
}

fn c(id_type: &str, part: Option<&str>) -> Candidate {
    Candidate {
        id_usage: "filesystem".into(),
        id_type: id_type.into(),
        hint_ignore: false,
        part_type: part.map(String::from),
        mounted: false,
        has_filesystem: true,
    }
}

#[test]
fn only_windows_and_stick_file_systems_are_opened() {
    assert!(worth_opening(&c(
        "ntfs",
        Some("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7")
    )));
    assert!(worth_opening(&c("exfat", None)));
    assert!(worth_opening(&c("vfat", Some("0x0c"))));
    // Linux, Mac and encrypted drives are not touched.
    for t in ["ext4", "btrfs", "apfs", "crypto_LUKS", "BitLocker", "swap"] {
        assert!(!worth_opening(&c(t, None)), "{t}");
    }
}

#[test]
fn start_up_and_recovery_partitions_are_never_opened() {
    assert!(!worth_opening(&c(
        "vfat",
        Some("C12A7328-F81F-11D2-BA4B-00A0C93EC93B")
    )));
    assert!(!worth_opening(&c(
        "ntfs",
        Some("de94bba4-06d1-4d40-a16a-bfd50179d6ac")
    )));
    assert!(!worth_opening(&c("vfat", Some("0xef"))));
    assert!(!worth_opening(&c("ntfs", Some("0x27"))));
}

#[test]
fn open_or_hidden_drives_are_left_as_they_are() {
    let mut x = c("ntfs", None);
    x.mounted = true;
    assert!(!worth_opening(&x));
    let mut y = c("ntfs", None);
    y.hint_ignore = true;
    assert!(!worth_opening(&y));
    let mut z = c("ntfs", None);
    z.has_filesystem = false;
    assert!(!worth_opening(&z));
}
