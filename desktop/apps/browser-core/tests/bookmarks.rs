//! Bookmarks in `<profile>/bookmarks.sqlite` (the menu and star arrive in 45d).

use pikko_browser_core::bookmarks::Bookmarks;

#[test]
fn bookmark_add_list_remove() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bookmarks.sqlite");
    let b = Bookmarks::open(&path).unwrap();
    assert!(b.list().is_empty());

    let one = b.add("https://one.example/", "One").unwrap();
    let two = b.add("https://two.example/page", "Two").unwrap();
    assert_ne!(one, two);
    // The same address twice is one bookmark.
    assert_eq!(b.add("https://one.example/", "One again").unwrap(), one);

    let list = b.list();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, one);
    assert_eq!(list[0].url, "https://one.example/");
    assert_eq!(list[0].title, "One");
    assert_eq!(list[1].id, two);

    assert_eq!(b.matches("two", 5).len(), 1);
    assert_eq!(b.matches("TWO", 5)[0].id, two);
    assert_eq!(b.matches("example", 1).len(), 1);

    b.remove(one).unwrap();
    let list = b.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, two);
    // Kept on disk.
    drop(b);
    assert_eq!(Bookmarks::open(&path).unwrap().list().len(), 1);
}
