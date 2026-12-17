//! `<profile>/session.json`: written whole or not at all.

use pikko_browser_core::session::{SavedSession, SavedTab, SessionFile};

fn session(n: usize) -> SavedSession {
    SavedSession {
        tabs: (0..n)
            .map(|i| SavedTab {
                url: format!("https://t{i}.example/"),
                title: format!("Tab {i}"),
                state: (0..=255u8).cycle().take(1000 + i).collect(),
            })
            .collect(),
        front: n - 1,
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
    std::fs::write(&path, br#"{"version":1,"tabs":[],"front":0}"#).unwrap();
    assert_eq!(SessionFile::load(&path), None, "no tabs, nothing to restore");
    std::fs::write(
        &path,
        br#"{"version":1,"tabs":[{"url":"https://a.example/","title":"A","state":""}],"front":7}"#,
    )
    .unwrap();
    assert_eq!(SessionFile::load(&path).unwrap().front, 0, "front is kept in range");
    std::fs::write(
        &path,
        br#"{"version":1,"tabs":[{"url":"javascript:alert(1)","title":"A","state":""}],"front":0}"#,
    )
    .unwrap();
    assert_eq!(SessionFile::load(&path), None, "only web addresses are restored");
}
