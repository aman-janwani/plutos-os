//! The first-start import, end to end on a bundle made in a temporary folder.

use pikko_import::{BUNDLE_NAMES, Dirs, find_bundles_at, run_import};
use pikko_migrate::checksums::{Checksums, hash_file};
use pikko_migrate::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const TAKEN: u64 = 981_158_400; // 3 Feb 2001

struct Bundle {
    root: PathBuf,
    sums: Checksums,
    items: Vec<Item>,
}

impl Bundle {
    fn new(root: &Path) -> Bundle {
        fs::create_dir_all(root).unwrap();
        Bundle {
            root: root.into(),
            sums: Checksums::new(),
            items: vec![],
        }
    }

    fn file(&mut self, rel: &str, bytes: &[u8]) -> &mut Self {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(TAKEN);
        fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(t)
            .unwrap();
        self.sums.insert(rel, hash_file(&p).unwrap()).unwrap();
        self
    }

    fn folder(&mut self, kind: FolderKind) -> &mut Self {
        self.items.push(Item::Folder {
            kind,
            rel: format!("files/{kind:?}"),
            bytes: 0,
            files: 0,
        });
        self
    }

    fn finish(&self, with_sums: bool) {
        if with_sums {
            self.sums.save(&self.root.join(CHECKSUMS_FILE)).unwrap();
        }
        Manifest {
            version: MANIFEST_VERSION,
            created_unix: 1_790_000_000,
            windows_user: "Asha".into(),
            items: self.items.clone(),
            programs: vec![],
            checksums: with_sums.then(|| CHECKSUMS_FILE.into()),
        }
        .save(&self.root.join("manifest.json"))
        .unwrap();
    }
}

struct Home {
    _dir: tempfile::TempDir,
    dirs: Dirs,
    bundle: PathBuf,
}

fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs {
        home: dir.path().join("home/asha"),
        state: dir.path().join("state"),
    };
    fs::create_dir_all(&dirs.home).unwrap();
    let bundle = dir.path().join("media/asha/USB/PlutosBundle");
    Home {
        _dir: dir,
        dirs,
        bundle,
    }
}

fn import(h: &Home) -> (pikko_import::Status, Vec<Value>) {
    let mut events = vec![];
    let mut wifi = |_: &pikko_import::wifi::Settings| -> Result<(), String> { Ok(()) };
    let st = run_import(&h.bundle, &h.dirs, "asha", &mut wifi, &mut |v| {
        events.push(v)
    })
    .unwrap();
    (st, events)
}

fn photos(h: &Home) -> Bundle {
    let mut b = Bundle::new(&h.bundle);
    b.folder(FolderKind::Pictures)
        .folder(FolderKind::Documents)
        .file("files/Pictures/2001/beach.jpg", b"beach")
        .file("files/Pictures/Ünïcode 写真.png", b"png")
        .file("files/Documents/tax 2025.pdf", b"pdf");
    b
}

#[test]
fn files_and_photos_arrive_whole_with_their_dates() {
    let h = home();
    photos(&h).finish(true);
    let (st, _) = import(&h);
    assert_eq!(st.state, "done");
    assert!(st.skipped.is_empty(), "{:?}", st.skipped);
    assert_eq!(st.done_files, 3);
    let beach = h.dirs.home.join("Pictures/2001/beach.jpg");
    assert_eq!(fs::read(&beach).unwrap(), b"beach");
    assert_eq!(
        fs::read(h.dirs.home.join("Pictures/Ünïcode 写真.png")).unwrap(),
        b"png"
    );
    assert_eq!(
        fs::read(h.dirs.home.join("Documents/tax 2025.pdf")).unwrap(),
        b"pdf"
    );
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(TAKEN);
    assert_eq!(fs::metadata(&beach).unwrap().modified().unwrap(), t);
    // No temporary files are left behind.
    for e in walk(&h.dirs.home) {
        assert!(!e.to_string_lossy().contains(".pikko-import-"), "{e:?}");
    }
}

#[test]
fn clash_is_renamed_never_overwritten() {
    let h = home();
    photos(&h).finish(true);
    let mine = h.dirs.home.join("Documents/tax 2025.pdf");
    fs::create_dir_all(mine.parent().unwrap()).unwrap();
    fs::write(&mine, b"my own newer copy").unwrap();
    let (st, _) = import(&h);
    assert_eq!(fs::read(&mine).unwrap(), b"my own newer copy");
    assert_eq!(
        fs::read(h.dirs.home.join("Documents/tax 2025 (from Windows).pdf")).unwrap(),
        b"pdf"
    );
    assert_eq!(st.renamed, 1);
}

#[test]
fn home_checksums_of_existing_files_unchanged() {
    let h = home();
    photos(&h).finish(true);
    let other = h.dirs.home.join("Pictures/kept.jpg");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, b"kept").unwrap();
    let before: Vec<_> = walk(&h.dirs.home)
        .iter()
        .map(|p| (p.clone(), hash_file(p).unwrap()))
        .collect();
    import(&h);
    for (p, sum) in before {
        assert_eq!(hash_file(&p).unwrap(), sum, "{p:?} changed");
    }
}

#[test]
fn interrupted_copy_resumes_without_duplicates() {
    let h = home();
    photos(&h).finish(true);
    import(&h);
    // A second run (as after a restart) places nothing twice.
    let (st, events) = import(&h);
    assert_eq!(st.done_files, 3);
    assert_eq!(st.renamed, 0);
    assert!(
        !events.iter().any(|e| e["event"] == "file"),
        "copied again: {events:?}"
    );
    assert!(
        !h.dirs
            .home
            .join("Pictures/2001/beach (from Windows).jpg")
            .exists()
    );
    // Even with the progress notes lost, the same bytes are recognised, not duplicated.
    fs::remove_file(h.dirs.state.join("journal.jsonl")).unwrap();
    let (st, _) = import(&h);
    assert_eq!(st.renamed, 0);
    assert!(
        !h.dirs
            .home
            .join("Pictures/2001/beach (from Windows).jpg")
            .exists()
    );
}

#[test]
fn a_damaged_file_is_left_out_and_reported() {
    let h = home();
    photos(&h).finish(true);
    // One photo changes after the list was made (a bad stick, say).
    fs::write(h.bundle.join("files/Pictures/2001/beach.jpg"), b"BEACH").unwrap();
    let (st, _) = import(&h);
    assert!(!h.dirs.home.join("Pictures/2001/beach.jpg").exists());
    assert!(
        st.skipped
            .iter()
            .any(|s| s.what == "beach.jpg" && s.reason.contains("damaged")),
        "{:?}",
        st.skipped
    );
    // The others still came.
    assert!(h.dirs.home.join("Documents/tax 2025.pdf").exists());
    assert_eq!(st.state, "done");
}

#[test]
fn a_file_added_to_the_bundle_later_is_not_brought() {
    let h = home();
    photos(&h).finish(true);
    fs::write(h.bundle.join("files/Documents/added.exe"), b"MZ").unwrap();
    let (st, _) = import(&h);
    assert!(!h.dirs.home.join("Documents/added.exe").exists());
    assert!(st.skipped.iter().any(|s| s.what.ends_with("added.exe")));
}

#[test]
fn a_damaged_checksum_list_stops_before_anything_is_copied() {
    let h = home();
    photos(&h).finish(true);
    fs::write(h.bundle.join(CHECKSUMS_FILE), "not a list\n").unwrap();
    let mut wifi = |_: &pikko_import::wifi::Settings| -> Result<(), String> { Ok(()) };
    let r = run_import(&h.bundle, &h.dirs, "asha", &mut wifi, &mut |_| {});
    assert!(r.is_err());
    assert!(walk(&h.dirs.home).is_empty());
}

#[test]
fn older_bundles_without_a_list_still_import() {
    let h = home();
    photos(&h).finish(false);
    let (st, _) = import(&h);
    assert_eq!(st.done_files, 3);
    assert!(st.skipped.is_empty());
}

#[test]
fn forbidden_files_in_a_bundle_are_skipped_and_reported() {
    let h = home();
    let mut b = photos(&h);
    b.file("files/Documents/Chrome/Login Data", b"secret");
    b.finish(true);
    let (st, _) = import(&h);
    assert!(!h.dirs.home.join("Documents/Chrome/Login Data").exists());
    assert!(st.skipped.iter().any(|s| s.reason.contains("passwords")));
}

#[test]
fn both_bundle_names_are_found_on_mounted_drives() {
    let dir = tempfile::tempdir().unwrap();
    let usb = dir.path().join("USB");
    let win = dir.path().join("Windows");
    for root in [
        usb.join(BUNDLE_NAMES[0]),
        win.join("Users/asha/Desktop").join(BUNDLE_NAMES[1]),
    ] {
        let mut b = Bundle::new(&root);
        b.folder(FolderKind::Pictures)
            .file("files/Pictures/a.jpg", b"a");
        b.finish(true);
    }
    // A folder with the name but no finished manifest is not offered.
    fs::create_dir_all(dir.path().join("Other").join(BUNDLE_NAMES[0])).unwrap();
    let found = find_bundles_at(&[usb.clone(), win.clone(), dir.path().join("Other")]);
    let paths: Vec<_> = found.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(
        paths,
        vec![
            usb.join("PlutosBundle"),
            win.join("Users/asha/Desktop/PikkoBundle")
        ]
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}
