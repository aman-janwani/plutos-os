//! Seeing that Ubuntu replaced WebKitGTK under a running browser, and when it
//! may restart by itself.

use std::path::PathBuf;

use pikko_browser_core::tabs::{TabId, TabState};
use pikko_browser_core::update::{
    IDLE_BEFORE_RESTART_MS, UpdateWatch, library_from_maps, may_restart,
};

#[cfg(unix)]
fn id_of(p: &std::path::Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).unwrap();
    (m.dev(), m.ino())
}

#[cfg(unix)]
#[test]
fn update_is_seen_by_inode() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("libwebkitgtk-6.0.so.4");
    std::fs::write(&lib, b"old library").unwrap();
    let watch = UpdateWatch::new(lib.clone());
    assert!(!watch.changed(id_of(&lib)));
    assert_eq!(watch.now(), Some(id_of(&lib)));

    // Written in place (same inode): not an update.
    std::fs::write(&lib, b"same file, new bytes").unwrap();
    assert!(!watch.changed(id_of(&lib)));

    // dpkg writes a new file and renames it over the old one: a new inode.
    let new = dir.path().join("libwebkitgtk-6.0.so.4.dpkg-new");
    std::fs::write(&new, b"new library").unwrap();
    std::fs::rename(&new, &lib).unwrap();
    assert!(watch.changed(id_of(&lib)));
    assert!(watch.changed(watch.now().unwrap()));

    // A library that can't be read at start is never "changed".
    let gone = UpdateWatch::new(dir.path().join("missing.so"));
    assert!(!gone.changed(id_of(&lib)));
}

#[test]
fn library_is_found_in_maps() {
    let maps = "\
7f00-7f01 r--p 00000000 08:01 1234 /usr/lib/x86_64-linux-gnu/libgtk-4.so.1.2200.0
7f01-7f02 r-xp 00000000 08:01 5678 /usr/lib/x86_64-linux-gnu/libwebkitgtk-6.0.so.4.15.3
7f02-7f03 r--p 00000000 08:01 5678 /usr/lib/x86_64-linux-gnu/libwebkitgtk-6.0.so.4.15.3
7ffd-7ffe rw-p 00000000 00:00 0 [stack]
";
    assert_eq!(
        library_from_maps(maps),
        Some(PathBuf::from(
            "/usr/lib/x86_64-linux-gnu/libwebkitgtk-6.0.so.4.15.3"
        ))
    );
    let deleted = "7f01-7f02 r-xp 00000000 08:01 5678 /usr/lib/libwebkitgtk-6.0.so.4 (deleted)\n";
    assert_eq!(
        library_from_maps(deleted),
        Some(PathBuf::from("/usr/lib/libwebkitgtk-6.0.so.4"))
    );
    assert_eq!(
        library_from_maps("7ffd-7ffe rw-p 00000000 00:00 0 [stack]\n"),
        None
    );
}

fn tab(id: u32) -> TabState {
    TabState {
        id: TabId(id),
        awake: true,
        front: id == 1,
        last_shown_ms: 0,
        playing: false,
        assistant: false,
        asks_before_close: false,
        capturing: false,
        uploading: false,
        typed: false,
        pinned: false,
        paired: false,
    }
}

#[test]
fn restart_waits_for_idle_sound_and_asks_before_close() {
    assert_eq!(IDLE_BEFORE_RESTART_MS, 10 * 60 * 1000);
    let quiet = [tab(1), tab(2)];
    assert!(may_restart(IDLE_BEFORE_RESTART_MS, &quiet));
    assert!(may_restart(IDLE_BEFORE_RESTART_MS * 3, &quiet));
    assert!(
        !may_restart(IDLE_BEFORE_RESTART_MS - 1, &quiet),
        "not idle long enough"
    );
    assert!(may_restart(IDLE_BEFORE_RESTART_MS, &[]));

    let mut playing = [tab(1), tab(2)];
    playing[1].playing = true;
    assert!(
        !may_restart(IDLE_BEFORE_RESTART_MS * 3, &playing),
        "a tab plays sound"
    );

    let mut asks = [tab(1), tab(2)];
    asks[0].asks_before_close = true;
    assert!(
        !may_restart(IDLE_BEFORE_RESTART_MS * 3, &asks),
        "a page asks before closing"
    );

    // Sleeping tabs make no sound and can't ask.
    let mut asleep = [tab(1), tab(2)];
    asleep[1].awake = false;
    asleep[1].asks_before_close = true;
    assert!(may_restart(IDLE_BEFORE_RESTART_MS, &asleep));
}
