//! The `pikko://` scheme: UI bundles embedded in the binary.
//!
//! `pikko://shell/<surface>/<path>` serves the asset `<surface>/<path>`
//! (`<surface>/index.html` for the folder itself), or else whatever the
//! `dynamic` callback returns for that key. `pikko://app/<app>/<path>` is the
//! same for a built-in app's page (key `<app>/<path>`); a process embeds only
//! its own assets, so the shell serves no app and an app host no surface.
//! Every response carries `Content-Security-Policy` (by default
//! `default-src pikko:; connect-src 'none'`) and `Cache-Control: no-store`;
//! anything else is a 404.

use std::rc::Rc;

use gtk4::{gio, glib};
use pikko_bridge::Surface;
use webkit6::soup;

/// The scheme's name.
pub const SCHEME: &str = "pikko";
/// Every page and asset lives under this prefix.
pub const SHELL_PREFIX: &str = "pikko://shell/";
/// The built-in apps' pages live under this prefix.
pub const APP_PREFIX: &str = "pikko://app/";
/// The policy every response carries: everything from `pikko:` only, and no
/// fetch, XHR, WebSocket or EventSource at all.
pub const CSP: &str = "default-src pikko:; connect-src 'none'";

/// The folder a surface's UI lives in: its page is
/// `pikko://shell/<dir>/index.html`, built from `desktop/ui/src/surfaces/<dir>/`.
pub fn surface_dir(s: Surface) -> &'static str {
    match s {
        Surface::MenuBar => "menubar",
        Surface::Dock => "dock",
        Surface::ControlCentre => "control",
        Surface::NotificationHistory => "history",
        Surface::Banners => "banners",
        Surface::Osd => "osd",
        Surface::CommandBar => "cmdbar",
        Surface::Dialog => "dialog",
        Surface::WallpaperPicker => "wallpaper",
        Surface::Overview => "overview",
        Surface::AppsGrid => "appsgrid",
        Surface::ScreenshotBar => "shotbar",
        Surface::ComputerControlBar => "ccbar",
        Surface::Lock => "lock",
        Surface::Greeter => "greeter",
        Surface::FirstRun => "firstrun",
        Surface::Home => "home",
        Surface::Teach => "teach",
        Surface::TestPage => "testpage",
    }
}

/// `pikko://shell/<dir>/`: the only place `s`'s view may navigate.
pub fn surface_prefix(s: Surface) -> String {
    format!("{SHELL_PREFIX}{}/", surface_dir(s))
}

/// `(key, bytes, mime)`, key `<surface>/<path>` (e.g. `dock/index.js`).
pub type Asset = (&'static str, &'static [u8], &'static str);

/// Serves keys the embedded assets lack (e.g. icons the host makes at run
/// time): the key in, the bytes and their mime type out.
pub type Dynamic = Rc<dyn Fn(&str) -> Option<(glib::Bytes, String)>>;

/// The asset key a URI asks for, or `None` when it is not a plain
/// `pikko://shell/<surface>/<path>`: other hosts, missing surface, empty,
/// `.` or `..` segments, percent escapes and backslashes are all refused, so
/// no key ever climbs out of its surface. Query and fragment are ignored.
pub fn asset_key(uri: &str) -> Option<String> {
    let rest = uri
        .strip_prefix(SHELL_PREFIX)
        .or_else(|| uri.strip_prefix(APP_PREFIX))?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (surface, path) = rest.split_once('/')?;
    let plain_name = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    };
    if !plain_name(surface) {
        return None;
    }
    let path = if path.is_empty() { "index.html" } else { path };
    let plain_segment = |seg: &str| {
        !seg.is_empty() && seg != "." && seg != ".." && !seg.contains(['%', '\\', '\0'])
    };
    if !path.split('/').all(plain_segment) {
        return None;
    }
    Some(format!("{surface}/{path}"))
}

/// `pikko://app/<app>/`: the only place an app's view may navigate.
pub fn app_prefix(app: &str) -> String {
    format!("{APP_PREFIX}{app}/")
}

/// The headers every `pikko://` response carries, 404s included.
pub fn response_headers() -> [(&'static str, &'static str); 3] {
    headers_with_csp(CSP)
}

/// [`response_headers`] with another policy.
pub fn headers_with_csp(csp: &'static str) -> [(&'static str, &'static str); 3] {
    [
        ("Content-Security-Policy", csp),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
    ]
}

/// Looks a key up in the embedded assets.
pub fn find(assets: &[Asset], key: &str) -> Option<(&'static [u8], &'static str)> {
    assets
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, bytes, mime)| (*bytes, *mime))
}

/// A byte range a page asked for with `Range: bytes=START-END` (END
/// inclusive, `None` for "to the end"). Only the one-range forms
/// `bytes=a-b` and `bytes=a-` are understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: Option<u64>,
}

/// Reads a `Range` header value: `bytes=0-65535`, `bytes=100-`. Anything
/// else (suffix ranges, several ranges, other units, a backwards range) is
/// `None`, which is treated as no range at all.
pub fn parse_range(value: &str) -> Option<ByteRange> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let start: u64 = a.trim().parse().ok()?;
    let end = match b.trim() {
        "" => None,
        e => Some(e.parse::<u64>().ok()?),
    };
    if end.is_some_and(|e| e < start) {
        return None;
    }
    Some(ByteRange { start, end })
}

/// What a ranged callback answers with: the bytes from `start`, and how long
/// the whole body is. It may be shorter than asked (a server may answer less);
/// it is the whole body when `start` is 0 and the lengths match.
pub struct Slice {
    pub bytes: glib::Bytes,
    pub mime: String,
    pub start: u64,
    pub total: u64,
}

/// Serves bodies too big to hold in memory, a piece at a time: the key and
/// the range the page asked for (`None`: all of it) in, a [`Slice`] out;
/// `None` for a key it does not own, which then falls to the other sources.
pub type Ranged = Rc<dyn Fn(&str, Option<ByteRange>) -> Option<Slice>>;

/// Picks the policy for the page or file with this key.
pub type CspFor = Rc<dyn Fn(&str) -> &'static str>;

/// Registers `pikko://` on `ctx`. `pikko` is a secure scheme (pages are
/// secure contexts); it is not local, so its pages can't reach `file://`.
pub fn register(ctx: &webkit6::WebContext, assets: &'static [Asset], dynamic: Dynamic) {
    register_with_csp(ctx, assets, dynamic, CSP);
}

/// [`register`] with the policy `csp` on every response (an app that needs
/// more than [`CSP`] says so here).
pub fn register_with_csp(
    ctx: &webkit6::WebContext,
    assets: &'static [Asset],
    dynamic: Dynamic,
    csp: &'static str,
) {
    register_with_policy(ctx, assets, dynamic, None, Rc::new(move |_: &str| csp));
}

/// [`register`] with a policy chosen per key (the Viewer's PDF page alone
/// gets the wider one) and, optionally, a source of ranged bodies.
pub fn register_with_policy(
    ctx: &webkit6::WebContext,
    assets: &'static [Asset],
    dynamic: Dynamic,
    ranged: Option<Ranged>,
    csp_for: CspFor,
) {
    if let Some(security) = ctx.security_manager() {
        security.register_uri_scheme_as_secure(SCHEME);
    }
    ctx.register_uri_scheme(SCHEME, move |request| {
        let uri = request.uri().unwrap_or_default();
        let key = asset_key(&uri);
        let csp = key.as_deref().map_or(CSP, |k| csp_for(k));
        let asked = request
            .http_headers()
            .and_then(|h| h.one("Range"))
            .and_then(|v| parse_range(&v));
        let mut found: Option<(glib::Bytes, String)> = None;
        let mut slice: Option<Slice> = None;
        if let Some(key) = &key {
            if let Some((bytes, mime)) = find(assets, key) {
                found = Some((glib::Bytes::from_static(bytes), mime.to_owned()));
            } else if let Some(s) = ranged.as_ref().and_then(|r| r(key, asked)) {
                slice = Some(s);
            } else {
                found = dynamic(key);
            }
        }
        let mut extra: Vec<(&str, String)> = Vec::new();
        let (status, bytes, mime) = match (found, slice) {
            (Some((bytes, mime)), _) => (200, bytes, mime),
            (None, Some(s)) => {
                let len = s.bytes.len() as u64;
                extra.push(("Accept-Ranges", "bytes".to_owned()));
                if s.start == 0 && len == s.total {
                    (200, s.bytes, s.mime)
                } else {
                    extra.push((
                        "Content-Range",
                        format!(
                            "bytes {}-{}/{}",
                            s.start,
                            (s.start + len).saturating_sub(1),
                            s.total
                        ),
                    ));
                    (206, s.bytes, s.mime)
                }
            }
            (None, None) => (
                404,
                glib::Bytes::from_static(b"Not found"),
                "text/plain".to_owned(),
            ),
        };
        let len = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        let stream = gio::MemoryInputStream::from_bytes(&bytes);
        let response = webkit6::URISchemeResponse::new(&stream, len);
        response.set_status(status, None);
        response.set_content_type(&mime);
        let headers = soup::MessageHeaders::new(soup::MessageHeadersType::Response);
        // The header set replaces WebKit's own, so it names the type too
        // (with nosniff, a script without one would not run).
        headers.append("Content-Type", &mime);
        for (name, value) in headers_with_csp(csp) {
            headers.append(name, value);
        }
        for (name, value) in &extra {
            headers.append(name, value);
        }
        response.set_http_headers(headers);
        request.finish_with_response(&response);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_headers_read_plainly() {
        assert_eq!(
            parse_range("bytes=0-65535"),
            Some(ByteRange {
                start: 0,
                end: Some(65535)
            })
        );
        assert_eq!(
            parse_range("bytes=100-"),
            Some(ByteRange {
                start: 100,
                end: None
            })
        );
        for bad in [
            "bytes=-5",
            "bytes=1-2,4-5",
            "items=0-1",
            "bytes=9-3",
            "bytes=a-b",
            "",
        ] {
            assert_eq!(parse_range(bad), None, "{bad}");
        }
    }

    #[test]
    fn keys_for_plain_shell_uris() {
        for (uri, key) in [
            ("pikko://shell/testpage/", "testpage/index.html"),
            ("pikko://shell/testpage/index.html", "testpage/index.html"),
            ("pikko://shell/dock/index.js?v=1#top", "dock/index.js"),
            (
                "pikko://shell/control/icons/wifi-3.svg",
                "control/icons/wifi-3.svg",
            ),
            ("pikko://shell/cmd_bar/x", "cmd_bar/x"),
        ] {
            assert_eq!(asset_key(uri).as_deref(), Some(key), "{uri}");
        }
    }

    #[test]
    fn everything_else_has_no_key() {
        for uri in [
            "pikko://shell/testpage",
            "pikko://shell/",
            "pikko://shell//index.html",
            "pikko://other/testpage/index.html",
            "pikko://shell.evil/testpage/index.html",
            "pikko:shell/testpage/index.html",
            "http://shell/testpage/index.html",
            "file:///etc/passwd",
            "pikko://shell/testpage/../dock/index.html",
            "pikko://shell/testpage/./index.html",
            "pikko://shell/testpage/%2e%2e/x",
            "pikko://shell/testpage/a\\b",
            "pikko://shell/testpage/sub/",
            "pikko://shell/Test/index.html",
            "pikko://shell/../etc/passwd",
        ] {
            assert_eq!(asset_key(uri), None, "{uri}");
        }
    }

    #[test]
    fn every_surface_has_its_own_plain_folder() {
        let all = [
            Surface::MenuBar,
            Surface::Dock,
            Surface::ControlCentre,
            Surface::NotificationHistory,
            Surface::Banners,
            Surface::Osd,
            Surface::CommandBar,
            Surface::Dialog,
            Surface::WallpaperPicker,
            Surface::Overview,
            Surface::AppsGrid,
            Surface::ScreenshotBar,
            Surface::ComputerControlBar,
            Surface::Lock,
            Surface::Greeter,
            Surface::FirstRun,
            Surface::Home,
            Surface::Teach,
            Surface::TestPage,
        ];
        let mut dirs: Vec<&str> = all.iter().map(|s| surface_dir(*s)).collect();
        for (s, dir) in all.iter().zip(&dirs) {
            let index = format!("{}index.html", surface_prefix(*s));
            assert_eq!(asset_key(&index), Some(format!("{dir}/index.html")));
        }
        dirs.sort_unstable();
        dirs.dedup();
        assert_eq!(dirs.len(), all.len(), "no two surfaces share a folder");
        // The plan's folders (desktop/ui/src/surfaces/<dir>).
        assert_eq!(surface_dir(Surface::NotificationHistory), "history");
        assert_eq!(surface_dir(Surface::Banners), "banners");
        assert_eq!(surface_dir(Surface::Osd), "osd");
        // One folder is not a prefix of another's URL.
        assert!(!surface_prefix(Surface::Dock).starts_with(&surface_prefix(Surface::Dialog)));
    }

    #[test]
    fn every_response_has_the_csp_and_no_store() {
        let h = response_headers();
        assert!(h.contains(&(
            "Content-Security-Policy",
            "default-src pikko:; connect-src 'none'"
        )));
        assert!(h.contains(&("Cache-Control", "no-store")));
    }

    #[test]
    fn app_pages_have_keys_in_their_own_folder() {
        assert_eq!(
            asset_key("pikko://app/calculator/index.html").as_deref(),
            Some("calculator/index.html")
        );
        assert_eq!(
            asset_key("pikko://app/testapp/").as_deref(),
            Some("testapp/index.html")
        );
        assert_eq!(
            asset_key("pikko://app/_shell/app.css").as_deref(),
            Some("_shell/app.css")
        );
        for uri in [
            "pikko://app/calculator",
            "pikko://app/",
            "pikko://app/calculator/../notes/index.html",
            "pikko://apps/calculator/index.html",
            "pikko://app.evil/calculator/index.html",
        ] {
            assert_eq!(asset_key(uri), None, "{uri}");
        }
        assert_eq!(app_prefix("notes"), "pikko://app/notes/");
        assert!(!app_prefix("notes").starts_with(&app_prefix("note")));
    }

    #[test]
    fn another_policy_replaces_only_the_csp() {
        let h = headers_with_csp("default-src pikko:; img-src pikko: data:");
        assert!(h.contains(&(
            "Content-Security-Policy",
            "default-src pikko:; img-src pikko: data:"
        )));
        assert!(h.contains(&("Cache-Control", "no-store")));
        assert!(h.contains(&("X-Content-Type-Options", "nosniff")));
    }

    #[test]
    fn find_looks_up_by_key() {
        static ASSETS: &[Asset] = &[("a/index.html", b"<p>", "text/html")];
        assert_eq!(
            find(ASSETS, "a/index.html"),
            Some((&b"<p>"[..], "text/html"))
        );
        assert_eq!(find(ASSETS, "a/index.js"), None);
    }
}
