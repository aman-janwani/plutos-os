use pikko_migrate::checksums::{self, Checksums, LEFT_OUT_FILE, copy_checked, hash_file, safe_rel};
use pikko_migrate::*;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

fn manifest_with_sums() -> Manifest {
    Manifest {
        version: MANIFEST_VERSION,
        created_unix: 1_790_000_000,
        windows_user: "Asha".into(),
        items: vec![Item::Folder {
            kind: FolderKind::Pictures,
            rel: "files/Pictures".into(),
            bytes: 3,
            files: 1,
        }],
        programs: vec![],
        checksums: Some(CHECKSUMS_FILE.into()),
    }
}

/// A bundle with one photo, its list and its manifest.
fn bundle(root: &Path) -> Manifest {
    put(root, "files/Pictures/beach.jpg", b"jpg");
    let mut c = Checksums::new();
    c.insert(
        "files/Pictures/beach.jpg",
        hash_file(&root.join("files/Pictures/beach.jpg")).unwrap(),
    )
    .unwrap();
    c.save(&root.join(CHECKSUMS_FILE)).unwrap();
    let m = manifest_with_sums();
    m.save(&root.join("manifest.json")).unwrap();
    m
}

#[test]
fn list_round_trips_in_sha256sum_layout() {
    let mut c = Checksums::new();
    c.insert("files/Documents/a b.txt", [1; 32]).unwrap();
    c.insert("files/Pictures/Ünïcode 写真.jpg", [0xab; 32])
        .unwrap();
    let text = c.render();
    // `<64 hex>  <path>`, sorted, one per line: what `sha256sum -c` reads.
    let first = text.lines().next().unwrap();
    assert_eq!(&first[..64], &"01".repeat(32));
    assert_eq!(&first[64..], "  files/Documents/a b.txt");
    assert_eq!(Checksums::parse(&text).unwrap(), c);
}

#[test]
fn damaged_lists_are_refused() {
    let good = format!("{}  files/a.txt\n", "00".repeat(32));
    assert!(Checksums::parse(&good).is_ok());
    for bad in [
        format!("{}  ../outside.txt\n", "00".repeat(32)),
        format!("{}  /etc/passwd\n", "00".repeat(32)),
        format!("{}  C:/x.txt\n", "00".repeat(32)),
        format!("{} files/one-space.txt\n", "00".repeat(32)),
        format!("{}  files/short.txt\n", "00".repeat(31)),
        format!(
            "{}  files/a.txt\n{}  files/a.txt\n",
            "00".repeat(32),
            "11".repeat(32)
        ),
        format!("{}  files/not-hex.txt\n", "zz".repeat(32)),
    ] {
        assert!(Checksums::parse(&bad).is_err(), "accepted: {bad}");
    }
}

#[test]
fn unsafe_paths_cannot_be_listed() {
    for rel in ["", "a/../b", "/a", "a\\b", "a//b", "./a", "a\nb", "D:x"] {
        assert!(!safe_rel(rel), "{rel:?}");
        assert!(Checksums::new().insert(rel, [0; 32]).is_err());
    }
    assert!(safe_rel("files/Pictures/2019/IMG 0001.JPG"));
}

#[test]
fn copy_checked_proves_the_copy_and_keeps_the_date() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("windows/Pictures/old photo.jpg");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    fs::write(&src, &bytes).unwrap();
    let taken = SystemTime::UNIX_EPOCH + Duration::from_secs(981_158_400); // 3 Feb 2001
    fs::File::options()
        .write(true)
        .open(&src)
        .unwrap()
        .set_modified(taken)
        .unwrap();
    let before = fs::metadata(&src).unwrap();

    let dst = dir.path().join("bundle/files/Pictures/old photo.jpg");
    let sum = copy_checked(&src, &dst).unwrap();

    assert_eq!(fs::read(&dst).unwrap(), bytes);
    assert_eq!(sum, hash_file(&src).unwrap());
    assert_eq!(fs::metadata(&dst).unwrap().modified().unwrap(), taken);
    // The original is untouched: same bytes, size and date.
    let after = fs::metadata(&src).unwrap();
    assert_eq!(fs::read(&src).unwrap(), bytes);
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
}

#[test]
fn copy_checked_of_a_missing_file_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("out/x.txt");
    assert!(copy_checked(&dir.path().join("nope.txt"), &dst).is_err());
    assert!(!dst.exists());
}

#[test]
fn bundle_with_sums_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let m = bundle(dir.path());
    verify_bundle(dir.path(), &m).unwrap();
    checksums::verify_all(
        dir.path(),
        &Checksums::load(&dir.path().join(CHECKSUMS_FILE)).unwrap(),
    )
    .unwrap();
    // The list of what was left out is a note, not part of the bundle.
    fs::write(
        dir.path().join(LEFT_OUT_FILE),
        "Pictures/locked.jpg: in use\n",
    )
    .unwrap();
    verify_bundle(dir.path(), &m).unwrap();
}

#[test]
fn a_file_not_in_the_list_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let m = bundle(dir.path());
    put(dir.path(), "files/Pictures/extra.jpg", b"?");
    assert!(matches!(
        verify_bundle(dir.path(), &m),
        Err(Error::Damaged(_))
    ));
}

#[test]
fn a_listed_file_that_is_gone_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let m = bundle(dir.path());
    fs::remove_file(dir.path().join("files/Pictures/beach.jpg")).unwrap();
    assert!(matches!(
        verify_bundle(dir.path(), &m),
        Err(Error::Damaged(_))
    ));
}

#[test]
fn a_changed_file_fails_the_full_check() {
    let dir = tempfile::tempdir().unwrap();
    bundle(dir.path());
    fs::write(dir.path().join("files/Pictures/beach.jpg"), b"JPG").unwrap();
    let sums = Checksums::load(&dir.path().join(CHECKSUMS_FILE)).unwrap();
    assert!(matches!(
        checksums::verify_all(dir.path(), &sums),
        Err(Error::Damaged(_))
    ));
}

#[test]
fn a_bundle_without_sums_still_loads() {
    // Bundles written before the checksum list have no `checksums` key.
    let text = r#"{"version":1,"created_unix":1,"windows_user":"Asha","items":[],"programs":[]}"#;
    let m = Manifest::from_json(text).unwrap();
    assert_eq!(m.checksums, None);
    // And saving one without sums writes no key.
    assert!(!serde_json::to_string(&m).unwrap().contains("checksums"));
}

#[test]
fn only_the_known_list_name_is_accepted() {
    let mut m = manifest_with_sums();
    m.checksums = Some("../elsewhere.sha256".into());
    assert!(m.validate().is_err());
}
