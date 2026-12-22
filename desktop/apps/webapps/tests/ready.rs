//! The ready-made web apps' list: every entry is usable, and nothing outside
//! it can be opened as one.

use std::collections::HashSet;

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
