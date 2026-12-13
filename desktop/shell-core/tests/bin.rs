//! The Bin (design 9.2.2): the user's trash folders, the 30-day rule for
//! items binned after Pikko first started, Restore, Empty and "Moved by
//! Pikko". Everything here deletes for good, so the tests pin what is
//! never touched: items from before Pikko, items whose date can't be
//! read, links (never followed), anything outside a trash `files` folder,
//! and a clock that may be wrong.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pikko_ipc::{ChangeKind, HistoryItem};
use pikko_shell_core::bin::{
    ALREADY_THERE, BinTokens, CANT_RESTORE, DAY, EmptyAsk, FIRST_START_FILE, FOLDER_GONE, Journal,
    KEEP_DAYS, NO_ORIGIN, STAGED_PREFIX, TIME_FLOOR_UNIX, TrashDir, TrashInfo, clock_trusted,
    deletion_date, expired, first_start, list, moved_by_pikko, purge, remove, restore, trash_dirs,
};
use uuid::Uuid;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikko-bin-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// Pikko's first start in the tests: after the clock floor.
const T0: u64 = 1_800_000_000;

fn info(deleted: Option<SystemTime>) -> TrashInfo {
    TrashInfo {
        path: PathBuf::from("/home/u/Downloads/setup.deb"),
        deleted_at: deleted,
    }
}

/// A home trash at `home/.local/share/Trash` with its two folders.
fn home_trash(home: &Path) -> TrashDir {
    let root = home.join(".local/share/Trash");
    fs::create_dir_all(root.join("files")).unwrap();
    fs::create_dir_all(root.join("info")).unwrap();
    trash_dirs(&root, &[], uid()).remove(0)
}

/// Bins `name` (a file holding `bytes`) as if from `original`, deleted at `when`.
fn binned(t: &TrashDir, name: &str, original: &Path, when: SystemTime) {
    fs::write(t.root.join("files").join(name), name.as_bytes()).unwrap();
    write_info(t, name, &info_text(original, Some(when)));
}

fn info_text(original: &Path, when: Option<SystemTime>) -> String {
    let mut s = format!("[Trash Info]\nPath={}\n", original.display());
    if let Some(w) = when {
        s.push_str(&format!("DeletionDate={}\n", deletion_date(w)));
    }
    s
}

fn write_info(t: &TrashDir, name: &str, text: &str) {
    fs::write(
        t.root.join("info").join(format!("{name}.trashinfo")),
        text.as_bytes(),
    )
    .unwrap();
}

/// A journal in the test's own state folder.
fn journal(home: &Path) -> Journal {
    Journal::in_state(&home.join(".local/state"))
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn items_before_first_start_never_expire() {
    let fs_ = at(T0);
    let years_later = at(T0 + 3 * 365 * DAY);
    assert!(!expired(&info(Some(at(T0 - 1))), fs_, years_later));
    assert!(!expired(&info(Some(at(T0 - 40 * DAY))), fs_, years_later));
    // Binned the moment Pikko first started counts as Pikko's.
    assert!(expired(&info(Some(fs_)), fs_, years_later));
}

#[test]
fn item_31_days_after_first_start_expires() {
    let fs_ = at(T0);
    let binned = T0 + DAY;
    assert!(expired(&info(Some(at(binned))), fs_, at(binned + 31 * DAY)));
    // Exactly 30 days is not more than 30 days.
    assert!(!expired(
        &info(Some(at(binned))),
        fs_,
        at(binned + KEEP_DAYS * DAY)
    ));
    assert!(expired(
        &info(Some(at(binned))),
        fs_,
        at(binned + KEEP_DAYS * DAY + 1)
    ));
    assert!(!expired(
        &info(Some(at(binned))),
        fs_,
        at(binned + 29 * DAY)
    ));
}

/// The clock may be wrong: nothing goes while "now" is before Pikko first
/// started, an item dated in the future never goes, and an item whose
/// date is missing never goes.
#[test]
fn a_wrong_clock_or_a_missing_date_purges_nothing() {
    let fs_ = at(T0);
    assert!(!expired(&info(Some(at(T0 + DAY))), fs_, at(T0 - 1)));
    assert!(!expired(
        &info(Some(at(T0 + 90 * DAY))),
        fs_,
        at(T0 + 60 * DAY)
    ));
    assert!(!expired(&info(None), fs_, at(T0 + 900 * DAY)));
}

#[test]
fn trashinfo_is_read_strictly() {
    let when = at(T0);
    let i = TrashInfo::parse(
        &format!(
            "[Trash Info]\nPath=/home/u/My%20Files/caf%C3%A9.txt\nDeletionDate={}\n",
            deletion_date(when)
        ),
        None,
    )
    .unwrap();
    assert_eq!(i.path, PathBuf::from("/home/u/My Files/café.txt"));
    assert_eq!(i.deleted_at, Some(when));
    // A drive's trash may name the file from the drive's top.
    let i = TrashInfo::parse(
        "[Trash Info]\nPath=photos/a.jpg\n",
        Some(Path::new("/media/u/stick")),
    )
    .unwrap();
    assert_eq!(i.path, PathBuf::from("/media/u/stick/photos/a.jpg"));
    assert_eq!(i.deleted_at, None, "no date");
    for bad in [
        "",
        "Path=/a\nDeletionDate=2026-01-01T00:00:00\n",
        "[Something Else]\nPath=/a\n",
        "[Trash Info]\nDeletionDate=2026-01-01T00:00:00\n",
        "[Trash Info]\nPath=relative/in/home\n",
        "[Trash Info]\nPath=/home/u/../etc/passwd\n",
        "[Trash Info]\nPath=/a%00b\n",
    ] {
        assert_eq!(TrashInfo::parse(bad, None), None, "{bad:?}");
    }
    let odd = TrashInfo::parse("[Trash Info]\nPath=/a\nDeletionDate=yesterday\n", None).unwrap();
    assert_eq!(odd.deleted_at, None, "an unreadable date is no date");
}

#[test]
fn moved_by_pikko_only_files_kind_within_7_days() {
    let now = T0;
    let item = |kind: Option<ChangeKind>, undoable: bool, age: u64, summary: &str| HistoryItem {
        at_unix: now - age,
        summary: summary.into(),
        undoable,
        change_id: Some(Uuid::new_v4()),
        kind,
        by: None,
    };
    let history = vec![
        item(Some(ChangeKind::Files), true, 3 * DAY, "Moved old.iso"),
        item(
            Some(ChangeKind::Files),
            true,
            60,
            "Moved setup.deb\u{202E} <b>x</b>",
        ),
        item(Some(ChangeKind::Files), true, 8 * DAY, "Moved too old"),
        item(Some(ChangeKind::Files), false, 60, "Not undoable"),
        item(Some(ChangeKind::Setting), true, 60, "Text bigger"),
        item(Some(ChangeKind::System), true, 60, "Something else"),
        item(None, true, 60, "Before kinds"),
        HistoryItem {
            change_id: None,
            ..item(Some(ChangeKind::Files), true, 60, "No id")
        },
    ];
    let moved = moved_by_pikko(&history, now);
    let summaries: Vec<&str> = moved.iter().map(|m| m.summary.as_str()).collect();
    // Newest first; outside text made plain.
    assert_eq!(summaries, ["Moved setup.deb <b>x</b>", "Moved old.iso"]);
    assert_eq!(moved[0].change_id, history[1].change_id.unwrap());
    assert_eq!(moved[0].when, "Today");
    assert_eq!(moved[1].when, "3 days ago");
    // Just under 7 days still shows.
    let edge = vec![item(Some(ChangeKind::Files), true, 7 * DAY - 1, "Edge")];
    assert_eq!(moved_by_pikko(&edge, now).len(), 1);
    let gone = vec![item(Some(ChangeKind::Files), true, 7 * DAY, "Gone")];
    assert!(moved_by_pikko(&gone, now).is_empty());
}

#[test]
fn first_start_is_written_once() {
    let state = scratch("first-start");
    let file = state.join(FIRST_START_FILE);
    assert_eq!(first_start(&state, at(T0), false), Some(at(T0)));
    assert!(file.exists());
    assert_eq!(
        first_start(&state, at(T0 + 50 * DAY), false),
        Some(at(T0)),
        "kept"
    );
    // Corrupt: written again as now (older items then never go).
    fs::write(&file, b"not a time").unwrap();
    assert_eq!(
        first_start(&state, at(T0 + 60 * DAY), false),
        Some(at(T0 + 60 * DAY))
    );
    assert_eq!(
        first_start(&state, at(T0 + 70 * DAY), false),
        Some(at(T0 + 60 * DAY))
    );
    // Missing: the same.
    fs::remove_file(&file).unwrap();
    assert_eq!(
        first_start(&state, at(T0 + 80 * DAY), false),
        Some(at(T0 + 80 * DAY))
    );
    // Past what a time holds, or before the floor (ruling P29): corrupt,
    // and nothing panics.
    for bad in [
        u64::MAX.to_string(),
        (TIME_FLOOR_UNIX - 1).to_string(),
        "1".to_owned(),
    ] {
        fs::write(&file, bad.as_bytes()).unwrap();
        assert_eq!(
            first_start(&state, at(T0 + 90 * DAY), false),
            Some(at(T0 + 90 * DAY)),
            "{bad}"
        );
    }
    let _ = fs::remove_dir_all(&state);
}

/// The clock is trusted when systemd says it is synchronised or it reads
/// at least the build-date floor. Until then Pikko's first start isn't
/// written (and the shell doesn't purge).
#[test]
fn first_start_waits_for_a_trusted_clock() {
    let state = scratch("first-start-clock");
    let file = state.join(FIRST_START_FILE);
    let early = at(TIME_FLOOR_UNIX - DAY);
    assert!(!clock_trusted(early, false));
    assert!(clock_trusted(early, true), "synchronised");
    assert!(clock_trusted(at(TIME_FLOOR_UNIX), false));
    assert_eq!(first_start(&state, early, false), None);
    assert!(!file.exists(), "nothing written");
    assert_eq!(first_start(&state, early, true), Some(early));
    assert!(file.exists());
    // A file already there is read whatever the clock.
    fs::write(&file, T0.to_string().as_bytes()).unwrap();
    assert_eq!(first_start(&state, early, false), Some(at(T0)));
    let _ = fs::remove_dir_all(&state);
}

#[test]
fn restore_refuses_overwrite() {
    let home = scratch("restore");
    let t = home_trash(&home);
    fs::create_dir_all(home.join("Documents")).unwrap();
    let original = home.join("Documents/plan.txt");
    binned(&t, "plan.txt", &original, at(T0));
    fs::write(&original, b"the new one").unwrap();

    assert_eq!(restore(&t, "plan.txt".as_ref(), &home), Err(ALREADY_THERE));
    assert_eq!(fs::read(&original).unwrap(), b"the new one");
    assert!(t.root.join("files/plan.txt").exists(), "still in the Bin");
    assert!(t.root.join("info/plan.txt.trashinfo").exists());

    fs::remove_file(&original).unwrap();
    assert_eq!(
        restore(&t, "plan.txt".as_ref(), &home),
        Ok(original.clone())
    );
    assert_eq!(fs::read(&original).unwrap(), b"plan.txt");
    assert!(names_in(&t.root.join("files")).is_empty());
    assert!(names_in(&t.root.join("info")).is_empty());
    let _ = fs::remove_dir_all(&home);
}

/// Restore goes only where the item came from: never into a folder that
/// is gone (it isn't made again), never through a link to somewhere
/// outside home, never for an item without a readable origin.
#[test]
fn restore_refuses_a_missing_folder_a_link_out_of_home_and_no_origin() {
    let home = scratch("restore-refusals");
    let outside = scratch("restore-outside");
    let t = home_trash(&home);

    binned(&t, "a.txt", &home.join("Gone/a.txt"), at(T0));
    assert_eq!(restore(&t, "a.txt".as_ref(), &home), Err(FOLDER_GONE));
    assert!(!home.join("Gone").exists(), "not made");

    symlink(&outside, home.join("Linked")).unwrap();
    binned(&t, "b.txt", &home.join("Linked/b.txt"), at(T0));
    assert_eq!(restore(&t, "b.txt".as_ref(), &home), Err(CANT_RESTORE));
    assert!(
        names_in(&outside).is_empty(),
        "nothing went through the link"
    );

    fs::write(t.root.join("files/c.txt"), b"c").unwrap();
    assert_eq!(restore(&t, "c.txt".as_ref(), &home), Err(NO_ORIGIN));
    write_info(&t, "c.txt", "[Trash Info]\nPath=relative.txt\n");
    assert_eq!(restore(&t, "c.txt".as_ref(), &home), Err(NO_ORIGIN));

    // A link inside home is fine.
    fs::create_dir_all(home.join("Real")).unwrap();
    symlink(home.join("Real"), home.join("Short")).unwrap();
    binned(&t, "d.txt", &home.join("Short/d.txt"), at(T0));
    assert!(restore(&t, "d.txt".as_ref(), &home).is_ok());
    assert!(home.join("Real/d.txt").exists());
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn purge_takes_only_expired_pikko_items_with_their_info() {
    let home = scratch("purge");
    let outside = scratch("purge-outside");
    fs::write(outside.join("keep-me.txt"), b"precious").unwrap();
    fs::create_dir_all(outside.join("dir")).unwrap();
    fs::write(outside.join("dir/inner.txt"), b"precious").unwrap();
    let t = home_trash(&home);
    let first = at(T0);
    let now = at(T0 + 100 * DAY);
    let old = at(T0 + DAY);
    let o = |n: &str| home.join("Downloads").join(n);

    binned(&t, "expired.txt", &o("expired.txt"), old);
    binned(&t, "before-pikko.txt", &o("before-pikko.txt"), at(T0 - DAY));
    binned(&t, "recent.txt", &o("recent.txt"), at(T0 + 90 * DAY));
    binned(&t, "future.txt", &o("future.txt"), at(T0 + 400 * DAY));
    fs::write(t.root.join("files/no-info.txt"), b"x").unwrap();
    fs::write(t.root.join("files/bad-info.txt"), b"x").unwrap();
    write_info(&t, "bad-info.txt", "garbage");
    fs::write(t.root.join("files/no-date.txt"), b"x").unwrap();
    write_info(&t, "no-date.txt", &info_text(&o("no-date.txt"), None));
    // An expired folder holding links out of the trash: the links go,
    // what they point at stays.
    let d = t.root.join("files/old-folder");
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("sub/file.txt"), b"x").unwrap();
    symlink(outside.join("keep-me.txt"), d.join("link-to-file")).unwrap();
    symlink(outside.join("dir"), d.join("sub/link-to-dir")).unwrap();
    write_info(&t, "old-folder", &info_text(&o("old-folder"), Some(old)));
    // An expired item that is itself a link.
    symlink(outside.join("dir"), t.root.join("files/old-link")).unwrap();
    write_info(&t, "old-link", &info_text(&o("old-link"), Some(old)));

    assert_eq!(
        purge(std::slice::from_ref(&t), first, now, &journal(&home)),
        3
    );
    assert_eq!(
        names_in(&t.root.join("files")),
        [
            "bad-info.txt",
            "before-pikko.txt",
            "future.txt",
            "no-date.txt",
            "no-info.txt",
            "recent.txt"
        ]
    );
    assert_eq!(
        names_in(&t.root.join("info")),
        [
            "bad-info.txt.trashinfo",
            "before-pikko.txt.trashinfo",
            "future.txt.trashinfo",
            "no-date.txt.trashinfo",
            "recent.txt.trashinfo"
        ]
    );
    assert_eq!(fs::read(outside.join("keep-me.txt")).unwrap(), b"precious");
    assert_eq!(
        fs::read(outside.join("dir/inner.txt")).unwrap(),
        b"precious"
    );

    // Before Pikko first started by this clock: nothing at all.
    binned(&t, "later.txt", &o("later.txt"), old);
    assert_eq!(
        purge(std::slice::from_ref(&t), first, at(T0 - 1), &journal(&home)),
        0
    );
    assert!(t.root.join("files/later.txt").exists());
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&outside);
}

/// A pass cut short is finished from Pikko's journal: an item renamed
/// aside goes with its info; one already gone loses its info too.
#[test]
fn a_purge_cut_short_is_finished_from_the_journal() {
    let home = scratch("purge-crash");
    let t = home_trash(&home);
    let j = journal(&home);
    binned(&t, "aside.txt", &home.join("aside.txt"), at(T0 + 99 * DAY));
    binned(&t, "gone.txt", &home.join("gone.txt"), at(T0 + 99 * DAY));
    binned(&t, "kept.txt", &home.join("kept.txt"), at(T0 + 99 * DAY));
    let aside = j.stage(&t, "aside.txt".as_ref()).unwrap();
    assert!(aside.to_string_lossy().starts_with(STAGED_PREFIX));
    let gone = j.stage(&t, "gone.txt".as_ref()).unwrap();
    // Cut short after the item went, before its info did.
    fs::remove_file(t.root.join("files").join(&gone)).unwrap();
    // Nothing expired: only the journal's work is done.
    assert_eq!(
        purge(std::slice::from_ref(&t), at(T0), at(T0 + 100 * DAY), &j),
        0
    );
    assert_eq!(names_in(&t.root.join("files")), ["kept.txt"]);
    assert_eq!(names_in(&t.root.join("info")), ["kept.txt.trashinfo"]);
    // The journal is empty: a later pass has nothing more to do.
    assert_eq!(
        purge(std::slice::from_ref(&t), at(T0), at(T0 + 100 * DAY), &j),
        0
    );
    assert_eq!(names_in(&t.root.join("files")), ["kept.txt"]);
    let _ = fs::remove_dir_all(&home);
}

/// A pass cut short after the item and its info both went (only the
/// journal entry left). Meanwhile something new is binned under the same
/// name: its info is written before the item reaches `files`. Finishing
/// the old removal must not take the new item's info.
#[test]
fn finishing_an_old_removal_keeps_a_new_items_info() {
    let home = scratch("purge-race");
    let t = home_trash(&home);
    let j = journal(&home);
    binned(&t, "doc.txt", &home.join("doc.txt"), at(T0 + 99 * DAY));
    let staged = j.stage(&t, "doc.txt".as_ref()).unwrap();
    fs::remove_file(t.root.join("files").join(&staged)).unwrap();
    fs::remove_file(t.root.join("info/doc.txt.trashinfo")).unwrap();
    // The new item: same name, its info first (as GIO bins).
    let new_info = info_text(&home.join("Documents/doc.txt"), Some(at(T0 + 100 * DAY)));
    write_info(&t, "doc.txt", &new_info);
    assert_eq!(
        purge(std::slice::from_ref(&t), at(T0), at(T0 + 100 * DAY), &j),
        0
    );
    assert_eq!(
        fs::read_to_string(t.root.join("info/doc.txt.trashinfo")).unwrap(),
        new_info,
        "the new item's info stays"
    );
    // Then the item arrives; it is listed with its info.
    fs::write(t.root.join("files/doc.txt"), b"new").unwrap();
    let l = list(std::slice::from_ref(&t));
    assert_eq!(l.len(), 1);
    assert!(l[0].info.is_some());
    let _ = fs::remove_dir_all(&home);
}

/// The same, while the item is still aside: its own info goes with it,
/// but only while that info is still the one it was staged with.
#[test]
fn finishing_an_old_removal_takes_only_its_own_info() {
    let home = scratch("purge-own-info");
    let t = home_trash(&home);
    let j = journal(&home);
    binned(&t, "a.txt", &home.join("a.txt"), at(T0 + 99 * DAY));
    // Staged with no info at all: no info is ever removed for it.
    fs::write(t.root.join("files/b.txt"), b"b").unwrap();
    j.stage(&t, "a.txt".as_ref()).unwrap();
    j.stage(&t, "b.txt".as_ref()).unwrap();
    // A new b.txt is being binned: its info is there, the item not yet.
    write_info(
        &t,
        "b.txt",
        &info_text(&home.join("b.txt"), Some(at(T0 + 100 * DAY))),
    );
    assert_eq!(
        purge(std::slice::from_ref(&t), at(T0), at(T0 + 100 * DAY), &j),
        0
    );
    assert!(
        names_in(&t.root.join("files")).is_empty(),
        "both staged items went"
    );
    assert_eq!(
        names_in(&t.root.join("info")),
        ["b.txt.trashinfo"],
        "a's own info went; the new b's stays"
    );
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn remove_takes_an_item_and_its_info_together() {
    let home = scratch("remove");
    let t = home_trash(&home);
    binned(&t, "a.txt", &home.join("a.txt"), at(T0 - 400 * DAY));
    fs::create_dir_all(t.root.join("files/folder/deep")).unwrap();
    fs::write(t.root.join("files/folder/deep/x"), b"x").unwrap();
    write_info(&t, "folder", &info_text(&home.join("folder"), None));
    fs::write(t.root.join("files/orphan"), b"x").unwrap();
    let j = journal(&home);
    for n in ["a.txt", "folder", "orphan"] {
        remove(&t, n.as_ref(), &j).unwrap();
    }
    assert!(names_in(&t.root.join("files")).is_empty());
    assert!(names_in(&t.root.join("info")).is_empty());
    assert!(remove(&t, "../../escape".as_ref(), &j).is_err());
    assert!(remove(&t, "a/b".as_ref(), &j).is_err());
    let _ = fs::remove_dir_all(&home);
}

/// Only the user's own trash folders: the home trash, and a drive's
/// `.Trash-$UID` that is a real folder of this user's (never a link).
#[test]
fn only_the_users_own_trash_folders() {
    let base = scratch("trash-dirs");
    let home = base.join("home/.local/share/Trash");
    fs::create_dir_all(home.join("files")).unwrap();
    let stick = base.join("stick");
    fs::create_dir_all(stick.join(format!(".Trash-{}/files", uid()))).unwrap();
    let linked = base.join("linked");
    fs::create_dir_all(&linked).unwrap();
    symlink(
        stick.join(format!(".Trash-{}", uid())),
        linked.join(format!(".Trash-{}", uid())),
    )
    .unwrap();
    let none = base.join("none");
    fs::create_dir_all(&none).unwrap();

    let dirs = trash_dirs(&home, &[stick.clone(), linked, none], uid());
    let roots: Vec<&Path> = dirs.iter().map(|d| d.root.as_path()).collect();
    assert_eq!(
        roots,
        [
            home.as_path(),
            stick.join(format!(".Trash-{}", uid())).as_path()
        ]
    );
    assert_eq!(dirs[0].topdir, None);
    assert_eq!(dirs[1].topdir.as_deref(), Some(stick.as_path()));
    // Someone else's: not ours (the home trash isn't theirs either).
    assert!(trash_dirs(&home, &[stick], uid() + 1).is_empty());
    // A home trash that is a link isn't used either.
    let other = base.join("other-home/Trash");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    symlink(&home, &other).unwrap();
    assert!(trash_dirs(&other, &[], uid()).is_empty());
    let _ = fs::remove_dir_all(&base);
}

/// What the Bin window lists: each item with a token the host issued,
/// its name and folder as plain text, newest first; only items binned
/// since Pikko first started say when they go.
#[test]
fn the_list_names_items_plainly_with_tokens() {
    let home = scratch("views");
    let t = home_trash(&home);
    let first = at(T0);
    let now = at(T0 + 10 * DAY);
    binned(&t, "old.iso", &home.join("Downloads/old.iso"), at(T0 - DAY));
    binned(
        &t,
        "x.txt",
        // A Linux name can't hold "/": U+2215 stands in (ruling P27).
        &home.join("Docs/<b>x<\u{2215}b>\u{202E}.txt"),
        at(T0 + 8 * DAY),
    );
    let entries = list(std::slice::from_ref(&t));
    let (items, tokens) =
        BinTokens::issue(vec![t.clone()], entries.clone(), &home, Some(first), now);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].name, "<b>x<\u{2215}b>.txt");
    assert_eq!(items[0].place, "~/Docs");
    assert_eq!(items[0].deleted, "Binned 2 days ago");
    assert_eq!(items[0].goes_in_days, Some(28));
    assert_eq!(items[1].name, "old.iso");
    assert_eq!(items[1].place, "~/Downloads");
    assert_eq!(
        items[1].goes_in_days, None,
        "from before Plutos: never goes"
    );
    let (dir, name) = tokens.resolve(&items[0].token).unwrap();
    assert_eq!(dir.root, t.root);
    assert_eq!(name, "x.txt");
    assert!(tokens.resolve("not-a-token").is_none());
    assert_ne!(items[0].token, items[1].token);
    let _ = fs::remove_dir_all(&home);
}

/// Pikko cleans up only names its journal lists: a user's item named
/// like Pikko's own (with or without its info, in the old or the new
/// form) is a user item and follows the normal rules, whatever else is
/// purged or emptied.
#[test]
fn a_user_item_named_like_pikkos_own_is_never_touched() {
    let home = scratch("lookalike");
    let t = home_trash(&home);
    let j = journal(&home);
    let old = at(T0 + DAY);
    let mine = ".pikko-rm.foo".to_owned();
    let nonce = format!("{STAGED_PREFIX}{}", "0".repeat(32));
    binned(&t, "foo", &home.join("foo"), old);
    binned(&t, &mine, &home.join(&mine), at(T0 - 400 * DAY));
    fs::write(t.root.join("files/.pikko-rm.x"), b"x").unwrap();
    fs::write(t.root.join("files").join(&nonce), b"x").unwrap();
    let users = {
        let mut v = vec![mine.clone(), ".pikko-rm.x".to_owned(), nonce.clone()];
        v.sort();
        v
    };
    assert_eq!(
        purge(std::slice::from_ref(&t), at(T0), at(T0 + 100 * DAY), &j),
        1
    );
    assert_eq!(names_in(&t.root.join("files")), users);
    assert_eq!(
        names_in(&t.root.join("info")),
        [format!("{mine}.trashinfo")]
    );
    binned(&t, "foo", &home.join("foo"), old);
    remove(&t, "foo".as_ref(), &j).unwrap();
    assert_eq!(names_in(&t.root.join("files")), users);
    assert_eq!(
        names_in(&t.root.join("info")),
        [format!("{mine}.trashinfo")]
    );
    // They are listed like any item.
    assert_eq!(list(std::slice::from_ref(&t)).len(), 3);
    let _ = fs::remove_dir_all(&home);
}

/// An item that can't be removed whole (too deep) is left as it was:
/// under its name, with its info, listed; and the failure is reported.
#[test]
fn an_item_that_cant_go_whole_stays_whole() {
    let home = scratch("too-deep");
    let t = home_trash(&home);
    let j = journal(&home);
    let mut p = t.root.join("files/deep");
    for _ in 0..140 {
        p.push("d");
    }
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("last.txt"), b"x").unwrap();
    write_info(
        &t,
        "deep",
        &info_text(&home.join("deep"), Some(at(T0 + DAY))),
    );
    assert_eq!(
        purge(std::slice::from_ref(&t), at(T0), at(T0 + 100 * DAY), &j),
        0
    );
    assert!(remove(&t, "deep".as_ref(), &j).is_err());
    assert_eq!(names_in(&t.root.join("files")), ["deep"]);
    assert_eq!(names_in(&t.root.join("info")), ["deep.trashinfo"]);
    assert!(p.join("last.txt").exists(), "nothing inside was deleted");
    assert!(
        !home
            .join(".local/state")
            .join(pikko_shell_core::bin::JOURNAL_FILE)
            .exists(),
        "refused before anything was staged"
    );
    let _ = fs::remove_dir_all(&home);
}

/// Empty Bin deletes exactly the items it asked about.
#[test]
fn empty_deletes_only_what_it_asked_about() {
    let home = scratch("empty");
    let t = home_trash(&home);
    let j = journal(&home);
    binned(&t, "a.txt", &home.join("a.txt"), at(T0));
    binned(&t, "b.txt", &home.join("b.txt"), at(T0));
    let ask = EmptyAsk::of(std::slice::from_ref(&t));
    assert_eq!(ask.count(), 2);
    // b.txt replaced by another item under the same name; c.txt new. The
    // old b.txt stays open meanwhile, so Linux can't give its inode number
    // to the new one at once.
    let _old = fs::File::open(t.root.join("files/b.txt")).unwrap();
    fs::remove_file(t.root.join("files/b.txt")).unwrap();
    fs::write(t.root.join("files/b-new"), b"new").unwrap();
    fs::rename(t.root.join("files/b-new"), t.root.join("files/b.txt")).unwrap();
    binned(&t, "c.txt", &home.join("c.txt"), at(T0));
    assert_eq!(ask.delete(&j), 1);
    assert_eq!(names_in(&t.root.join("files")), ["b.txt", "c.txt"]);
    let _ = fs::remove_dir_all(&home);
}

/// The question pins each item by device, inode, change time and size:
/// Linux hands a freed inode number straight to the next file, so the
/// number alone can name a newer item. An item changed since it was asked
/// about (same inode, new change time) is skipped, never deleted.
#[test]
fn empty_skips_an_item_changed_since_the_question() {
    use std::os::unix::fs::PermissionsExt;
    let home = scratch("empty-ctime");
    let t = home_trash(&home);
    let j = journal(&home);
    binned(&t, "a.txt", &home.join("a.txt"), at(T0));
    binned(&t, "b.txt", &home.join("b.txt"), at(T0));
    let ask = EmptyAsk::of(std::slice::from_ref(&t));
    // Same inode, same size: only its change time moves.
    std::thread::sleep(Duration::from_millis(50));
    let b = t.root.join("files/b.txt");
    let ino = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&b).unwrap());
    fs::set_permissions(&b, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&b, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&fs::metadata(&b).unwrap()),
        ino
    );
    assert_eq!(ask.delete(&j), 1);
    assert_eq!(names_in(&t.root.join("files")), ["b.txt"]);
    assert_eq!(names_in(&t.root.join("info")), ["b.txt.trashinfo"]);
    let _ = fs::remove_dir_all(&home);
}

/// How long until an item goes reads sensibly: at most 30 days (an item
/// dated in the future), and no count while purging is held.
#[test]
fn goes_in_days_reads_sensibly() {
    let home = scratch("goes");
    let t = home_trash(&home);
    binned(
        &t,
        "future.txt",
        &home.join("future.txt"),
        at(T0 + 90 * DAY),
    );
    binned(&t, "now.txt", &home.join("now.txt"), at(T0 + 10 * DAY));
    let entries = list(std::slice::from_ref(&t));
    let goes = |first: Option<SystemTime>, now: u64| {
        let (items, _) = BinTokens::issue(vec![t.clone()], entries.clone(), &home, first, at(now));
        let mut v: Vec<(String, Option<u32>)> = items
            .into_iter()
            .map(|i| (i.name, i.goes_in_days))
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        goes(Some(at(T0)), T0 + 10 * DAY),
        [
            ("future.txt".to_owned(), Some(30)),
            ("now.txt".to_owned(), Some(30))
        ]
    );
    assert_eq!(
        goes(None, T0 + 10 * DAY),
        [
            ("future.txt".to_owned(), None),
            ("now.txt".to_owned(), None)
        ],
        "first start unknown: purging held"
    );
    assert_eq!(
        goes(Some(at(T0)), T0 - DAY),
        [
            ("future.txt".to_owned(), None),
            ("now.txt".to_owned(), None)
        ],
        "the clock reads before first start"
    );
    let _ = fs::remove_dir_all(&home);
}
