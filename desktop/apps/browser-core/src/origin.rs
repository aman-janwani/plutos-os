//! A web origin: scheme, host and port (Task 45b owns this file; this is
//! the stub Task 45j builds on, with the interface 45b's plan fixes).

use std::fmt;

use url::{Host, Url};

/// `https://host[:port]`, for http and https only. The host is ASCII
/// (an IDN in its `xn--` form) and a default port is dropped.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    pub fn from_url(url: &str) -> Option<Origin> {
        let u = Url::parse(url).ok()?;
        let scheme = u.scheme();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let host = match u.host()? {
            Host::Domain(d) => d.to_owned(),
            Host::Ipv4(a) => a.to_string(),
            Host::Ipv6(a) => format!("[{a}]"),
        };
        Some(Origin {
            scheme: scheme.to_owned(),
            host,
            // `Url::port` is already `None` for the scheme's default port.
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
