//! A web origin: scheme, host and port. It keys zoom, site permissions and
//! saved passwords. (PAP rights use `pap_tree::Site`.)
//!
//! Stub of Task 45b's `Origin` (same type and calls), so 45d can build on its
//! own branch: it takes ASCII hosts only, where 45b's also turns an IDN host
//! into its `xn--` form. 45b's file replaces this one when the branches meet.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    /// The origin of an `http` or `https` address; `None` for anything else
    /// (`file:`, `data:`, `about:`, `pikko:`) and for an address with no host.
    /// The default port (80, 443) is dropped.
    pub fn from_url(url: &str) -> Option<Origin> {
        let (scheme, rest) = url.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        let default = match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        // user:password@ never belongs to the origin.
        let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
            let (inside, after) = v6.split_once(']')?;
            let port = match after.strip_prefix(':') {
                Some(p) => Some(p),
                None if after.is_empty() => None,
                None => return None,
            };
            (format!("[{}]", inside.to_ascii_lowercase()), port)
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_ascii_lowercase(), Some(p)),
                None => (hostport.to_ascii_lowercase(), None),
            }
        };
        if host.is_empty()
            || host == "[]"
            || !host.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'[' | b']' | b':')
            })
        {
            return None;
        }
        let port = match port {
            None | Some("") => None,
            Some(p) => {
                let n: u16 = p.parse().ok()?;
                (n != default).then_some(n)
            }
        };
        Some(Origin { scheme, host, port })
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }
}

impl fmt::Display for Origin {
    /// `https://host[:port]`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        Ok(())
    }
}
