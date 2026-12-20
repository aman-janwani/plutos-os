//! Open in Firefox (Task 45j): what is handed to Firefox, and which sites
//! are known to need it.
//!
//! Only the address goes: never cookies, form contents, history, a referrer
//! or a sign-in (a user name or password written into the address is taken
//! out). The hand-off is a program and its words, run with no shell, and the
//! one address word always starts with `http://` or `https://`, so nothing a
//! page or a person typed can become one of Firefox's options. A private
//! window's page goes to a Firefox private window, and only there.
//!
//! The known-sites list (`data/known-sites.toml`) is compiled in: it ships
//! with the browser and is never fetched.

use std::sync::OnceLock;

use serde::Deserialize;
use url::Url;

use crate::Origin;

/// The program the hand-off runs, looked up on `PATH`.
pub const FIREFOX: &str = "firefox";
/// Firefox's option for a private window.
pub const PRIVATE_WINDOW: &str = "--private-window";
/// The longest address handed over, in bytes (in its normal form). Longer
/// ones stay in the browser: an argument past the kernel's limit (128 KiB)
/// would make Firefox's start fail after systemd accepted it, unseen.
pub const MAX_ADDRESS: usize = 32 * 1024;

/// A program and its words, to be run directly (never through a shell).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub program: &'static str,
    pub args: Vec<String>,
}

/// `firefox <address>`, or `firefox --private-window <address>` from a
/// private window. `None` for anything but an http or https address with a
/// host, or one longer than [`MAX_ADDRESS`]. The address is in its normal
/// form (as the `url` crate writes it, a NUL byte escaped as `%00`), without
/// any user name or password.
pub fn handoff(url: &str, private: bool) -> Option<Handoff> {
    let address = web_address(url)?;
    let mut h = firefox_alone(private);
    h.args.push(address);
    Some(h)
}

/// Firefox with no address (the refusal screen's button when no page was
/// asked for): `firefox`, or `firefox --private-window`.
pub fn firefox_alone(private: bool) -> Handoff {
    let args = if private {
        vec![PRIVATE_WINDOW.to_owned()]
    } else {
        Vec::new()
    };
    Handoff {
        program: FIREFOX,
        args,
    }
}

/// The address to hand over, or `None` when it isn't a web page's.
fn web_address(url: &str) -> Option<String> {
    let mut u = Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    // An http(s) URL always has a host once parsed; checked all the same.
    if u.host_str().is_none_or(str::is_empty) {
        return None;
    }
    // A sign-in written into the address (`https://me:pw@site/`) stays here.
    u.set_username("").ok()?;
    u.set_password(None).ok()?;
    let address = String::from(u);
    // The serialization starts with the scheme: it can never be an option.
    let web = address.starts_with("http://") || address.starts_with("https://");
    (web && address.len() <= MAX_ADDRESS && !address.contains('\0')).then_some(address)
}

/// What a known site needs that Plutos Browser doesn't have yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    /// Encrypted media (WebKitGTK has no Widevine).
    Drm,
    /// Video and voice calls (WebRTC is off in WebKitGTK).
    Calls,
}

/// One entry of the shipped list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownSite {
    /// A lowercase ASCII domain: it and every host below it.
    pub host: String,
    pub needs: Needs,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownSites {
    site: Vec<KnownSite>,
}

const KNOWN_SITES: &str = include_str!("../data/known-sites.toml");

/// The shipped list, read once. A list that doesn't parse is empty (no bar
/// anywhere, never a crash); `known_sites_list_is_well_formed` catches it
/// before it ships.
pub fn known_sites() -> &'static [KnownSite] {
    static LIST: OnceLock<Vec<KnownSite>> = OnceLock::new();
    LIST.get_or_init(|| {
        toml::from_str::<KnownSites>(KNOWN_SITES)
            .map(|l| l.site)
            .unwrap_or_default()
    })
}

/// What this origin's site needs, when the list names its host or one of
/// its parent domains (`www.netflix.com` matches `netflix.com`; on a label
/// boundary only, so `notnetflix.com` doesn't). Scheme and port don't
/// matter; an IP address never matches.
pub fn known_site(origin: &Origin) -> Option<Needs> {
    let host = host_of(origin)?;
    known_sites()
        .iter()
        .find(|k| {
            host == k.host
                || host
                    .strip_suffix(k.host.as_str())
                    .is_some_and(|below| below.ends_with('.'))
        })
        .map(|k| k.needs)
}

/// The host from the origin's own text (`scheme://host[:port]`), in
/// lowercase and without a final dot. `None` for an IPv6 address.
fn host_of(origin: &Origin) -> Option<String> {
    let text = origin.to_string();
    let rest = text.split_once("://")?.1;
    if rest.starts_with('[') {
        return None;
    }
    let host = rest.rsplit_once(':').map_or(rest, |(h, _)| h);
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}
