use pikko_migrate::*;
use std::fs;

fn sample() -> Manifest {
    Manifest {
        version: MANIFEST_VERSION,
        created_unix: 1_790_000_000,
        windows_user: "Asha".into(),
        items: vec![
            Item::Folder {
                kind: FolderKind::Documents,
                rel: "Documents".into(),
                bytes: 1234,
                files: 7,
            },
            Item::Folder {
                kind: FolderKind::Downloads,
                rel: "Downloads".into(),
                bytes: 5,
                files: 1,
            },
            Item::Bookmarks {
                browser: Browser::Edge,
                rel: "bookmarks/edge.html".into(),
            },
            Item::Wallpaper {
                rel: "wallpaper/bg.jpg".into(),
            },
            Item::Fonts {
                rel: "fonts".into(),
            },
            Item::wifi("Home", false, "wifi/Home.xml"),
            Item::Printer {
                name: "Office laser".into(),
            },
        ],
        programs: vec![Program {
            name: "VLC media player".into(),
            publisher: Some("VideoLAN".into()),
        }],
        checksums: None,
    }
}

#[test]
fn manifest_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manifest.json");
    let m = sample();
    m.save(&path).unwrap();
    assert_eq!(Manifest::load(&path).unwrap(), m);
}

#[test]
fn unknown_manifest_version_refused() {
    let mut m = sample();
    m.version = MANIFEST_VERSION + 1;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manifest.json");
    // Saving a version we do not know is refused too.
    assert!(matches!(m.save(&path), Err(Error::UnknownVersion(_))));
    // A file written by a newer tool is refused on load.
    let json = serde_json::to_string(&m).unwrap();
    fs::write(&path, json).unwrap();
    assert!(
        matches!(Manifest::load(&path), Err(Error::UnknownVersion(v)) if v == MANIFEST_VERSION + 1)
    );
    fs::write(&path, "not json").unwrap();
    assert!(matches!(Manifest::load(&path), Err(Error::Parse(_))));
}

#[test]
fn bundle_never_contains_browser_password_stores() {
    for rel in [
        "Login Data",
        "chrome/Default/Login Data",
        "Chrome\\User Data\\Default\\Login Data",
        "firefox/abc.default/logins.json",
        "firefox/abc.default/key4.db",
        "edge/Default/Web Data",
        "Microsoft/Credentials/ABC",
        "AppData/Local/Microsoft/Vault/x",
        "login data",
    ] {
        assert!(is_forbidden(rel), "{rel} must be forbidden");
    }
    for rel in [
        "Documents/logins.txt",
        "bookmarks/edge.html",
        "Pictures/Web Data Sheet.png",
    ] {
        assert!(!is_forbidden(rel), "{rel} is an ordinary file");
    }

    // A manifest naming one is refused on save.
    let mut m = sample();
    m.items.push(Item::Bookmarks {
        browser: Browser::Chrome,
        rel: "chrome/Login Data".into(),
    });
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        m.save(&dir.path().join("m.json")),
        Err(Error::Forbidden(_))
    ));

    // A bundle folder holding one is refused, wherever it hides.
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("Documents/deep")).unwrap();
    fs::write(root.path().join("Documents/deep/key4.db"), b"x").unwrap();
    assert!(matches!(
        verify_bundle(root.path(), &sample()),
        Err(Error::Forbidden(_))
    ));
}

#[test]
fn wifi_password_only_when_ticked() {
    // Not ticked is the default.
    match Item::wifi_default("Home", "wifi/Home.xml") {
        Item::WifiProfile { has_password, .. } => assert!(!has_password),
        _ => unreachable!(),
    }
    let m = sample();
    let json = serde_json::to_string(&m).unwrap().to_lowercase();
    assert!(
        !json.contains("keymaterial") && !json.contains("\"password\"") && !json.contains("psk")
    );

    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("wifi")).unwrap();
    fs::create_dir_all(root.path().join("Documents")).unwrap();
    fs::create_dir_all(root.path().join("Downloads")).unwrap();
    let clean = "<WLANProfile><name>Home</name></WLANProfile>";
    fs::write(root.path().join("wifi/Home.xml"), clean).unwrap();
    verify_bundle(root.path(), &m).unwrap();

    // Key material in a profile that was not ticked is refused.
    let leaked = "<WLANProfile><MSM><security><sharedKey><keyMaterial>FIXTURE</keyMaterial></sharedKey></security></MSM></WLANProfile>";
    fs::write(root.path().join("wifi/Home.xml"), leaked).unwrap();
    assert!(matches!(
        verify_bundle(root.path(), &m),
        Err(Error::KeyMaterial(_))
    ));

    // Ticked: allowed.
    let mut ticked = sample();
    ticked.items[5] = Item::wifi("Home", true, "wifi/Home.xml");
    verify_bundle(root.path(), &ticked).unwrap();
}
