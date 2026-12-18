//! A web origin: what zoom, site permissions and saved passwords are kept by.
//! PAP rights use `pap_tree::Site` instead (https and localhost only).

use std::fmt;

/// `scheme://host[:port]` of an http or https address. The host is ASCII
/// (an IDN host in its `xn--` form) and lower case; a default port is left
/// out. `https://mail.example.com` is not `https://example.com`, and
/// `http://example.com` is not `https://example.com`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    /// The origin of a full address; `None` for anything but http and https
    /// (`file:`, `data:`, `about:`, `javascript:`), and for an address with
    /// no host.
    pub fn from_url(url: &str) -> Option<Origin> {
        let u = url::Url::parse(url).ok()?;
        let scheme = u.scheme();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let host = match u.host()? {
            url::Host::Domain(d) => d.to_ascii_lowercase(),
            url::Host::Ipv4(a) => a.to_string(),
            url::Host::Ipv6(a) => format!("[{a}]"),
        };
        if host.is_empty() || !host.is_ascii() {
            return None;
        }
        Some(Origin {
            scheme: scheme.to_string(),
            host,
            port: u.port(),
        })
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        Ok(())
    }
}
