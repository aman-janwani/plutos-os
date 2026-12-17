//! A page may still show a document its window let go of (the next one is on
//! its way, or couldn't be shown). What it saves, keeps or exports then is
//! refused: nothing is written, least of all over the file now open.
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use pikko_app_bridge::roots::Roots;
use pikko_app_bridge::{ExportFormat, SlideExportFormat};
use pikko_apps_core::drafts::current_pid_start;
use pikko_office::slides::PresentingHold;
use pikko_office::{DocsModule, SlidesModule};
use serde_json::Value;

const DOC: &str = "Another document is open here now, so nothing was saved.";
const DECK: &str = "Another deck is open here now, so nothing was saved.";

struct NoHold;
impl PresentingHold for NoHold {
    fn set_presenting(
        &self,
        _on: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
}

/// A home, and an export program that writes the file it is asked for.
fn home(dir: &Path) -> (Roots, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let home = std::fs::canonicalize(dir).unwrap();
    let export = home.join("export.sh");
    std::fs::write(&export, "#!/bin/sh\necho made > \"$3\"\n").unwrap();
    std::fs::set_permissions(&export, std::fs::Permissions::from_mode(0o755)).unwrap();
    (
        Roots {
            home,
            drives: vec![],
        },
        export,
    )
}

fn docs(roots: &Roots, export: &Path) -> Arc<DocsModule> {
    DocsModule::new_with_agent_mode(
        roots.home.join("state/drafts"),
        std::process::id(),
        current_pid_start(),
        export.to_owned(),
        false,
    )
}

/// Every file under the home with its bytes.
fn files(roots: &Roots) -> BTreeMap<PathBuf, Vec<u8>> {
    let (mut out, mut dirs) = (BTreeMap::new(), vec![roots.home.clone()]);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else {
                out.insert(p.clone(), std::fs::read(p).unwrap());
            }
        }
    }
    out
}

/// The calls that weren't refused with `words`.
fn not_refused<const N: usize>(
    calls: [(&'static str, Result<Value, String>); N],
    words: &str,
) -> Vec<&'static str> {
    calls
        .into_iter()
        .filter(|(_, r)| r.as_ref().err().map(String::as_str) != Some(words))
        .map(|(what, _)| what)
        .collect()
}

fn num(r: &Value, key: &str) -> u32 {
    r[key].as_u64().unwrap_or_else(|| panic!("{key} in {r}")) as u32
}

fn wait<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

fn doc_text(title: &str) -> String {
    let mut d = pikko_office::docs::blank();
    d.title = title.to_owned();
    serde_json::to_string(&d).unwrap()
}

fn deck_text(title: &str) -> String {
    let mut d = pikko_office::slides::blank();
    d.title = title.to_owned();
    serde_json::to_string(&d).unwrap()
}

/// Sends `$text` up and ends with `$end`, as document `$id` of window `$win`.
macro_rules! send {
    ($m:expr, $win:expr, $id:expr, $text:expr, |$u:ident| $end:expr) => {{
        let text: String = $text;
        $m.save_begin($win, $id, text.len() as u32).and_then(|r| {
            let $u = num(&r, "upload");
            $m.save_chunk($win, $id, $u, 0, &text)?;
            $end
        })
    }};
}

#[test]
fn nothing_is_written_for_a_document_that_is_not_open_any_more() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let (a, b) = (roots.home.join("a.pikkodoc"), roots.home.join("b.pikkodoc"));
    for (f, title) in [(&b, "B"), (&a, "A")] {
        let doc = num(&m.new_doc(1).unwrap(), "doc");
        m.choose_target(1, doc, f.clone()).unwrap();
        send!(m, 1, doc, doc_text(title), |u| m
            .save_end(1, doc, u, &roots))
        .unwrap();
    }
    let old = num(&m.open(1, &a, &roots).unwrap(), "doc");
    // One of A's uploads was whole when B was opened.
    let mut whole = 0;
    let text = doc_text("A, edited");
    send!(m, 1, old, text.clone(), |u| {
        whole = u;
        Ok(Value::Null)
    })
    .unwrap();
    let now = num(&m.open(1, &b, &roots).unwrap(), "doc");
    assert_ne!(now, old);
    // B is being changed too: its upload and its draft aren't A's to touch.
    let up = num(&m.save_begin(1, now, text.len() as u32).unwrap(), "upload");
    assert_eq!(up, whole, "the numbers start again with each document");
    send!(m, 1, now, doc_text("B, kept"), |u| m.draft_end(1, now, u)).unwrap();
    let before = files(&roots);

    let refused = [
        ("begin", m.save_begin(1, old, 10)),
        ("chunk", m.save_chunk(1, old, whole, 0, &text)),
        ("save", m.save_end(1, old, whole, &roots)),
        ("save as", m.choose_target(1, old, b.clone())),
        ("before save as", m.still_open(1, old).map(|()| Value::Null)),
        ("draft", m.draft_end(1, old, whole)),
        ("draft clear", m.draft_clear(1, old)),
        ("export", wait(m.export(1, old, ExportFormat::Pdf, &roots))),
    ];
    assert_eq!(not_refused(refused, DOC), Vec::<&str>::new());
    assert_eq!(files(&roots), before);
    // B is as it was: its upload, its file and its export.
    m.save_chunk(1, now, up, 0, &text).unwrap();
    assert_eq!(
        m.save_end(1, now, up, &roots).unwrap()["name"],
        "b.pikkodoc"
    );
    assert_eq!(files(&roots)[&a], before[&a]);
    let made = wait(m.export(1, now, ExportFormat::Pdf, &roots)).unwrap();
    assert_eq!(made["name"], "b.pdf");
}

#[test]
fn nothing_is_written_for_a_deck_that_is_not_open_any_more() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = SlidesModule::new(docs(&roots, &export), export, Arc::new(NoHold));
    let (a, b) = (
        roots.home.join("a.pikkoslides"),
        roots.home.join("b.pikkoslides"),
    );
    let mut old = 0;
    for (f, title) in [(&b, "B"), (&a, "A")] {
        old = num(&m.new_deck(1).unwrap(), "doc");
        m.choose_target(1, old, f.clone()).unwrap();
        send!(m, 1, old, deck_text(title), |u| m
            .save_end(1, old, u, &roots))
        .unwrap();
    }
    let now = num(&m.open(1, &b, &roots).unwrap(), "doc");
    let text = deck_text("B, edited");
    let up = num(&m.save_begin(1, now, text.len() as u32).unwrap(), "upload");
    let before = files(&roots);

    let refused = [
        ("begin", m.save_begin(1, old, 10)),
        ("chunk", m.save_chunk(1, old, up, 0, &text)),
        ("save", m.save_end(1, old, up, &roots)),
        ("save as", m.choose_target(1, old, b.clone())),
        ("before save as", m.still_open(1, old).map(|()| Value::Null)),
        (
            "export",
            wait(m.export(1, old, SlideExportFormat::Pdf, &roots)),
        ),
    ];
    assert_eq!(not_refused(refused, DECK), Vec::<&str>::new());
    assert_eq!(files(&roots), before);
    m.save_chunk(1, now, up, 0, &text).unwrap();
    assert_eq!(
        m.save_end(1, now, up, &roots).unwrap()["name"],
        "b.pikkoslides"
    );
    assert_eq!(files(&roots)[&a], before[&a]);
}

/// The text kept for a window comes back as the document it was kept for.
#[test]
fn every_reply_that_shows_a_document_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let f = roots.home.join("a.pikkodoc");
    let first = num(&m.new_doc(1).unwrap(), "doc");
    send!(m, 1, first, doc_text("kept"), |u| m.draft_end(1, first, u)).unwrap();
    // The page started again: the same document, still the window's.
    assert_eq!(num(&m.recover_take(1).unwrap(), "doc"), first);
    m.choose_target(1, first, f.clone()).unwrap();
    send!(m, 1, first, doc_text("A"), |u| m
        .save_end(1, first, u, &roots))
    .unwrap();
    let opened = num(&m.open(1, &f, &roots).unwrap(), "doc");
    assert_ne!(opened, first, "the same file opened again is another one");
    send!(m, 1, opened, doc_text("A2"), |u| m
        .save_end(1, opened, u, &roots))
    .unwrap();
    // Other windows and the other editor never share a name.
    let deck = SlidesModule::new(m.clone(), export, Arc::new(NoHold));
    let other = num(&deck.new_deck(1).unwrap(), "doc");
    assert!(![first, opened].contains(&other));
}

/// A tab left alone while many others came and went lost its session, not its
/// text: Save As still keeps it.
#[test]
fn a_document_whose_session_was_dropped_can_be_saved_as() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let deck = SlidesModule::new(m.clone(), export, Arc::new(NoHold));
    let doc = num(&m.new_doc(1).unwrap(), "doc");
    let show = num(&deck.new_deck(1).unwrap(), "doc");
    for win in 2..40 {
        m.new_doc(win).unwrap();
        deck.new_deck(win).unwrap();
    }
    // The page looks at its file when it is shown again.
    m.look(1, true, &roots).unwrap();
    let (f, g) = (
        roots.home.join("late.pikkodoc"),
        roots.home.join("late.pikkoslides"),
    );
    let e = send!(m, 1, doc, doc_text("late"), |u| m
        .save_end(1, doc, u, &roots))
    .unwrap_err();
    assert_eq!(e, "Choose where to save first.");
    m.choose_target(1, doc, f.clone()).unwrap();
    send!(m, 1, doc, doc_text("late"), |u| m
        .save_end(1, doc, u, &roots))
    .unwrap();
    deck.choose_target(1, show, g.clone()).unwrap();
    send!(deck, 1, show, deck_text("late"), |u| deck
        .save_end(1, show, u, &roots))
    .unwrap();
    assert!(f.exists() && g.exists());
}

/// "Don't save", and an autosave of the same document still comes round while
/// the next one is being chosen. A page that starts again then must get the new
/// document from its file, never the old one's text under the new one's name.
#[test]
fn text_kept_for_one_document_never_comes_back_as_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let (a, b) = (roots.home.join("a.pikkodoc"), roots.home.join("b.pikkodoc"));
    for (f, title) in [(&a, "A"), (&b, "B")] {
        let doc = num(&m.new_doc(1).unwrap(), "doc");
        m.choose_target(1, doc, f.clone()).unwrap();
        send!(m, 1, doc, doc_text(title), |u| m
            .save_end(1, doc, u, &roots))
        .unwrap();
    }
    let mut own = Vec::new();
    for next in ["open", "new", "template"] {
        let doc = num(&m.open(1, &a, &roots).unwrap(), "doc");
        m.draft_clear(1, doc).unwrap();
        send!(m, 1, doc, doc_text("A, not to be saved"), |u| m
            .draft_end(1, doc, u))
        .unwrap();
        assert_eq!(m.recover_find(1)["own"], true, "A is still the window's");
        match next {
            "open" => m.open(1, &b, &roots),
            "new" => m.new_doc(1),
            _ => m.new_from_template(1, &b, "Essay"),
        }
        .unwrap();
        if m.recover_find(1)["own"] == true {
            own.push(next);
        }
    }
    assert_eq!(own, Vec::<&str>::new(), "A's text is B's now");
}

/// The window's own text that can't be read is nobody's to lose: the next
/// document doesn't take its place, and it isn't taken for that one's.
#[test]
fn own_text_that_cannot_be_read_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let doc = num(&m.new_doc(1).unwrap(), "doc");
    let text = "not a document".to_owned();
    send!(m, 1, doc, text.clone(), |u| m.draft_end(1, doc, u)).unwrap();
    m.recover_take(1).unwrap_err();
    let next = num(&m.new_doc(1).unwrap(), "doc");
    assert_eq!(m.recover_find(1), serde_json::json!({ "found": false }));
    send!(m, 1, next, doc_text("next"), |u| m.draft_end(1, next, u)).unwrap();
    let kept = files(&roots)
        .into_values()
        .any(|b| String::from_utf8_lossy(&b).contains(&text));
    assert!(kept);
}

/// The host gave a page that started again its own text, and can't know whether
/// it arrived. Until the page says something of it, it is not given up.
#[test]
fn own_text_the_page_never_showed_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let kept = |what: &str| {
        files(&roots)
            .into_values()
            .any(|b| String::from_utf8_lossy(&b).contains(what))
    };
    let doc = num(&m.new_doc(1).unwrap(), "doc");
    send!(m, 1, doc, doc_text("mine"), |u| m.draft_end(1, doc, u)).unwrap();
    m.recover_take(1).unwrap();
    m.new_doc(1).unwrap();
    assert!(kept("mine"));
    assert_eq!(m.recover_find(1), serde_json::json!({ "found": false }));
    // "Don't save" was said of it, or it was shown and changed since: it goes.
    for said in ["drop", "change"] {
        let doc = num(&m.new_doc(2).unwrap(), "doc");
        send!(m, 2, doc, doc_text(said), |u| m.draft_end(2, doc, u)).unwrap();
        m.recover_take(2).unwrap();
        if said == "drop" {
            m.draft_clear(2, doc).unwrap();
        } else {
            send!(m, 2, doc, doc_text(said), |u| m.draft_end(2, doc, u)).unwrap();
        }
        m.new_doc(2).unwrap();
        assert!(!kept(said), "{said}");
    }
}

/// A picture chosen for one document isn't put in the next.
#[test]
fn a_picture_goes_only_into_the_document_it_was_chosen_for() {
    let dir = tempfile::tempdir().unwrap();
    let (roots, export) = home(dir.path());
    let m = docs(&roots, &export);
    let deck = SlidesModule::new(m.clone(), export, Arc::new(NoHold));
    let picture = roots.home.join("dot.png");
    std::fs::write(&picture, DOT).unwrap();

    let old = num(&m.new_doc(1).unwrap(), "doc");
    let now = num(&m.new_doc(1).unwrap(), "doc");
    assert_eq!(
        m.add_image(1, old, &picture, &roots).unwrap_err(),
        "Another document is open here now, so the picture wasn't added."
    );
    let r = m.add_image(1, now, &picture, &roots).unwrap();
    assert!(r["asset"].is_string());

    let old = num(&deck.new_deck(1).unwrap(), "doc");
    let now = num(&deck.new_deck(1).unwrap(), "doc");
    assert_eq!(
        deck.add_image(1, old, &picture, &roots).unwrap_err(),
        "Another deck is open here now, so the picture wasn't added."
    );
    let r = deck.add_image(1, now, &picture, &roots).unwrap();
    assert!(r["asset"].is_string());
}

/// A PNG of one dot.
const DOT: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, b'I', b'D', b'A', b'T',
    0x78, 0x9c, 0x63, 0xf8, 0xff, 0xff, 0xff, 0x7f, 0, 0x09, 0xfb, 0x03, 0xfd, 0x05, 0x43, 0x45,
    0xca, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];
