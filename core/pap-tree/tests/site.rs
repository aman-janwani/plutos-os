//! Sites (Task 44a): the exact origin a browser reports for a page.

use pap_tree::{Scripts, Site};

fn site(url: &str) -> Option<String> {
    Site::from_url(url).map(|s| s.as_str().to_string())
}

#[test]
fn site_is_exact_origin() {
    // The path, query, fragment and sign-in are not part of it.
    assert_eq!(
        site("https://mail.example.com/inbox/42?q=x#top").as_deref(),
        Some("https://mail.example.com")
    );
    assert_eq!(
        site("https://someone:secret@mail.example.com/").as_deref(),
        Some("https://mail.example.com")
    );
    // Capitals don't make another site.
    assert_eq!(
        site("HTTPS://Mail.Example.COM").as_deref(),
        Some("https://mail.example.com")
    );
    // A subdomain, a parent domain and a port are each a site of their own.
    let mail = Site::from_url("https://mail.example.com/").unwrap();
    for other in [
        "https://example.com/",
        "https://evil.mail.example.com/",
        "https://mail.example.com:8443/",
        "https://mail.example.com.evil.net/",
    ] {
        assert_ne!(Site::from_url(other).as_ref(), Some(&mail), "{other}");
    }
    assert_eq!(mail.host(), "mail.example.com");
    assert_eq!(
        Site::from_url("http://localhost:8080/app").unwrap().host(),
        "localhost:8080"
    );
    // Written in its one form, it reads back as itself.
    assert_eq!(Site::parse(mail.as_str()), Some(mail));
}

#[test]
fn http_data_blob_and_opaque_have_no_site() {
    for url in [
        "http://example.com/",
        "data:text/html,<b>hi</b>",
        "blob:https://mail.example.com/6c1f4e9a",
        "file:///home/me/page.html",
        "about:blank",
        "about:preferences",
        "moz-extension://abc/page.html",
        "chrome://settings",
        "javascript:alert(1)",
        "null",
        "",
        "https://",
        "https:///path",
        "https://exa mple.com/",
        "https://exa%6dple.com/",
        "https://[::1]/",
        "https:mail.example.com",
    ] {
        assert_eq!(site(url), None, "{url}");
    }
    // Plain http only for a developer's own computer.
    assert_eq!(
        site("http://localhost:3000/").as_deref(),
        Some("http://localhost:3000")
    );
    assert_eq!(
        site("https://localhost/").as_deref(),
        Some("https://localhost")
    );
    assert_eq!(
        site("http://app.localhost/").as_deref(),
        Some("http://app.localhost")
    );
    assert_eq!(site("http://localhost.example.com/"), None);
}

#[test]
fn mixed_alphabet_host_is_shown_as_ascii() {
    // "аpple.com" with a Cyrillic "а": never shown as "apple.com".
    let s = Site::from_url("https://\u{430}pple.com/login").unwrap();
    assert_eq!(s.as_str(), "https://xn--pple-43d.com");
    assert_eq!(s.host(), "xn--pple-43d.com");
    // The browser may send it either way: the same site.
    assert_eq!(Site::from_url("https://xn--pple-43d.com/"), Some(s));
    // Letters that aren't letters (a slash look-alike) make no site.
    assert_eq!(site("https://mail\u{2215}example.com/"), None);
    // An "xn--" label that doesn't decode is no site either.
    assert_eq!(site("https://xn--!!.com/"), None);
}

#[test]
fn a_host_in_one_alphabet_is_shown_in_it() {
    // Design 6.1: only a mix of alphabets is shown as ASCII.
    let s = Site::from_url("https://xn--bcher-kva.de/x?y=1").unwrap();
    assert_eq!(s.as_str(), "https://bücher.de");
    assert_eq!(s.ascii_host(), "xn--bcher-kva.de");
    assert_eq!(Site::from_url("https://BÜCHER.de/"), Some(s));
    assert_eq!(
        site("https://\u{43f}\u{440}\u{438}\u{43c}\u{435}\u{440}.example/").as_deref(),
        Some("https://пример.example")
    );
    assert_eq!(
        site("https://xn--e1afmkfd.xn--p1ai/").as_deref(),
        Some("https://пример.рф")
    );
    let tamil = Site::from_url("https://\u{b87}\u{bb2}\u{b99}\u{bcd}\u{b95}\u{bc8}.in/").unwrap();
    assert_eq!(
        tamil.host(),
        "\u{b87}\u{bb2}\u{b99}\u{bcd}\u{b95}\u{bc8}.in"
    );
    // Written in its one form, it reads back as itself.
    assert_eq!(
        Site::parse("https://bücher.de").map(|s| s.ascii_host().to_string()),
        Some("xn--bcher-kva.de".into())
    );
    assert!(
        Site::parse("https://xn--bcher-kva.de").is_none(),
        "not its one form"
    );
}

#[test]
fn a_site_is_at_most_255_bytes() {
    // 255 bytes: a site; one more: none (never read, never asked about).
    let label = |n: usize| "a".repeat(n);
    let host = |len: usize| {
        // Labels of 63 letters and dots, to `len` bytes.
        let mut parts = Vec::new();
        let mut left = len;
        while left > 0 {
            let take = left.min(63);
            parts.push(label(take));
            left -= take;
            left = left.saturating_sub(1);
        }
        parts.join(".")
    };
    let fits = format!("https://{}", host(255 - "https://".len()));
    assert_eq!(fits.len(), 255);
    assert_eq!(
        site(&format!("{fits}/path")).as_deref(),
        Some(fits.as_str())
    );
    let over = format!("https://{}", host(246));
    assert_eq!(over.len(), 254);
    assert!(
        site(&format!("{over}:8443/")).is_none(),
        "the port makes it 259 bytes"
    );
    assert!(site(&format!("https://{}/", host(248))).is_none());
    assert_eq!(pap_tree::MAX_SITE_BYTES, 255);
}

#[test]
fn a_page_site_travels_in_snapshots_and_diffs() {
    use pap_schema::{Body, StringTable, decode_frame, encode_frame};
    use pap_tree::{Mirror, Node, Role, diff};
    let frame = |seq: u64, base: u64, body: Body| {
        decode_frame(&encode_frame(seq, base, &body), 1 << 20).unwrap()
    };
    let tree = |seq: u64, site: Option<&str>| {
        Mirror::from_tree(
            seq,
            1,
            vec![
                Node {
                    children: vec![2],
                    ..Node::new(1, Role::Window)
                },
                Node {
                    name: "Inbox".into(),
                    site: site.map(str::to_string),
                    ..Node::new(2, Role::RootWebArea)
                },
            ],
            None,
        )
    };
    let first = tree(1, Some("https://mail.example.com"));
    let mut strings = StringTable::default();
    let mut reader = Mirror::new();
    for part in first.to_snapshot(&mut strings) {
        reader.apply(&frame(1, 0, part)).unwrap();
    }
    assert_eq!(
        reader.node(2).unwrap().site.as_deref(),
        Some("https://mail.example.com")
    );
    // Moving to another site, then to none: each a diff of the site alone.
    for (seq, site) in [(2, Some("https://example.org")), (3, None)] {
        let next = tree(seq, site);
        let d = diff(
            &tree(seq - 1, reader.node(2).unwrap().site.as_deref()),
            &next,
            &mut strings,
        );
        assert_eq!(d.upserts.len(), 1);
        assert!(d.upserts[0].site_ref.is_some() && d.upserts[0].name_ref.is_none());
        reader.apply(&frame(seq, seq - 1, Body::Diff(d))).unwrap();
        assert_eq!(reader.node(2).unwrap().site.as_deref(), site);
    }
}

#[test]
fn a_look_alike_in_another_script_is_shown_as_xn_to_a_person_without_it() {
    // KB ADR-0042: an all-Cyrillic "аррӏе.com" is one alphabet, so it is
    // written in it; shown to a person without Russian, it is `xn--`.
    let s = Site::from_url("https://аррӏе.com/").expect("a site");
    assert_eq!(s.host(), "аррӏе.com");
    let english = Scripts::of_languages(["en_US.UTF-8"]);
    let shown = s.host_for(&english);
    assert!(shown.starts_with("xn--"), "{shown}");
    assert_eq!(shown, s.ascii_host());
    assert_eq!(s.host_for(&Scripts::of_languages(["C"])), s.ascii_host());
    // To a Russian speaker it is in Cyrillic.
    assert_eq!(
        s.host_for(&Scripts::of_languages(["ru_RU.UTF-8"])),
        "аррӏе.com"
    );
    // A label that mixes alphabets is `xn--` to everyone.
    let mixed = Site::from_url("https://аpple.com/").unwrap();
    assert_eq!(
        mixed.host_for(&Scripts::of_languages(["ru", "en"])),
        "xn--pple-43d.com"
    );
}

#[test]
fn a_tamil_site_is_shown_in_tamil_to_a_tamil_speaker() {
    let s = Site::from_url("https://தமிழ்நாடு.இந்தியா:8443/x").expect("a site");
    assert_eq!(
        s.host_for(&Scripts::of_languages(["ta_IN.UTF-8"])),
        "தமிழ்நாடு.இந்தியா:8443"
    );
    // Also when Tamil is the person's second language.
    assert_eq!(
        s.host_for(&Scripts::of_languages(["en_IN", "ta"])),
        "தமிழ்நாடு.இந்தியா:8443"
    );
    // Not to a person without it: every label `xn--`, the port kept.
    let shown = s.host_for(&Scripts::of_languages(["en"]));
    assert_eq!(shown, s.ascii_host());
    assert!(shown.split('.').all(|l| l.starts_with("xn--")), "{shown}");
    assert!(shown.ends_with(":8443"));
    // A Latin name with accents is read by a Latin-script reader only.
    let b = Site::from_url("https://bücher.de/").unwrap();
    assert_eq!(b.host_for(&Scripts::of_languages(["de_DE"])), "bücher.de");
    assert_eq!(
        b.host_for(&Scripts::of_languages(["ta_IN"])),
        "xn--bcher-kva.de"
    );
    // ASCII is shown as it is to everyone.
    let m = Site::from_url("https://mail.example.com/").unwrap();
    assert_eq!(
        m.host_for(&Scripts::of_languages(["ta_IN"])),
        "mail.example.com"
    );
}
