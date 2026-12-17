//! A site's origin: scheme, host and port, for http and https only.

use std::fmt;

use url::Url;

/// An http or https origin. Keys zoom, site permissions and saved passwords.
/// The host is lower-case ASCII; an international name is in its `xn--` form,
/// so a look-alike never shows as the site it imitates. A default port (80
/// for http, 443 for https) is dropped. PAP's rights use `pap_tree::Site`
/// instead (https and localhost only).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    /// The origin of `url`, or `None` for anything that is not an absolute
    /// http or https address with a host (a file, data, about, blob or
    /// pikko address has none).
    pub fn from_url(url: &str) -> Option<Origin> {
        let parsed = Url::parse(url).ok()?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        // `url` gives a special scheme's host already lower-case, in ASCII
        // (IDNA to `xn--`), with an IPv6 literal in brackets.
        let host = parsed.host_str().filter(|h| !h.is_empty())?;
        if !host.is_ascii() {
            return None;
        }
        Some(Origin {
            scheme: scheme.to_owned(),
            host: host.to_owned(),
            // `port()` is `None` for the scheme's default port.
            port: parsed.port(),
        })
    }

    /// `http` or `https`.
    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// The host, ASCII (`xn--` for an international name).
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port, when it is not the scheme's default.
    pub fn port(&self) -> Option<u16> {
        self.port
    }
}

impl fmt::Display for Origin {
    /// `https://host` or `https://host:port`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(port) = self.port {
            write!(f, ":{port}")?;
        }
        Ok(())
    }
}

/// What the address bar may open until Task 45c brings search and short
/// addresses: a full http or https address with a host, written out the way
/// the browser loads it (`url`'s serialisation). `None` for anything else.
pub fn full_web_address(text: &str) -> Option<String> {
    let text = text.trim();
    Origin::from_url(text)?;
    Url::parse(text).ok().map(String::from)
}
