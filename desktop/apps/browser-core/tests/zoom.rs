//! Zoom per site (Task 45d), kept in `<profile>/sites.sqlite`.

use pikko_browser_core::Origin;
use pikko_browser_core::zoom::{MAX_ZOOM, MIN_ZOOM, ZoomStore, step};

fn o(url: &str) -> Origin {
    Origin::from_url(url).unwrap()
}

#[test]
fn zoom_kept_per_site() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sites.sqlite");
    {
        let z = ZoomStore::open(&db).unwrap();
        assert_eq!(
            z.get(&o("https://example.com/")),
            1.0,
            "unknown sites are at 100%"
        );
        z.set(&o("https://example.com/a"), 1.5).unwrap();
        z.set(&o("https://news.example.com/"), 0.8).unwrap();
        assert_eq!(z.get(&o("https://example.com/b?c")), 1.5);
        // Another scheme, port or host is another site.
        assert_eq!(z.get(&o("http://example.com/")), 1.0);
        assert_eq!(z.get(&o("https://example.com:8443/")), 1.0);
        assert_eq!(z.get(&o("https://news.example.com/")), 0.8);
    }
    // It lasts: a new store on the same file sees it.
    let z = ZoomStore::open(&db).unwrap();
    assert_eq!(z.get(&o("https://example.com/")), 1.5);
    // Back to 100% forgets the site.
    z.set(&o("https://example.com/"), 1.0).unwrap();
    assert_eq!(z.get(&o("https://example.com/")), 1.0);
}

#[test]
fn zoom_is_clamped() {
    let dir = tempfile::tempdir().unwrap();
    let z = ZoomStore::open(&dir.path().join("sites.sqlite")).unwrap();
    let site = o("https://example.com/");
    z.set(&site, 9.0).unwrap();
    assert_eq!(z.get(&site), MAX_ZOOM);
    z.set(&site, 0.01).unwrap();
    assert_eq!(z.get(&site), MIN_ZOOM);
    z.set(&site, f64::NAN).unwrap();
    assert_eq!(z.get(&site), 1.0);
    z.set(&site, f64::INFINITY).unwrap();
    assert_eq!(z.get(&site), 1.0);
    assert_eq!((MIN_ZOOM, MAX_ZOOM), (0.3, 3.0));

    // The menu's steps stay inside the range and come back to 100%.
    assert!(step(1.0, 1) > 1.0 && step(1.0, -1) < 1.0);
    assert_eq!(step(MAX_ZOOM, 1), MAX_ZOOM);
    assert_eq!(step(MIN_ZOOM, -1), MIN_ZOOM);
    assert_eq!(step(step(1.0, 1), -1), 1.0);
    assert_eq!(step(1.07, 1), 1.1, "an odd level goes to the next step up");
}
