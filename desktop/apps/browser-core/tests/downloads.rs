//! Downloads (Task 45d): a free name in the folder, written as `<name>.part`
//! until it is finished, and only the name ever reaches the chrome.

use std::fs;

use pikko_browser_core::downloads::{
    DownloadStatus, Downloads, is_pdf, may_open, pdf_name, safe_name,
};

#[test]
fn download_name_is_free_and_part_until_done() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("report.pdf"), b"already here").unwrap();
    let mut d = Downloads::new();

    // The name is taken on disk, so the first download gets "report (1).pdf",
    // written as its .part file, which exists from the start (the name is held).
    let first = d.start("report.pdf", dir.path());
    assert_eq!(first, dir.path().join("report (1).pdf.part"));
    assert!(first.is_file(), "the .part file holds the name");
    assert!(!dir.path().join("report (1).pdf").exists());

    // A second one while the first runs never takes the first's name.
    let second = d.start("report.pdf", dir.path());
    assert_eq!(second, dir.path().join("report (2).pdf.part"));

    let a = d.id_of(&first).unwrap();
    let b = d.id_of(&second).unwrap();
    let names: Vec<_> = d.list().into_iter().map(|v| (v.name, v.status)).collect();
    assert_eq!(
        names,
        vec![
            ("report (1).pdf".to_owned(), DownloadStatus::Running),
            ("report (2).pdf".to_owned(), DownloadStatus::Running),
        ]
    );

    fs::write(&first, b"%PDF-1.4").unwrap();
    d.progress(a, 8, Some(8));
    d.finish(a).unwrap();
    assert!(!first.exists(), "the .part name is gone once it is done");
    assert_eq!(
        fs::read(dir.path().join("report (1).pdf")).unwrap(),
        b"%PDF-1.4"
    );
    // The file is the person's, never something that runs.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join("report (1).pdf"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0, "a download is never executable");
    }

    d.fail(b);
    assert!(!second.exists(), "a failed download leaves nothing behind");
    let after: Vec<_> = d.list().into_iter().map(|v| v.status).collect();
    assert_eq!(after, vec![DownloadStatus::Done, DownloadStatus::Failed]);
    assert_eq!(d.path(a), Some(dir.path().join("report (1).pdf")));
    assert_eq!(d.path(b), None);

    // The original was never touched.
    assert_eq!(
        fs::read(dir.path().join("report.pdf")).unwrap(),
        b"already here"
    );

    // Clearing keeps only what still runs.
    let third = d.start("notes.txt", dir.path());
    d.clear_finished();
    let left: Vec<_> = d.list().into_iter().map(|v| v.name).collect();
    assert_eq!(left, vec!["notes.txt".to_owned()]);
    assert!(third.is_file());
}

#[test]
fn download_names_stay_in_the_folder() {
    assert_eq!(safe_name("../../etc/passwd"), "passwd");
    assert_eq!(safe_name("a/b\\c.txt"), "c.txt");
    assert_eq!(safe_name(""), "download");
    assert_eq!(safe_name(".."), "download");
    assert_eq!(safe_name(".bashrc"), "bashrc");
    assert_eq!(safe_name("bad\u{0}name\n.txt"), "badname.txt");
    assert!(safe_name(&"x".repeat(400)).len() <= 200);

    let dir = tempfile::tempdir().unwrap();
    let mut d = Downloads::new();
    let p = d.start("../../escape.sh", dir.path());
    assert_eq!(p.parent(), Some(dir.path()));
    assert_eq!(p.file_name().unwrap(), "escape.sh.part");

    // A file that runs or installs something opens its folder instead.
    for name in [
        "setup.sh",
        "app.AppImage",
        "launcher.desktop",
        "tool.run",
        "x.exe",
        "a.deb",
        "b.bin",
        "c.py",
    ] {
        assert!(!may_open(name), "{name}");
    }
    for name in [
        "report.pdf",
        "photo.jpg",
        "notes.txt",
        "song.mp3",
        "sheet.ods",
    ] {
        assert!(may_open(name), "{name}");
    }
}

#[test]
fn download_view_has_no_path() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("unusual-folder-name");
    let mut d = Downloads::new();
    let part = d.start("plan.odt", &folder);
    let id = d.id_of(&part).unwrap();
    d.progress(id, 10, None);
    let json = serde_json::to_string(&d.list()).unwrap();
    assert!(json.contains("plan.odt"), "{json}");
    assert!(
        !json.contains("unusual-folder-name"),
        "the folder leaked: {json}"
    );
    assert!(!json.contains('/'), "a path leaked: {json}");
    assert!(!json.contains(".part"), "the working name leaked: {json}");
}

#[test]
fn download_names_drop_format_characters_and_trailing_dots() {
    // A right-to-left override (U+202E) would show "invoice<RLO>fdp.sh" as "invoicehs.pdf".
    assert_eq!(safe_name("invoice\u{202E}fdp.sh"), "invoicefdp.sh");
    assert!(!may_open("invoice\u{202E}fdp.sh"));
    for c in [
        '\u{00AD}',
        '\u{061C}',
        '\u{200B}',
        '\u{200E}',
        '\u{200F}',
        '\u{202A}',
        '\u{2066}',
        '\u{2069}',
        '\u{2060}',
        '\u{FEFF}',
        '\u{E0041}',
    ] {
        assert_eq!(
            safe_name(&format!("a{c}b.txt")),
            "ab.txt",
            "U+{:04X}",
            c as u32
        );
    }
    // Trailing dots and spaces go, so the type is the one shown.
    assert_eq!(safe_name("evil.sh."), "evil.sh");
    assert_eq!(safe_name("evil.sh . . "), "evil.sh");
    assert!(!may_open("evil.sh."));
    assert!(!may_open("evil."));
    assert!(!may_open("noext"));
}

#[test]
fn only_known_kinds_of_file_open() {
    for name in [
        "x.html",
        "x.htm",
        "x.iso",
        "x.torrent",
        "x.ics",
        "x.m3u",
        "x.svg",
        "x.xyz",
    ] {
        assert!(!may_open(name), "{name}");
    }
    for name in [
        "x.pdf", "x.PNG", "x.mp4", "x.odt", "x.docx", "x.zip", "x.txt",
    ] {
        assert!(may_open(name), "{name}");
    }
}

#[test]
fn a_pdf_is_named_and_checked_as_one() {
    assert_eq!(pdf_name("x.html"), "x.pdf");
    assert_eq!(pdf_name("report.PDF"), "report.PDF");
    assert_eq!(pdf_name("notes"), "notes.pdf");
    assert_eq!(pdf_name(""), "download.pdf");
    assert_eq!(pdf_name("a\u{202E}fdp.sh"), "afdp.pdf");

    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("a.pdf");
    let fake = dir.path().join("b.pdf");
    fs::write(&real, b"%PDF-1.7\n...").unwrap();
    fs::write(&fake, b"<html><script>").unwrap();
    assert!(is_pdf(&real));
    assert!(!is_pdf(&fake));
    assert!(!is_pdf(&dir.path().join("missing.pdf")));
}

#[test]
fn no_free_name_refuses_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("f.txt"), b"").unwrap();
    for n in 1..=9999 {
        fs::write(dir.path().join(format!("f ({n}).txt")), b"").unwrap();
    }
    let mut d = Downloads::new();
    let part = d.start("f.txt", dir.path());
    assert_eq!(d.id_of(&part), None, "nothing runs");
    assert!(!dir.path().join("f (9999).txt.part").exists());
    assert_eq!(
        fs::read(dir.path().join("f (9999).txt")).unwrap(),
        b"",
        "nothing written over"
    );
    let v = d.list().pop().unwrap();
    assert_eq!(v.status, DownloadStatus::Failed);
    assert_eq!(
        v.note.as_deref(),
        Some("Downloads already has too many files named f.txt.")
    );
}
