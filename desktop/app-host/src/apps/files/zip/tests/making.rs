//! Making zips in Files.

use super::compress::{self, Held};
use super::*;
use crate::apps::files::NOT_THERE;
use pikko_app_bridge::PasteMode;

const STOPPED: &str = "Stopped. No zip was made.";
const FOLDER_GONE: &str = "The folder isn't there any more, so no zip was made.";

impl Desk {
    /// Puts a file at `at`, seen from the folder all of the test is in.
    fn file(&self, at: &str, text: &str) {
        let at = self.root.join(at);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, text).unwrap();
    }

    fn compress(&mut self, items: &[&str]) -> Result<ExtractReply, String> {
        let token = |at: &&str| self.token(&self.root.join(at));
        let tokens = items.iter().map(token).collect();
        self.call(AppCall::FilesCompress { tokens })
    }

    /// Starts, and does `what` as soon as `files` files are in the zip.
    fn compress_and(
        &mut self,
        items: &[&str],
        files: u32,
        what: impl FnOnce(&Far) + Send + 'static,
    ) {
        let gate = self.files.jobs.gate.clone();
        let shut = gate.lock().unwrap();
        self.compress(items).unwrap();
        self.once(files, what);
        drop(shut);
    }

    /// Makes a zip, and gives what the page is told of it.
    fn made(&mut self, items: &[&str]) -> JobEnd {
        assert_eq!(self.compress(items), Ok(ExtractReply::Started));
        let mut results = self.results();
        assert_eq!(results.len(), 1);
        results.remove(0)
    }

    /// The files in a zip, as their paths there.
    fn names(&self, zip: &str) -> Vec<String> {
        let mut zip = File::open(self.root.join(zip)).unwrap();
        let plan = zips::look(&mut zip, "", &|| true).unwrap();
        plan.first_names(99)
    }

    fn rename(&mut self, at: &str, name: &str) {
        let token = self.token(&self.root.join(at));
        let name = name.to_owned();
        self.call::<Value>(AppCall::FilesRename { token, name })
            .unwrap();
    }
}

#[test]
fn compress_then_undo() {
    let mut desk = Desk::new();
    desk.file("home/அறிக்கை/notes.txt", "Bring the blue towel.\n");
    desk.file("home/அறிக்கை/day 1/.beach 🏖.txt", "Sand everywhere.\n");
    fs::create_dir(desk.home.join("அறிக்கை/day 2")).unwrap();
    let end = desk.made(&["home/அறிக்கை"]);
    assert_eq!(end.message, "அறிக்கை.zip is ready.");
    assert!(end.undoable && end.rename);
    let made = end.made.unwrap();
    assert_eq!((made.name.as_str(), made.is_dir), ("அறிக்கை.zip", false));
    let zip = TokenTarget::Path(desk.home.join("அறிக்கை.zip"));
    assert_eq!(desk.target(&made.token), zip);
    let place = desk.target(&end.place.unwrap());
    assert_eq!(place, TokenTarget::Place("home".into()));

    // It comes out as it went in.
    desk.start(&made.token);
    let out = desk.results().remove(0);
    assert_eq!(out.message, "அறிக்கை (2) is ready.");
    assert!(!out.rename);
    let there = ["day 1", "day 1/.beach 🏖.txt", "day 2", "notes.txt"];
    assert_eq!(desk.tree("home/அறிக்கை"), there);
    assert_eq!(desk.tree("home/அறிக்கை (2)"), there);

    // Its own Undo, whatever came after it.
    let undo = AppCall::FilesJobUndo { job: end.job };
    assert_eq!(desk.undo(undo).0, "Undone.");
    assert!(desk.root.join("bin/அறிக்கை.zip").is_file());
    assert!(!desk.home.join("அறிக்கை.zip").exists());
    assert_eq!(desk.undo(AppCall::FilesUndo).0, "Undone.");
    assert_eq!(desk.tree("home/அறிக்கை"), there);
    assert!(!desk.home.join("அறிக்கை (2)").exists());
    assert_eq!(desk.undo(AppCall::FilesUndo).0, NOTHING);
}

#[test]
fn compress_beside_the_first_item() {
    let mut desk = Desk::new();
    desk.file("home/Post/b.txt", "b");
    desk.file("home/a.txt", "a");
    desk.file("home/Post/2026/b.txt", "another b");
    let all = ["home/Post/b.txt", "home/a.txt", "home/Post/2026/b.txt"];
    let end = desk.made(&all);
    assert_eq!(end.message, "Archive.zip is ready.");
    let place = desk.target(&end.place.unwrap());
    assert_eq!(place, TokenTarget::Path(desk.home.join("Post")));
    let inside = ["a.txt", "b (2).txt", "b.txt"];
    assert_eq!(desk.names("home/Post/Archive.zip"), inside);
    // One thing gives it its name, without the ending, and nothing that is
    // there is replaced.
    for zip in ["b.zip", "b (2).zip"] {
        let end = desk.made(&["home/Post/b.txt"]);
        assert_eq!(end.message, format!("{zip} is ready."));
    }
    // Chosen twice, it is in there once, and it is still only one thing.
    let end = desk.made(&["home/a.txt", "home/a.txt"]);
    assert_eq!(end.message, "a.zip is ready.");
    assert_eq!(desk.names("home/a.zip"), ["a.txt"]);
}

#[test]
fn compress_and_extract_share_the_queue() {
    let mut desk = Desk::new();
    let zip = desk.zip("home/Goa trip.zip", &goa());
    desk.file("home/a.txt", "a");
    desk.file("home/b.txt", "b");
    let gate = desk.files.jobs.gate.clone();
    let shut = gate.lock().unwrap();
    desk.start(&zip);
    // Two presses are one job.
    for _ in 0..2 {
        let started = desk.compress(&["home/a.txt", "home/b.txt"]);
        assert_eq!(started, Ok(ExtractReply::Started));
    }
    desk.compress(&["home/a.txt"]).unwrap();
    let jobs = desk.jobs().jobs;
    let seen: Vec<_> = jobs
        .iter()
        .map(|j| (j.title.as_str(), j.state, j.of))
        .collect();
    let wanted = [
        ("Extracting Goa trip.zip", JobState::Running, 2),
        // Nobody has counted these yet.
        ("Compressing 2 items", JobState::Waiting, 0),
        ("Compressing a.txt", JobState::Waiting, 0),
    ];
    assert_eq!(seen, wanted);
    drop(shut);
    let ready = [
        "Goa trip is ready.",
        "Archive.zip is ready.",
        "a.zip is ready.",
    ];
    assert_eq!(desk.messages(), ready);
}

#[test]
fn cancel_in_the_middle_leaves_no_zip() {
    let mut desk = Desk::new();
    desk.file("home/Big/zeros.txt", "");
    let big = File::options()
        .write(true)
        .open(desk.home.join("Big/zeros.txt"))
        .unwrap();
    // It would take hours.
    big.set_len(1 << 40).unwrap();
    desk.compress(&["home/Big"]).unwrap();
    desk.until("it reads", |d| {
        let far = d.files.jobs.line.borrow()[0].far.clone();
        far.bytes.load(Relaxed) > 0
    });
    let running = desk.jobs().jobs.remove(0);
    let seen = (
        running.title.as_str(),
        running.state,
        running.files,
        running.of,
    );
    assert_eq!(seen, ("Compressing Big", JobState::Running, 0, 1));
    let job = running.job;
    desk.call::<Value>(AppCall::FilesJobCancel { job }).unwrap();
    assert_eq!(desk.messages(), [STOPPED]);
    assert_eq!(desk.tree("home"), ["Big", "Big/zeros.txt"]);
    let undo = AppCall::FilesJobUndo { job };
    assert_eq!(desk.undo(undo).0, NOTHING);
}

#[test]
fn cancel_before_its_turn_says_the_same() {
    let mut desk = Desk::new();
    let zip = desk.zip("home/Goa trip.zip", &goa());
    desk.file("home/a.txt", "a");
    let gate = desk.files.jobs.gate.clone();
    let shut = gate.lock().unwrap();
    desk.start(&zip);
    desk.compress(&["home/a.txt"]).unwrap();
    let job = desk.jobs().jobs[1].job;
    desk.call::<Value>(AppCall::FilesJobCancel { job }).unwrap();
    assert_eq!(desk.jobs().ended[0].message, STOPPED);
    drop(shut);
    assert_eq!(desk.messages(), ["Goa trip is ready."]);
}

#[test]
fn what_cannot_be_compressed_says_so_at_once() {
    let mut desk = Desk::new();
    desk.file("mail/a.txt", "private");
    desk.file("home/a.txt", "a");
    symlink(desk.root.join("mail"), desk.home.join("link")).unwrap();
    let all: [(&[&str], &str); 6] = [
        (&[], "Nothing is selected."),
        (&["home/gone.txt"], NOT_THERE),
        (&["home/a.txt", "home/gone.txt"], NOT_THERE),
        (&["home/a.txt", "mail/a.txt"], OUTSIDE),
        (&["home/link/a.txt"], OUTSIDE),
        (&["home"], OUTSIDE),
    ];
    for (items, why) in all {
        assert_eq!(desk.compress(items), Err(why.into()), "{items:?}");
    }
    assert_eq!(desk.jobs(), JobsView::default());
    assert_eq!(desk.tree("home"), ["a.txt", "link"]);
}

#[test]
fn links_stay_out_and_are_counted() {
    let mut desk = Desk::new();
    desk.file("mail/a.txt", "private");
    desk.file("home/Report/b.txt", "b");
    let mail = desk.root.join("mail");
    symlink(&mail, desk.home.join("Report/folder")).unwrap();
    symlink(mail.join("a.txt"), desk.home.join("Report/a.txt")).unwrap();
    let end = desk.made(&["home/Report"]);
    let ready = "Report.zip is ready. 2 links were left out.";
    assert_eq!(end.message, ready);
    assert_eq!(desk.names("home/Report.zip"), ["b.txt"]);

    let end = desk.made(&["home/Report/a.txt"]);
    let nothing = "There is nothing to compress here. 1 link was left out.";
    assert_eq!(end.message, nothing);
    assert_eq!((end.undoable, end.rename, end.made), (false, false, None));
    // Nobody has a page in these tests, so it is said in a notification.
    let said = [ready.to_owned(), format!("a.zip: {nothing}")];
    assert_eq!(*desk.said.borrow(), said);
}

#[test]
fn undo_finds_the_new_zip_under_its_new_name() {
    let mut desk = Desk::new();
    desk.file("home/Post/Report.pdf", "r");
    let job = desk.made(&["home/Post/Report.pdf"]).job;
    desk.rename("home/Post/Report.zip", "For Priya.zip");
    let items = vec![desk.token(&desk.home.join("Post/For Priya.zip"))];
    let mode = PasteMode::Move;
    desk.call::<Value>(AppCall::FilesClipboardSet { items, mode })
        .unwrap();
    fs::create_dir(desk.home.join("Out")).unwrap();
    let dest = desk.token(&desk.home.join("Out"));
    let pasted: FilesDone = desk.call(AppCall::FilesPaste { dest }).unwrap();
    assert_eq!(pasted.message, "Moved 1 item.");
    desk.rename("home/Out", "Sent");
    let there = ["Post", "Post/Report.pdf", "Sent", "Sent/For Priya.zip"];
    assert_eq!(desk.tree("home"), there);
    assert_eq!(desk.undo(AppCall::FilesJobUndo { job }).0, "Undone.");
    assert_eq!(desk.tree("bin"), ["For Priya.zip"]);
    // Ctrl+Z goes on with what isn't only about the zip.
    assert_eq!(desk.undo(AppCall::FilesUndo).0, "Undone.");
    assert_eq!(desk.tree("home"), ["Out", "Post", "Post/Report.pdf"]);
    assert_eq!(desk.undo(AppCall::FilesUndo).0, NOTHING);
}

#[test]
fn undo_after_a_new_name_was_taken_back() {
    let mut desk = Desk::new();
    desk.file("home/Report.pdf", "r");
    let job = desk.made(&["home/Report.pdf"]).job;
    desk.rename("home/Report.zip", "For Priya.zip");
    assert_eq!(desk.undo(AppCall::FilesUndo).0, "Undone.");
    assert_eq!(desk.tree("home"), ["Report.pdf", "Report.zip"]);
    assert_eq!(desk.undo(AppCall::FilesJobUndo { job }).0, "Undone.");
    assert_eq!(desk.tree("home"), ["Report.pdf"]);
    assert_eq!(desk.tree("bin"), ["Report.zip"]);
    assert_eq!(desk.undo(AppCall::FilesUndo).0, NOTHING);
}

/// The zip is gone, and something else has its name now.
#[test]
fn undo_takes_nothing_else_for_the_zip() {
    let mut desk = Desk::new();
    desk.file("home/Report.pdf", "r");
    desk.file("home/mine.zip", "mine");
    let job = desk.made(&["home/Report.pdf"]).job;
    fs::remove_file(desk.home.join("Report.zip")).unwrap();
    desk.rename("home/mine.zip", "Report.zip");
    assert_eq!(desk.undo(AppCall::FilesJobUndo { job }).0, NOTHING);
    assert_eq!(desk.tree("home"), ["Report.pdf", "Report.zip"]);
}

/// The zip went away without Files, and another one has its name now: Undo
/// leaves that one alone, Ctrl+Z too.
#[test]
fn undo_leaves_another_zip_with_its_name_alone() {
    const OTHER: &str = "Report.zip isn't the zip that was made, so it was left as it is.";
    for (gone, pasted, own) in [
        ("moved", false, true),
        ("deleted", false, true),
        ("moved", true, true),
        ("deleted", false, false),
        ("moved", false, false),
    ] {
        let mut desk = Desk::new();
        desk.file("home/Report.pdf", "r");
        desk.file("home/Other/Report.zip", "someone else's");
        let job = desk.made(&["home/Report.pdf"]).job;
        let zip = desk.home.join("Report.zip");
        // A new file can get the number of one that was removed: its birth
        // tells them apart, and that clock moves a few times a second.
        std::thread::sleep(Duration::from_millis(20));
        match gone {
            "moved" => fs::rename(&zip, desk.home.join("Other/Kept.zip")).unwrap(),
            _ => fs::remove_file(&zip).unwrap(),
        }
        if pasted {
            let items = vec![desk.token(&desk.home.join("Other/Report.zip"))];
            let mode = PasteMode::Copy;
            desk.call::<Value>(AppCall::FilesClipboardSet { items, mode })
                .unwrap();
            let dest = desk.token(&desk.home);
            let done: FilesDone = desk.call(AppCall::FilesPaste { dest }).unwrap();
            assert_eq!(done.message, "Copied 1 item.");
        } else {
            fs::write(&zip, "someone else's").unwrap();
        }
        let undo = match own {
            true => AppCall::FilesJobUndo { job },
            false => AppCall::FilesUndo,
        };
        let case = format!("{gone}, pasted {pasted}, its own Undo {own}");
        assert_eq!(desk.undo(undo), (OTHER.to_owned(), 0), "{case}");
        assert_eq!(
            fs::read_to_string(&zip).unwrap(),
            "someone else's",
            "{case}"
        );
        assert!(desk.tree("bin").is_empty(), "{case}");
    }
}

#[test]
fn what_is_gone_when_its_turn_comes() {
    let mut desk = Desk::new();
    desk.file("home/Report/day 1/a.txt", "a");
    desk.file("home/Report/b.txt", "b");
    desk.file("home/Post/c.txt", "c");
    let gate = desk.files.jobs.gate.clone();
    let shut = gate.lock().unwrap();
    for items in [&["home/Report/b.txt"], &["home/Post/c.txt"]] {
        desk.compress(items).unwrap();
    }
    fs::remove_file(desk.home.join("Report/b.txt")).unwrap();
    // A link in the place of the folder isn't followed.
    fs::rename(desk.home.join("Post"), desk.root.join("mail/Post")).unwrap();
    symlink(desk.root.join("mail/Post"), desk.home.join("Post")).unwrap();
    drop(shut);
    let why = [
        "Plutos couldn't read b.txt, so no zip was made.",
        FOLDER_GONE,
    ];
    assert_eq!(desk.messages(), why);
    assert_eq!(
        desk.tree("home"),
        ["Post", "Report", "Report/day 1", "Report/day 1/a.txt"]
    );
    assert_eq!(desk.tree("mail"), ["Post", "Post/c.txt"]);
}

#[test]
fn a_stick_that_is_pulled_out_says_so() {
    let mut desk = Desk::new();
    let stick = desk.root.join("media/STICK");
    desk.file("media/STICK/Report/a.txt", "a");
    desk.file("home/b.txt", "b");
    desk.stick(Some(&stick));
    let gate = desk.files.jobs.gate.clone();
    let shut = gate.lock().unwrap();
    // Both what is read there and what is written there.
    desk.compress(&["home/b.txt", "media/STICK/Report"])
        .unwrap();
    desk.compress(&["media/STICK/Report"]).unwrap();
    fs::remove_dir_all(&stick).unwrap();
    desk.sticks.0.borrow_mut().clear();
    drop(shut);
    assert_eq!(desk.messages(), [compress::DRIVE_GONE; 2]);
    assert_eq!(desk.tree("home"), ["b.txt"]);
}

/// What was half-made may still be on the stick, so it stays on the list.
#[test]
fn a_stick_pulled_out_halfway_says_so() {
    let mut desk = Desk::new();
    let stick = desk.root.join("media/STICK");
    desk.file("media/STICK/Report/a.txt", "a");
    desk.file("media/STICK/Report/b.txt", "b");
    desk.stick(Some(&stick));
    let (at, (say, part)) = (stick.clone(), mpsc::channel());
    desk.compress_and(&["media/STICK/Report"], 1, move |_| {
        say.send(half_made(&at)).unwrap();
        fs::remove_dir_all(&at).unwrap();
    });
    desk.sticks.0.borrow_mut().clear();
    let said: Vec<_> = desk.ends().into_iter().map(|e| e.message).collect();
    assert_eq!(said, [compress::DRIVE_GONE]);
    let left: Vec<_> = desk.parts().iter().map(|p| part_at(p).unwrap()).collect();
    assert_eq!(left, [part.recv().unwrap()]);
    // It is there at the next start, and goes.
    fs::create_dir(&stick).unwrap();
    fs::write(&left[0], "PK").unwrap();
    desk.files.jobs.parts.clean(&desk.parts());
    assert_eq!(desk.parts(), [""; 0]);
    assert_eq!(desk.tree("media"), ["STICK"]);
}

/// The new zip doesn't go where the old name leads now, and what was
/// half-made goes away where the folder is.
#[test]
fn a_folder_that_moves_meanwhile_keeps_no_zip() {
    for files in [1, 2] {
        for instead in ["nothing", "a link", "a folder"] {
            let mut desk = Desk::new();
            desk.file("home/Post/Report/a.txt", "a");
            desk.file("home/Post/Report/b.txt", "b");
            let mail = desk.root.join("mail");
            let [post, old] = ["Post", "Old"].map(|n| desk.home.join(n));
            desk.compress_and(&["home/Post/Report"], files, move |_| {
                fs::rename(&post, old).unwrap();
                match instead {
                    "a link" => symlink(mail, post).unwrap(),
                    "a folder" => fs::create_dir(post).unwrap(),
                    _ => {}
                }
            });
            let said: Vec<_> = desk.ends().into_iter().map(|e| e.message).collect();
            assert_eq!(said, [FOLDER_GONE], "{files} {instead}");
            let there = ["Report", "Report/a.txt", "Report/b.txt"];
            assert_eq!(desk.tree("home/Old"), there);
            assert_eq!(desk.tree("mail"), [""; 0]);
            if instead == "a folder" {
                assert_eq!(desk.tree("home/Post"), [""; 0]);
            }
        }
    }
}

/// Another program puts links in the place of folders and files while a zip
/// is being made. Nothing they lead to may be in it.
#[test]
fn what_is_swapped_for_a_link_is_not_read() {
    for (at, link, why) in [
        ("Report/day 1", "mail", "Report/day 1/a.txt"),
        ("Report/day 1/a.txt", "mail/a.txt", "Report/day 1/a.txt"),
        ("Report/b.txt", "mail/a.txt", "Report/b.txt"),
        ("Report", "mail", "Report/b.txt"),
    ] {
        let desk = Desk::new();
        for private in ["mail/a.txt", "mail/b.txt", "mail/day 1/a.txt"] {
            desk.file(private, "private");
        }
        desk.file("home/Report/b.txt", "b");
        desk.file("home/Report/day 1/a.txt", "a");
        let swapped = Cell::new(false);
        let swap = || {
            if !swapped.replace(true) {
                let at = desk.home.join(at);
                fs::rename(&at, desk.root.join("bin/away")).unwrap();
                symlink(desk.root.join(link), &at).unwrap();
            }
        };
        let disk = Place::open(&desk.home).unwrap();
        let part = desk.home.join("part");
        let items = [desk.home.join("Report")];
        let from = Held::of(&items).unwrap();
        let load = zips::gather(&items, &from, &|| true).unwrap();
        let e = zips::compress(load, &from, &part, false, &disk, &mut |_| {
            swap();
            true
        })
        .unwrap_err();
        let why = format!("Plutos couldn't read {why}, so no zip was made.");
        assert_eq!(compress::words(&e), why, "{at}");
        assert!(!part.exists());
    }
}

#[test]
fn a_folder_swapped_while_it_is_counted_is_not_read() {
    let desk = Desk::new();
    desk.file("mail/a.txt", "private");
    desk.file("home/Report/b.txt", "b");
    desk.file("home/Report/day 1/a.txt", "a");
    let items = [desk.home.join("Report")];
    let from = Held::of(&items).unwrap();
    let asked = Cell::new(0);
    let go_on = || {
        asked.set(asked.get() + 1);
        // All of `Report` is seen, and nothing in it is open yet.
        if asked.get() == 3 {
            let at = desk.home.join("Report/day 1");
            fs::rename(&at, desk.root.join("bin/away")).unwrap();
            symlink(desk.root.join("mail"), &at).unwrap();
        }
        true
    };
    let e = zips::gather(&items, &from, &go_on).unwrap_err();
    let why = "Plutos couldn't read Report/day 1, so no zip was made.";
    assert_eq!(compress::words(&e), why);
}

#[test]
fn the_folder_around_it_is_held() {
    let desk = Desk::new();
    desk.file("mail/Report/a.txt", "private, and longer");
    desk.file("home/Post/Report/a.txt", "a");
    let items = [desk.home.join("Post/Report")];
    let from = Held::of(&items).unwrap();
    let post = desk.home.join("Post");
    fs::rename(&post, desk.home.join("Mail")).unwrap();
    symlink(desk.root.join("mail"), &post).unwrap();
    let load = zips::gather(&items, &from, &|| true).unwrap();
    assert_eq!((load.files(), load.size()), (1, 1));
    // From then on it can't be reached at all.
    assert!(Held::of(&items).is_err());
    // Things from several places are read from the folder around them all.
    desk.file("home/a.txt", "a");
    let items = [desk.home.join("Mail/Report"), desk.home.join("a.txt")];
    let from = Held::of(&items).unwrap();
    let load = zips::gather(&items, &from, &|| true).unwrap();
    assert_eq!((load.files(), load.size()), (2, 2));
    let items = [desk.root.join("mail/Report"), desk.home.join("a.txt")];
    let from = Held::of(&items).unwrap();
    assert_eq!(zips::gather(&items, &from, &|| true).unwrap().files(), 2);
}
