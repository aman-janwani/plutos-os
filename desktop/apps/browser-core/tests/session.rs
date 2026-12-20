//! `<profile>/session.json`: written whole or not at all.

use pikko_browser_core::session::{
    SESSION_VERSION, SavedSession, SavedTab, SavedWindow, SessionFile,
};

fn window(id: u32, n: usize) -> SavedWindow {
    SavedWindow {
        id,
        tabs: (0..n)
            .map(|i| SavedTab {
                url: format!("https://w{id}t{i}.example/"),
                title: format!("Tab {i}"),
                scroll: 100 * i as u32,
                pinned: i == 0,
                muted: i == 1,
                group: (i == 2).then_some(7),
            })
            .collect(),
        front: n - 1,
    }
}

fn session(n: usize) -> SavedSession {
    SavedSession {
        windows: vec![window(1, n)],
    }
}

#[test]
fn session_file_is_written_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(SessionFile::load(&path), None, "no file, no session");

    let one = session(3);
    SessionFile::save(&path, &one).unwrap();
    assert_eq!(SessionFile::load(&path), Some(one.clone()));
    // Nothing is left beside it.
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["session.json"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "only the person can read their tabs");
    }

    // A write that dies half way (here: the temporary file can't be made)
    // leaves the last whole session in place.
    let tmp = SessionFile::temp_path(&path);
    std::fs::create_dir(&tmp).unwrap();
    assert!(SessionFile::save(&path, &session(5)).is_err());
    assert_eq!(SessionFile::load(&path), Some(one.clone()));
    std::fs::remove_dir(&tmp).unwrap();

    // A half-written temporary file from a crash is ignored, and replaced
    // by the next save.
    std::fs::write(&tmp, b"{\"tabs\":[{\"url\":\"https://t").unwrap();
    assert_eq!(SessionFile::load(&path), Some(one));
    let two = session(2);
    SessionFile::save(&path, &two).unwrap();
    assert_eq!(SessionFile::load(&path), Some(two));
    assert!(!tmp.exists());

    // A damaged file is no session, never a panic.
    std::fs::write(&path, b"{not json").unwrap();
    assert_eq!(SessionFile::load(&path), None);
    std::fs::write(&path, br#"{"version":1,"windows":[]}"#).unwrap();
    assert_eq!(
        SessionFile::load(&path),
        None,
        "no tabs, nothing to restore"
    );
    std::fs::write(
        &path,
        br#"{"version":1,"windows":[{"id":1,"front":0,"tabs":[]}]}"#,
    )
    .unwrap();
    assert_eq!(
        SessionFile::load(&path),
        None,
        "an empty window is left out"
    );
    std::fs::write(
        &path,
        br#"{"version":1,"windows":[{"id":1,"front":7,"tabs":[{"url":"https://a.example/"}]}]}"#,
    )
    .unwrap();
    let one = SessionFile::load(&path).unwrap();
    assert_eq!(one.windows[0].front, 0, "front is kept in range");
    assert_eq!(
        one.windows[0].tabs[0],
        SavedTab {
            url: "https://a.example/".into(),
            ..SavedTab::default()
        }
    );
    std::fs::write(
        &path,
        br#"{"version":2,"windows":[{"id":1,"front":0,"tabs":[{"url":"https://a.example/"}]}]}"#,
    )
    .unwrap();
    assert_eq!(
        SessionFile::load(&path),
        None,
        "a newer format is not guessed at"
    );
    // One tab that isn't a web page is brought back blank; the others stay.
    std::fs::write(
        &path,
        br#"{"version":1,"windows":[{"id":1,"front":1,"tabs":[{"url":"https://a.example/"},{"url":"javascript:alert(1)","title":"A"},{"url":"file:///etc/passwd"}]}]}"#,
    )
    .unwrap();
    let w = &SessionFile::load(&path).unwrap().windows[0];
    let urls: Vec<&str> = w.tabs.iter().map(|t| t.url.as_str()).collect();
    assert_eq!(urls, ["https://a.example/", "", ""]);
    assert_eq!(w.front, 1);
}

#[test]
fn windows_and_tab_flags_round_trip_and_unknown_fields_wait() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(SESSION_VERSION, 1);
    let two = SavedSession {
        windows: vec![window(1, 3), window(4, 2)],
    };
    SessionFile::save(&path, &two).unwrap();
    assert_eq!(SessionFile::load(&path), Some(two));
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["version"], 1);
    assert_eq!(raw["windows"][1]["id"], 4);
    assert_eq!(raw["windows"][0]["tabs"][0]["pinned"], true);
    // A field a later version adds is ignored by this one.
    std::fs::write(
        &path,
        br#"{"version":1,"windows":[{"id":1,"front":0,"later":1,"tabs":[{"url":"https://a.example/","later":"x"}]}],"later":[]}"#,
    )
    .unwrap();
    assert_eq!(SessionFile::load(&path).unwrap().windows[0].tabs.len(), 1);
}

#[test]
fn only_addresses_are_kept_never_what_a_page_was_sent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    // A tab is saved as its address, title and scroll: no back list, no form
    // data, no WebKit state of any kind.
    let s = SavedSession {
        windows: vec![SavedWindow {
            id: 1,
            front: 0,
            tabs: vec![
                SavedTab {
                    url: "https://bank.example/pay".into(),
                    title: "Pay".into(),
                    scroll: 640,
                    ..SavedTab::default()
                },
                SavedTab {
                    url: "about:blank".into(),
                    ..SavedTab::default()
                },
                SavedTab {
                    url: "data:text/html,secret-marker".into(),
                    ..SavedTab::default()
                },
            ],
        }],
    };
    SessionFile::save(&path, &s).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let tab = raw["windows"][0]["tabs"][0].as_object().unwrap();
    let mut keys: Vec<&str> = tab.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["group", "muted", "pinned", "scroll", "title", "url"]);
    assert_eq!(tab["scroll"], 640);
    // Pages that aren't web addresses are saved as blank tabs.
    assert_eq!(raw["windows"][0]["tabs"][1]["url"], "");
    assert_eq!(raw["windows"][0]["tabs"][2]["url"], "");
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("secret-marker")
    );
    let back = SessionFile::load(&path).unwrap();
    assert_eq!(back.windows[0].tabs.len(), 3);
    assert_eq!(back.windows[0].tabs[0].scroll, 640);
}

#[test]
fn a_huge_session_file_is_not_read() {
    use pikko_browser_core::session::MAX_SESSION_BYTES;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    SessionFile::save(&path, &session(1)).unwrap();
    assert!(SessionFile::load(&path).is_some());
    assert_eq!(MAX_SESSION_BYTES, 16 * 1024 * 1024);
    let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(MAX_SESSION_BYTES + 1).unwrap();
    assert_eq!(SessionFile::load(&path), None);
}
