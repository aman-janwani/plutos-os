//! Reading a business's public site as text (SPEC-0037, approach A): only
//! the address the person typed, `https` only, at most 5 pages, 1 MB a page
//! and 20 seconds in all; never this computer or the home network; no
//! cookies, no sign-in, no scripts. The text is kept in memory only.

use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
pub use reqwest::Url;

pub const MAX_PAGES: usize = 5;
pub const MAX_PAGE_BYTES: usize = 1_000_000;
pub const TOTAL_TIME: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SiteError {
    #[error("I only read sites whose address starts with https.")]
    NotHttps,
    #[error("That address is on this computer or your home network, so I won't read it.")]
    Private,
    #[error("{0}")]
    Address(String),
    #[error("It sent me to another site, so I stopped.")]
    OtherSite,
    #[error("{0}")]
    Unreadable(String),
    #[error("It took too long to answer.")]
    TooSlow,
}

/// The site the person typed: its front page and its exact host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    front: Url,
    host: String,
}

impl Site {
    pub fn front(&self) -> &Url {
        &self.front
    }
    pub fn host(&self) -> &str {
        &self.host
    }
}

/// One page read: where it is, what the person would call it, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub url: Url,
    /// "the front page", or the words of the link that led here.
    pub label: String,
    pub html: String,
    pub text: String,
}

/// What one request brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub status: u16,
    pub location: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Gets one address. The real one is [`HttpFetcher`]; tests use saved pages.
#[async_trait]
pub trait Fetcher: Send + Sync {
    async fn get(&self, url: &Url) -> Result<Fetched, SiteError>;
}

pub fn parse_site(_input: &str) -> Result<Site, SiteError> {
    todo!("slice 1")
}

pub fn is_public_ip(_ip: IpAddr) -> bool {
    todo!("slice 1")
}

pub async fn read_site(_f: &dyn Fetcher, _site: &Site) -> Result<Vec<Page>, SiteError> {
    todo!("slice 1")
}

/// Reads over the network.
#[derive(Debug, Default)]
pub struct HttpFetcher {}

#[async_trait]
impl Fetcher for HttpFetcher {
    async fn get(&self, _url: &Url) -> Result<Fetched, SiteError> {
        todo!("slice 1")
    }
}
