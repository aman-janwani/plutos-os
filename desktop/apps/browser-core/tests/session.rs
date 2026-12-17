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
                state: (0..=255u8).cycle().take(1000 + i).collect(),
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
    std::fs::write(
        &path,
        br#"{"version":1,"windows":[{"id":1,"front":0,"tabs":[{"url":"javascript:alert(1)","title":"A","state":""}]}]}"#,
    )
    .unwrap();
    assert_eq!(
        SessionFile::load(&path),
        None,
        "only web addresses are restored"
    );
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
