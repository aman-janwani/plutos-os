//! The ready-made web apps' list: every entry is usable, and nothing outside
//! it can be opened as one.

use std::collections::HashSet;
use std::path::Path;

use pikko_webapps::ready::{APP_ID_PREFIX, READY, by_desktop_id, by_id};

fn host(url: &str) -> &str {
    url.strip_prefix("https://")
        .expect("https only")
        .split('/')
        .next()
        .unwrap()
}

#[test]
fn every_entry_is_well_formed() {
    let mut ids = HashSet::new();
    let mut parts = HashSet::new();
    for a in READY {
        // The id is a folder name and a command line word.
        assert!(
            !a.id.is_empty()
                && a.id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                && !a.id.starts_with('-'),
            "{}",
            a.id
        );
        assert!(
            a.part.bytes().all(|b| b.is_ascii_alphanumeric()),
            "{}",
            a.part
        );
        assert!(
            ids.insert(a.id) && parts.insert(a.part.to_lowercase()),
            "{} twice",
            a.id
        );
        assert!(a.app_id().starts_with(APP_ID_PREFIX));
        // It opens on one of its own sites, over https, by pikko-webapps' own
        // rules for an address.
        assert!(a.owns(host(a.start)), "{} opens outside its sites", a.id);
        assert!(pikko_webapps::validate(a.name, a.start).is_ok(), "{}", a.id);
        for s in a.sites {
            assert_eq!(*s, s.to_ascii_lowercase());
            assert!(
                s.contains('.') && !s.starts_with('.') && !s.contains('/'),
                "{s}"
            );
        }
        let n = a.notice();
        assert!(
            n.contains(a.owner) && n.contains("Plutos didn't make it"),
            "{n}"
        );
    }
    let names: Vec<_> = READY.iter().map(|a| a.name.to_lowercase()).collect();
    assert!(names.is_sorted(), "by name");
}

#[test]
fn a_site_is_matched_on_a_label() {
    let github = by_id("github").unwrap();
    assert!(github.owns("github.com"));
    assert!(github.owns("gist.github.com"));
    for other in ["notgithub.com", "github.com.evil.example", "github.io", ""] {
        assert!(!github.owns(other), "{other}");
    }
    // A Google app is its own site and Google's sign-in, not all of Google.
    let gmail = by_id("gmail").unwrap();
    assert!(gmail.owns("mail.google.com") && gmail.owns("accounts.google.com"));
    assert!(!gmail.owns("www.google.com") && !gmail.owns("drive.google.com"));
}

#[test]
fn only_the_list_is_found() {
    assert_eq!(by_id("GitHub"), None);
    assert_eq!(by_id("../github"), None);
    assert_eq!(by_id(""), None);
    let a = by_desktop_id("org.pikkoos.WebApp.GoogleDrive.desktop").unwrap();
    assert_eq!(a.id, "google-drive");
    assert_eq!(by_desktop_id("org.pikkoos.WebApp.Other.desktop"), None);
}

#[test]
fn the_installed_entries_are_the_list() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/lib/appicons");
    let deb = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app-host/Cargo.toml"),
    )
    .unwrap();
    // The Apps panel puts each one in Internet, with a line on whose it is.
    let panel = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/surfaces/appsgrid/side.tsx"),
    )
    .unwrap();
    for a in READY {
        assert!(
            panel.contains(&format!("\"{}\",", a.app_id()))
                && panel.contains(&format!("\"{}\": \"", a.app_id())),
            "{} is not in the Apps panel",
            a.name
        );
        let file = a.desktop_id();
        let text = std::fs::read_to_string(data.join(&file)).expect(&file);
        assert_eq!(text, a.entry(), "{file}");
        let icon = format!("{}.svg", a.app_id());
        assert!(icons.join(&icon).is_file(), "{icon}");
        // Both are in the package.
        assert!(deb.contains(&format!("../apps/data/{file}")), "{file}");
        assert!(
            deb.contains(&format!("../ui/src/lib/appicons/{icon}")),
            "{icon}"
        );
    }
    // And no entry is left over from an app that is no longer in the list.
    let installed = std::fs::read_dir(&data)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(APP_ID_PREFIX))
        .count();
    assert_eq!(installed, READY.len());
}

#[test]
fn the_site_is_written_plainly() {
    assert_eq!(by_id("github").unwrap().site(), "github.com");
    assert_eq!(by_id("youtube").unwrap().site(), "youtube.com");
    assert_eq!(by_id("gmail").unwrap().site(), "mail.google.com");
}

#[test]
fn taken_out_and_put_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("applications");
    let github = by_id("github").unwrap();
    assert!(!github.is_taken_out(&dir));
    // Nothing to put back is fine.
    github.put_back(&dir).unwrap();

    github.take_out(&dir).unwrap();
    github.take_out(&dir).unwrap();
    assert!(github.is_taken_out(&dir));
    assert!(!by_id("gmail").unwrap().is_taken_out(&dir));
    let file = dir.join(github.desktop_id());
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("\nHidden=true\n")
    );
    // It is not one of the websites the person added.
    assert!(pikko_webapps::list(&dir).is_empty());

    github.put_back(&dir).unwrap();
    assert!(!github.is_taken_out(&dir));
    assert!(!file.exists());
}

#[test]
fn somebody_elses_entry_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let github = by_id("github").unwrap();
    let file = tmp.path().join(github.desktop_id());
    let theirs = "[Desktop Entry]\nType=Application\nName=Mine\nExec=true\n";
    std::fs::write(&file, theirs).unwrap();
    assert!(github.take_out(tmp.path()).is_err());
    assert!(github.put_back(tmp.path()).is_err());
    assert!(!github.is_taken_out(tmp.path()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
}
