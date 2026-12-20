//! Origins: the scheme, host and port that key a site's zoom, permissions and
//! saved passwords (http and https only, any port).

use pikko_browser_core::{Origin, Profile};

#[test]
fn origin_is_scheme_host_and_unusual_port() {
    let o = Origin::from_url("https://Mail.Example.com/inbox?x=1#top").unwrap();
    assert_eq!(o.scheme(), "https");
    assert_eq!(o.host(), "mail.example.com");
    assert_eq!(o.port(), None);
    assert_eq!(o.to_string(), "https://mail.example.com");

    // The default port is dropped, an unusual one is kept.
    let default = Origin::from_url("http://example.com:80/").unwrap();
    assert_eq!(default.to_string(), "http://example.com");
    assert_eq!(
        Origin::from_url("https://example.com:443/a").unwrap(),
        Origin::from_url("https://example.com/b").unwrap()
    );
    let odd = Origin::from_url("http://localhost:8080/x").unwrap();
    assert_eq!(odd.port(), Some(8080));
    assert_eq!(odd.to_string(), "http://localhost:8080");

    // A site is an exact origin: a subdomain, another scheme or another port
    // is another site.
    let site = Origin::from_url("https://example.com/").unwrap();
    for other in [
        "https://mail.example.com/",
        "http://example.com/",
        "https://example.com:8443/",
    ] {
        assert_ne!(Origin::from_url(other).unwrap(), site, "{other}");
    }
    // User names and passwords in the address are not part of the origin.
    assert_eq!(
        Origin::from_url("https://me:secret@example.com/").unwrap(),
        site
    );
    // An address literal keeps its brackets.
    assert_eq!(
        Origin::from_url("http://[::1]:8000/").unwrap().to_string(),
        "http://[::1]:8000"
    );
}

#[test]
fn idn_host_is_shown_as_xn() {
    let o = Origin::from_url("https://bücher.example/").unwrap();
    assert_eq!(o.host(), "xn--bcher-kva.example");
    assert_eq!(o.to_string(), "https://xn--bcher-kva.example");
    // A look-alike is never shown as the site it imitates.
    let fake = Origin::from_url("https://exаmple.com/").unwrap(); // Cyrillic a
    assert!(fake.host().starts_with("xn--"), "{}", fake.host());
    assert_ne!(fake, Origin::from_url("https://example.com/").unwrap());
    assert!(fake.host().is_ascii());
}

#[test]
fn file_and_data_have_no_origin() {
    for url in [
        "file:///etc/passwd",
        "data:text/html,<p>hi</p>",
        "about:blank",
        "javascript:alert(1)",
        "blob:https://example.com/0b1c",
        "pikko://app/browser/index.html",
        "ftp://example.com/",
        "ws://example.com/",
        "example.com",
        "",
        "https://",
    ] {
        assert_eq!(Origin::from_url(url), None, "{url}");
    }
}

#[test]
fn profile_lives_in_the_home_folders() {
    let p = Profile::under(std::path::Path::new("/home/asha"), None, None);
    assert_eq!(
        p.data,
        std::path::PathBuf::from("/home/asha/.local/share/pikko/browser")
    );
    assert_eq!(
        p.cache,
        std::path::PathBuf::from("/home/asha/.cache/pikko/browser")
    );
    // The XDG folders win when they are set (and absolute).
    let p = Profile::under(
        std::path::Path::new("/home/asha"),
        Some("/data".as_ref()),
        Some("relative".as_ref()),
    );
    assert_eq!(p.data, std::path::PathBuf::from("/data/pikko/browser"));
    assert_eq!(
        p.cache,
        std::path::PathBuf::from("/home/asha/.cache/pikko/browser")
    );
}

#[test]
fn only_a_full_web_address_opens_until_search_arrives() {
    use pikko_browser_core::full_web_address;
    assert_eq!(
        full_web_address("  https://Example.com/a b  ").as_deref(),
        Some("https://example.com/a%20b")
    );
    assert_eq!(
        full_web_address("http://127.0.0.1:8123").as_deref(),
        Some("http://127.0.0.1:8123/")
    );
    for text in [
        "example.com",
        "plutos os",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "pikko://app/browser/index.html",
        "",
    ] {
        assert_eq!(full_web_address(text), None, "{text}");
    }
}
