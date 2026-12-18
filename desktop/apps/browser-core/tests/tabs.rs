//! The tab list: order, the front tab, closing and reopening.

use pikko_browser_core::tabs::{CLOSED_KEPT, TabId, Tabs, WindowId};

fn urls(t: &Tabs) -> Vec<String> {
    t.list()
        .iter()
        .map(|s| t.page(s.id).unwrap().url.clone())
        .collect()
}

#[test]
fn open_after_switch_and_move() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    assert_eq!(t.front(), a, "the first tab is the front tab");
    let b = t.open("https://b.example/", None);
    let c = t.open("https://c.example/", Some(a));
    assert_eq!(
        urls(&t),
        [
            "https://a.example/",
            "https://c.example/",
            "https://b.example/"
        ]
    );
    assert_eq!(t.front(), a, "opening does not switch");

    t.set_now(5_000);
    t.switch(b);
    assert_eq!(t.front(), b);
    let fronts: Vec<bool> = t.list().iter().map(|s| s.front).collect();
    assert_eq!(fronts, [false, false, true]);
    assert_eq!(t.list()[2].last_shown_ms, 5_000);
    assert!(t.list().iter().all(|s| s.awake));

    t.move_to(b, 0);
    assert_eq!(t.list()[0].id, b);
    t.move_to(a, 99);
    assert_eq!(t.list()[2].id, a);
    assert_eq!(t.list().iter().map(|s| s.id).collect::<Vec<_>>(), [b, c, a]);

    // An id that names no tab changes nothing.
    t.switch(TabId(999));
    assert_eq!(t.front(), b);
    assert!(t.close(TabId(999)).is_none());
}

#[test]
fn closing_the_front_tab_shows_its_neighbour() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let b = t.open("https://b.example/", Some(a));
    let c = t.open("https://c.example/", Some(b));
    t.switch(b);
    t.close(b).unwrap();
    assert_eq!(t.front(), c, "the tab to the right");
    t.close(c).unwrap();
    assert_eq!(t.front(), a, "or the one to the left");
    t.close(a).unwrap();
    assert!(t.list().is_empty());
}

#[test]
fn closed_tab_reopens_with_its_history() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let b = t.open("https://b.example/", Some(a));
    let _c = t.open("https://c.example/", Some(b));
    t.set_page(b, "https://b.example/third", "Third page of B");
    t.set_back_list(b, vec![1, 2, 3, 4]);

    let closed = t.close(b).unwrap();
    assert_eq!(closed.page.url, "https://b.example/third");
    assert_eq!(closed.index, 1);
    assert_eq!(t.list().len(), 2);

    let again = t.reopen().unwrap();
    assert_ne!(again, b, "a reopened tab gets a new id");
    assert_eq!(t.front(), again);
    assert_eq!(t.list()[1].id, again, "back where it was");
    let page = t.page(again).unwrap();
    assert_eq!(page.url, "https://b.example/third");
    assert_eq!(page.title, "Third page of B");
    assert_eq!(page.state, vec![1, 2, 3, 4], "with its back list");
    assert_eq!(t.reopen(), None);

    // Only the last ten are kept, newest first.
    for i in 0..12 {
        let id = t.open(&format!("https://n{i}.example/"), None);
        t.close(id).unwrap();
    }
    let mut back = Vec::new();
    while let Some(id) = t.reopen() {
        back.push(t.page(id).unwrap().url.clone());
    }
    assert_eq!(back.len(), CLOSED_KEPT);
    assert_eq!(CLOSED_KEPT, 10);
    assert_eq!(back[0], "https://n11.example/");
    assert_eq!(back[9], "https://n2.example/");
}

#[test]
fn saved_and_restored() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let b = t.open("https://b.example/", Some(a));
    t.set_page(a, "https://a.example/x", "X");
    t.set_back_list(a, vec![9, 9]);
    t.set_scroll(a, 480);
    t.switch(b);
    t.page_mut(b).unwrap().pinned = true;
    t.page_mut(b).unwrap().group = Some(4);
    let saved = t.saved();
    assert_eq!(saved.id, 1, "the first window");
    assert_eq!(saved.front, 1);
    assert!(saved.tabs[1].pinned);
    assert_eq!(saved.tabs[1].group, Some(4));
    assert_eq!(saved.tabs[0].url, "https://a.example/x");
    assert_eq!(saved.tabs[0].title, "X");
    assert_eq!(saved.tabs[0].scroll, 480);

    let r = Tabs::restore(&saved);
    assert_eq!(r.window(), WindowId(1));
    assert_eq!(r.list().len(), 2);
    assert!(r.page(r.list()[1].id).unwrap().pinned);
    assert_eq!(r.list()[1].id, r.front());
    // A restored tab has its address and scroll, never a back list.
    assert!(r.page(r.list()[0].id).unwrap().state.is_empty());
    assert_eq!(r.page(r.list()[0].id).unwrap().scroll, 480);
    // Restored background tabs wait to be shown before they load.
    assert!(r.list()[1].awake);
    assert!(!r.list()[0].awake);

    // Another window's tabs say whose they are, and their ids never meet the
    // first window's.
    let mut other = Tabs::for_window(WindowId(2));
    let o = other.open("https://o.example/", None);
    assert_eq!(other.saved().id, 2);
    assert!(t.list().iter().all(|s| s.id != o));
}

#[test]
fn a_reopened_tab_keeps_its_flags() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let b = t.open("https://b.example/", Some(a));
    t.page_mut(b).unwrap().muted = true;
    t.close(b).unwrap();
    let again = t.reopen().unwrap();
    assert!(t.page(again).unwrap().muted);
}

#[test]
fn a_tab_opened_with_a_target_shares_its_openers_process() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let z = t.open("https://z.example/", Some(a));
    let child = t.open_related("https://a.example/child", a);
    // Right after its opener, and marked.
    assert_eq!(
        t.list().iter().map(|s| s.id).collect::<Vec<_>>(),
        [a, child, z]
    );
    assert_eq!(t.page(child).unwrap().shares_process_with, Some(a));
    // Both share: ending either process would end the other's page.
    assert!(t.shares_process(child));
    assert!(t.shares_process(a));
    assert!(!t.shares_process(z));
    // Once the opener is closed, the child's process is its own.
    t.close(a).unwrap();
    assert!(!t.shares_process(child));
    assert!(!t.shares_process(TabId(999)));
}

#[test]
fn a_reopened_tab_shares_no_process() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let child = t.open_related("https://a.example/child", a);
    t.close(child).unwrap();
    let again = t.reopen().unwrap();
    assert_eq!(t.page(again).unwrap().shares_process_with, None);
    assert!(!t.shares_process(again));
    assert!(!t.shares_process(a));
}

#[test]
fn only_web_pages_are_saved() {
    let mut t = Tabs::new();
    let a = t.open("https://a.example/", None);
    let b = t.open("about:blank", Some(a));
    let _c = t.open("blob:https://a.example/123", Some(b));
    let saved = t.saved();
    let urls: Vec<&str> = saved.tabs.iter().map(|t| t.url.as_str()).collect();
    assert_eq!(urls, ["https://a.example/", "", ""]);
}
