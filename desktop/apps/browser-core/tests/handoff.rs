//! Open in Firefox (Task 45j): only the address goes, a private window goes
//! private, nothing but a web address is ever handed over, and the bar shows
//! only on the sites the shipped list names.

use pikko_browser_core::Origin;
use pikko_browser_core::handoff::{
    Handoff, MAX_ADDRESS, Needs, firefox_alone, handoff, known_site, known_sites,
};

/// The whole hand-off, taken apart field by field: a field added to
/// `Handoff` (an environment, a profile, a cookie file) breaks this test.
fn parts(h: Handoff) -> (&'static str, Vec<String>) {
    let Handoff { program, args } = h;
    (program, args)
}

fn goes(url: &str, private: bool) -> Vec<String> {
    let (program, args) =
        parts(handoff(url, private).unwrap_or_else(|| panic!("{url:?} should hand off")));
    assert_eq!(program, "firefox", "{url:?}");
    args
}

#[test]
fn only_the_address_goes() {
    // The address, as one argument, and nothing else: no profile, no
    // referrer, no form data, no cookie or history file.
    assert_eq!(
        goes("https://mail.example.com/inbox?id=7#top", false),
        ["https://mail.example.com/inbox?id=7#top"]
    );
    assert_eq!(
        goes("http://localhost:8080/a", false),
        ["http://localhost:8080/a"]
    );
    // The address in its normal form: lowercase host, default port dropped,
    // a space escaped.
    assert_eq!(
        goes("HTTPS://Example.COM:443/a b", false),
        ["https://example.com/a%20b"]
    );
    // A sign-in written into the address never goes.
    let args = goes("https://me:hunter2@example.com/account", false);
    assert_eq!(args, ["https://example.com/account"]);
    assert!(
        args.iter()
            .all(|a| !a.contains("hunter2") && !a.contains("me@"))
    );
    let args = goes("https://me@example.com/", false);
    assert_eq!(args, ["https://example.com/"]);
}

#[test]
fn the_address_can_never_become_an_option() {
    // Whatever the page or the person typed, the one argument starts with
    // the scheme, so Firefox can never read it as an option.
    for url in [
        "https://example.com/\n--headless",
        "https://example.com/\t-P evil",
        "  https://example.com/ -new-instance",
        "https://example.com/?q=--profile=/tmp",
        "https://example.com/#-remote-debugging-port=9222",
    ] {
        for private in [false, true] {
            let args = goes(url, private);
            let address = args.last().expect("an address");
            assert!(
                address.starts_with("https://example.com/"),
                "{url:?} -> {address:?}"
            );
            assert_eq!(
                args.len(),
                if private { 2 } else { 1 },
                "{url:?} -> {args:?}"
            );
            assert!(
                !address.contains(['\n', '\t', ' ']),
                "{url:?} -> {address:?}"
            );
        }
    }
}

#[test]
fn private_goes_private() {
    assert_eq!(
        goes("https://example.com/a?b=c", true),
        ["--private-window", "https://example.com/a?b=c"]
    );
    let args = goes("https://me:pw@example.com/", true);
    assert_eq!(args, ["--private-window", "https://example.com/"]);
    // Firefox alone (the refusal screen with no address): private stays private.
    assert_eq!(
        parts(firefox_alone(true)),
        ("firefox", vec!["--private-window".to_owned()])
    );
    assert_eq!(parts(firefox_alone(false)), ("firefox", Vec::new()));
}

#[test]
fn non_web_addresses_never_hand_off() {
    for url in [
        "",
        " ",
        "example.com",
        "-P",
        "--private-window",
        "-new-instance https://example.com/",
        "file:///etc/passwd",
        "file:///home/me/.mozilla/firefox/profiles.ini",
        "data:text/html,<p>hi</p>",
        "javascript:alert(1)",
        "about:blank",
        "about:config",
        "pikko://app/browser/",
        "view-source:https://example.com/",
        "blob:https://example.com/0a1b",
        "ftp://example.com/file",
        "chrome://settings",
        "moz-extension://abc/page.html",
        "https:",
        "https://",
    ] {
        for private in [false, true] {
            assert!(
                handoff(url, private).is_none(),
                "{url:?} (private: {private}) handed off"
            );
        }
    }
}

fn site(url: &str) -> Option<Needs> {
    let origin = Origin::from_url(url).unwrap_or_else(|| panic!("{url:?} has an origin"));
    known_site(&origin)
}

#[test]
fn known_drm_site_shows_bar() {
    // A listed domain, and any host below it (the parent-domain match).
    assert_eq!(site("https://netflix.com/"), Some(Needs::Drm));
    assert_eq!(site("https://www.netflix.com/browse"), Some(Needs::Drm));
    assert_eq!(
        site("https://assets.nflx.www.netflix.com/"),
        Some(Needs::Drm)
    );
    assert_eq!(site("http://www.netflix.com:8080/"), Some(Needs::Drm));
    assert_eq!(site("https://WWW.NETFLIX.COM/"), Some(Needs::Drm));
    assert_eq!(site("https://www.netflix.com./"), Some(Needs::Drm));
    assert_eq!(site("https://open.spotify.com/album/1"), Some(Needs::Drm));
    assert_eq!(
        site("https://meet.google.com/abc-defg-hij"),
        Some(Needs::Calls)
    );
    assert_eq!(site("https://us02web.zoom.us/j/1"), Some(Needs::Calls));
}

#[test]
fn unknown_site_shows_no_bar() {
    for url in [
        "https://example.com/",
        // Only on a label boundary: a name that ends with a listed one is
        // another site.
        "https://notnetflix.com/",
        "https://netflix.com.example/",
        "https://netflix.com-login.example/",
        // A parent of a listed host is not listed.
        "https://google.com/",
        "https://www.google.com/",
        "https://spotify.com/",
        "https://www.spotify.com/",
        "https://microsoft.com/",
        "https://com/",
        "http://127.0.0.1:8080/",
        "https://[::1]/",
    ] {
        assert_eq!(site(url), None, "{url:?}");
    }
}

#[test]
fn known_sites_list_is_well_formed() {
    let list = known_sites();
    assert!(
        list.len() >= 10,
        "the shipped list was read ({} entries)",
        list.len()
    );
    assert!(list.iter().any(|s| s.needs == Needs::Drm));
    assert!(list.iter().any(|s| s.needs == Needs::Calls));
    let mut seen = std::collections::HashSet::new();
    for s in list {
        let h = s.host.as_str();
        assert!(seen.insert(h), "{h:?} is listed twice");
        assert!(h.contains('.'), "{h:?}: a whole top-level domain");
        assert!(!h.starts_with('.') && !h.ends_with('.'), "{h:?}");
        assert!(
            h.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'),
            "{h:?}: lowercase ASCII host names only (no scheme, port, path or upper case)"
        );
    }
}

#[test]
fn a_nul_byte_never_reaches_firefox() {
    // Inside the address it is escaped; at either end it is dropped. Either
    // way the one word Firefox gets holds no NUL (which no argument can).
    for (url, want) in [
        ("https://example.com/a\0b", "https://example.com/a%00b"),
        ("https://example.com/?q=\0x", "https://example.com/?q=%00x"),
        ("\0https://example.com/", "https://example.com/"),
    ] {
        for private in [false, true] {
            let args = goes(url, private);
            assert_eq!(args.last().map(String::as_str), Some(want), "{url:?}");
            assert!(
                args.iter().all(|a| !a.contains('\0')),
                "{url:?} -> {args:?}"
            );
        }
    }
    // A NUL in the host is no address at all.
    assert!(handoff("https://exa\0mple.com/", false).is_none());
}

#[test]
fn an_over_long_address_never_hands_off() {
    assert_eq!(MAX_ADDRESS, 32 * 1024);
    let base = "https://example.com/";
    let at_limit = format!("{base}{}", "a".repeat(MAX_ADDRESS - base.len()));
    assert_eq!(at_limit.len(), MAX_ADDRESS);
    assert_eq!(goes(&at_limit, false), std::slice::from_ref(&at_limit));
    let over = format!("{at_limit}a");
    for private in [false, true] {
        assert!(
            handoff(&over, private).is_none(),
            "{} bytes handed off",
            over.len()
        );
    }
    // Escaping counts: 11,000 spaces are 33,000 bytes once written as %20.
    let spaces = format!("{base}{}x", " ".repeat(11_000));
    assert!(spaces.len() < MAX_ADDRESS);
    assert!(handoff(&spaces, false).is_none());
    // Far past the kernel's limit for one argument: refused, not truncated.
    assert!(handoff(&format!("{base}{}", "a".repeat(200 * 1024)), false).is_none());
}
