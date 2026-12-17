//! History in `<profile>/history.sqlite`, and clearing it.

use pikko_browser_core::bookmarks::Bookmarks;
use pikko_browser_core::history::History;
use pikko_browser_core::omnibox::{Omnibox, Suggestion};
use pikko_browser_core::tabs::Tabs;

#[test]
fn visits_are_counted_and_ranked() {
    let dir = tempfile::tempdir().unwrap();
    let h = History::open(&dir.path().join("history.sqlite")).unwrap();
    h.visit("https://a.example/", "Alpha", 10).unwrap();
    h.visit("https://b.example/alpha", "Bee", 20).unwrap();
    h.visit("https://b.example/alpha", "Bee page", 30).unwrap();
    // Only web pages are kept.
    h.visit("about:blank", "", 40).unwrap();
    h.visit("file:///home/me/x.html", "x", 40).unwrap();
    h.visit("data:text/html,hi", "", 40).unwrap();

    let m = h.matches("alpha", 10);
    assert_eq!(m.len(), 2);
    let bee = m
        .iter()
        .find(|v| v.url == "https://b.example/alpha")
        .unwrap();
    assert_eq!(bee.visits, 2);
    assert_eq!(bee.title, "Bee page");
    assert_eq!(bee.last_ms, 30);
    assert!(h.matches("blank", 10).is_empty());
    assert!(h.matches("home", 10).is_empty());
    assert_eq!(h.matches("example", 1).len(), 1);
    // A host that starts with the words comes first.
    assert_eq!(h.matches("a.ex", 10)[0].url, "https://a.example/");
}

#[test]
fn history_survives_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    History::open(&path)
        .unwrap()
        .visit("https://kept.example/", "Kept", 1)
        .unwrap();
    assert_eq!(History::open(&path).unwrap().matches("kept", 5).len(), 1);
}

#[test]
fn clear_history_clears_all() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let history = History::open(&path).unwrap();
    let bookmarks = Bookmarks::open(&dir.path().join("bookmarks.sqlite")).unwrap();
    let mut tabs = Tabs::new();

    history
        .visit("https://secret.example/one", "Secret one", 1)
        .unwrap();
    let a = tabs.open("https://secret.example/one", None);
    tabs.set_page(a, "https://secret.example/one", "Secret one");
    tabs.set_back_list(a, b"back list of a".to_vec());
    let b = tabs.open("https://secret.example/two", Some(a));
    tabs.set_back_list(b, b"back list of b".to_vec());
    tabs.close(b).unwrap();

    history.clear().unwrap();
    tabs.forget_history();

    // Visits and suggestions.
    assert!(history.matches("secret", 10).is_empty());
    assert!(
        History::open(&path)
            .unwrap()
            .matches("secret", 10)
            .is_empty()
    );
    let omni = Omnibox::new(&history, &bookmarks);
    assert_eq!(
        omni.suggest("secret"),
        vec![Suggestion::Search {
            words: "secret".into()
        }]
    );
    // Closed tabs.
    assert_eq!(tabs.reopen(), None);
    // The saved back lists: the open tab keeps its page, not its past.
    let saved = tabs.saved();
    assert_eq!(saved.id, 1);
    assert_eq!(saved.tabs.len(), 1);
    assert_eq!(saved.tabs[0].url, "https://secret.example/one");
    assert!(saved.tabs[0].state.is_empty());
    assert!(tabs.page(a).unwrap().state.is_empty());
    // Nothing of it is left in the file's free pages either.
    drop(history);
    let raw = std::fs::read(&path).unwrap();
    assert!(
        !raw.windows(b"secret.example".len())
            .any(|w| w == b"secret.example"),
        "the cleared address is still in history.sqlite"
    );
}
