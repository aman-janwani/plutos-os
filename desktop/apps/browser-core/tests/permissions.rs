//! Site permissions (Task 45d): asked per exact site, and remembered only
//! when the person ticks "Remember for this site".

use pikko_browser_core::Origin;
use pikko_browser_core::permissions::{Permission, Permissions, question};

fn o(url: &str) -> Origin {
    Origin::from_url(url).unwrap()
}

#[test]
fn permission_remembered_per_origin_not_per_host() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sites.sqlite");
    {
        let p = Permissions::open(&db).unwrap();
        let site = o("https://maps.example.com/route");
        assert_eq!(p.get(&site, Permission::Location), None, "never asked");
        p.set(&site, Permission::Location, true).unwrap();
        p.set(&site, Permission::Camera, false).unwrap();
        assert_eq!(
            p.get(&o("https://maps.example.com/"), Permission::Location),
            Some(true)
        );
        assert_eq!(p.get(&site, Permission::Camera), Some(false));
        // Each permission on its own.
        assert_eq!(p.get(&site, Permission::Microphone), None);
        assert_eq!(p.get(&site, Permission::Notifications), None);
        // The same host on another scheme or port, a parent or a sibling
        // host, is another site, and is asked again.
        for other in [
            "http://maps.example.com/",
            "https://maps.example.com:8443/",
            "https://example.com/",
            "https://www.maps.example.com/",
            "https://evil.example.com/",
        ] {
            assert_eq!(p.get(&o(other), Permission::Location), None, "{other}");
        }
    }
    // Remembered across starts, and can be changed and forgotten.
    let p = Permissions::open(&db).unwrap();
    let site = o("https://maps.example.com/");
    assert_eq!(p.get(&site, Permission::Location), Some(true));
    p.set(&site, Permission::Location, false).unwrap();
    assert_eq!(p.get(&site, Permission::Location), Some(false));
    p.forget(&site, Permission::Location).unwrap();
    assert_eq!(p.get(&site, Permission::Location), None);
}

#[test]
fn zoom_and_permissions_share_the_sites_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sites.sqlite");
    let z = pikko_browser_core::zoom::ZoomStore::open(&db).unwrap();
    let p = Permissions::open(&db).unwrap();
    let site = o("https://example.com/");
    z.set(&site, 1.25).unwrap();
    p.set(&site, Permission::Notifications, true).unwrap();
    assert_eq!(z.get(&site), 1.25);
    assert_eq!(p.get(&site, Permission::Notifications), Some(true));
}

#[test]
fn questions_name_the_exact_site() {
    let s = o("https://maps.example.com/x");
    assert_eq!(
        question(&s, &[Permission::Location]),
        "maps.example.com wants to know your location."
    );
    assert_eq!(
        question(&s, &[Permission::Camera]),
        "maps.example.com wants to use your camera."
    );
    assert_eq!(
        question(&s, &[Permission::Microphone]),
        "maps.example.com wants to use your microphone."
    );
    assert_eq!(
        question(&s, &[Permission::Notifications]),
        "maps.example.com wants to show notifications."
    );
    assert_eq!(
        question(&s, &[Permission::Camera, Permission::Microphone]),
        "maps.example.com wants to use your camera and microphone."
    );
    // A port is part of the site; a site without TLS says so by its scheme.
    assert_eq!(
        question(&o("https://example.com:8443/"), &[Permission::Location]),
        "example.com:8443 wants to know your location."
    );
    assert_eq!(
        question(&o("http://127.0.0.1:8000/"), &[Permission::Location]),
        "http://127.0.0.1:8000 wants to know your location."
    );
}
