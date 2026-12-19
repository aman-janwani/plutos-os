//! The Snap Store through snapd's REST API on `/run/snapd.socket`, and, on a machine that has
//! no snapd yet, the store's public find endpoint for search and plans.
//!
//! snapd is installed (as the apt package `snapd`, through the Ubuntu source's PackageKit, so
//! polkit's own window asks the person) only by `install` of a snap on a machine without it.
//! `search`, `plan`, `installed`, `refresh` and `uninstall` never install anything.
//!
//! Everything read from snapd or the store is data: names go through `AppRef::parse`, text
//! through `AppEntry::new`'s cleaning, icon URLs through the https and size checks below.

use pikko_appsrc::{
    AppEntry, AppRef, InstallPlan, InstalledApp, Level, Metadata, PermissionLine, Progress, Source,
    SourceBackend, SourceError, answers_in_words, permissions_in_words,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SNAPD_SOCKET: &str = "/run/snapd.socket";
pub const STORE_FIND_URL: &str = "https://api.snapcraft.io/v2/snaps/find";
/// What the public endpoint is asked for (it answers with empty snaps otherwise).
const STORE_FIELDS: &str =
    "title,summary,publisher,media,version,confinement,channel,download,categories,type,revision";

const ICON_MAX_BYTES: usize = 200 * 1024;
const ICON_TIMEOUT: Duration = Duration::from_secs(3);
const ICONS_PER_SEARCH: usize = 30;
const STORE_MAX_BYTES: usize = 4 * 1024 * 1024;
const STORE_TIMEOUT: Duration = Duration::from_secs(10);
const SNAPD_REPLY_MAX: usize = 8 * 1024 * 1024;
const SNAPD_IO_TIMEOUT: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------------------------------
// The network, behind one function so tests never touch it

pub struct Fetch<'a> {
    pub url: &'a str,
    /// Read at most this many bytes; one byte more is an error.
    pub max_bytes: usize,
    pub timeout: Duration,
    /// Send `Snap-Device-Series: 16` (the store's find endpoint wants it).
    pub store_header: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Offline,
    TooBig,
    Other,
}

pub type Fetcher = Arc<dyn Fn(&Fetch) -> Result<Vec<u8>, FetchError> + Send + Sync>;

/// The real client: https only (redirects included), a few redirects, a hard size cap.
pub fn http_fetch(r: &Fetch) -> Result<Vec<u8>, FetchError> {
    if !r.url.starts_with("https://") {
        return Err(FetchError::Other);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| FetchError::Other)?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .https_only(true)
            .timeout(r.timeout)
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.url().scheme() == "https" && a.previous().len() < 3 {
                    a.follow()
                } else {
                    a.stop()
                }
            }))
            .user_agent("pikko-appsrc-helper")
            .build()
            .map_err(|_| FetchError::Other)?;
        let mut req = client.get(r.url);
        if r.store_header {
            req = req.header("Snap-Device-Series", "16");
        }
        let mut resp = req.send().await.map_err(|_| FetchError::Offline)?;
        if !resp.status().is_success() {
            return Err(FetchError::Other);
        }
        if resp
            .content_length()
            .is_some_and(|n| n > r.max_bytes as u64)
        {
            return Err(FetchError::TooBig);
        }
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| FetchError::Offline)? {
            if buf.len() + chunk.len() > r.max_bytes {
                return Err(FetchError::TooBig);
            }
            buf.extend_from_slice(&chunk);
        }
        Ok(buf)
    })
}

// ---------------------------------------------------------------------------------------
// The apt side: only what the Snap service step needs

/// The Ubuntu source, seen from here: the size of a package, and its install. Installing
/// `snapd` is the only thing this source ever asks of it.
pub trait AptSide: Send + Sync {
    fn download_size(&self, package: &str) -> Result<u64, SourceError>;
    fn install(&self, package: &str, progress: &mut dyn FnMut(Progress))
    -> Result<(), SourceError>;
}

// ---------------------------------------------------------------------------------------
// The backend

#[derive(Clone)]
pub struct Config {
    pub socket: PathBuf,
    pub store_url: String,
    pub icon_dir: PathBuf,
    pub fetch: Fetcher,
    /// How long to wait for the socket after the Snap service was installed.
    pub snapd_wait: Duration,
    pub poll: Duration,
    pub change_timeout: Duration,
}

pub struct SnapBackend {
    cfg: Config,
    apt: Box<dyn AptSide>,
}

impl SnapBackend {
    /// The fixed socket and the real network. Only a test build may move the socket (by
    /// `PIKKO_SNAPD_SOCKET`); a release build reads no environment for it.
    pub fn new_for_this_build(apt: Box<dyn AptSide>) -> Self {
        #[allow(unused_mut)]
        let mut socket = PathBuf::from(SNAPD_SOCKET);
        #[cfg(feature = "test-hooks")]
        if let Ok(s) = std::env::var("PIKKO_SNAPD_SOCKET") {
            socket = PathBuf::from(s);
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/nonexistent"));
        Self::with_config(
            Config {
                socket,
                store_url: STORE_FIND_URL.to_string(),
                icon_dir: home.join(".cache/pikko/store/icons"),
                fetch: Arc::new(http_fetch),
                snapd_wait: Duration::from_secs(30),
                poll: Duration::from_millis(500),
                change_timeout: Duration::from_secs(30 * 60),
            },
            apt,
        )
    }

    pub fn with_config(cfg: Config, apt: Box<dyn AptSide>) -> Self {
        SnapBackend { cfg, apt }
    }

    fn snapd_up(&self) -> bool {
        UnixStream::connect(&self.cfg.socket).is_ok()
    }
}

fn checked(app: &AppRef) -> Result<&str, SourceError> {
    AppRef::parse(Source::Snap, &app.id).map_err(|_| SourceError::NotFound)?;
    if app.source != Source::Snap {
        return Err(SourceError::NotFound);
    }
    Ok(&app.id)
}

fn unavailable() -> SourceError {
    SourceError::Unavailable(Source::Snap)
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// HTTP/1.1 and JSON over snapd's socket

struct Reply {
    status: u16,
    json: Value,
}

fn decode_chunked(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = body.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&body[..eol]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        body = &body[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        if body.len() < size + 2 || out.len() + size > SNAPD_REPLY_MAX {
            return None;
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

fn parse_reply(raw: &[u8]) -> Option<Reply> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let mut chunked = false;
    let mut length: Option<usize> = None;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        } else if k == "content-length" {
            length = v.parse().ok();
        }
    }
    let body = &raw[split + 4..];
    let body = if chunked {
        decode_chunked(body)?
    } else {
        match length {
            Some(n) if n <= body.len() => body[..n].to_vec(),
            Some(_) => return None,
            None => body.to_vec(),
        }
    };
    Some(Reply {
        status,
        json: serde_json::from_slice(&body).ok()?,
    })
}

impl SnapBackend {
    /// One request, one connection. A refused or missing socket is "Snap isn't available".
    fn snapd(&self, method: &str, path: &str, body: Option<&str>) -> Result<Reply, SourceError> {
        let mut s = UnixStream::connect(&self.cfg.socket).map_err(|_| unavailable())?;
        let _ = s.set_read_timeout(Some(SNAPD_IO_TIMEOUT));
        let _ = s.set_write_timeout(Some(SNAPD_IO_TIMEOUT));
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAccept: application/json\r\n"
        );
        if let Some(b) = body {
            // snapd asks polkit, and polkit's own window asks the person, only with this header
            req.push_str("X-Allow-Interaction: true\r\nContent-Type: application/json\r\n");
            req.push_str(&format!("Content-Length: {}\r\n", b.len()));
        }
        req.push_str("\r\n");
        if let Some(b) = body {
            req.push_str(b);
        }
        s.write_all(req.as_bytes()).map_err(|_| unavailable())?;
        let mut raw = Vec::new();
        s.take(SNAPD_REPLY_MAX as u64)
            .read_to_end(&mut raw)
            .map_err(|_| unavailable())?;
        let reply = parse_reply(&raw).ok_or_else(unavailable)?;
        if reply.json["type"] == "error" || reply.status >= 400 {
            return Err(map_snapd_error(&reply));
        }
        Ok(reply)
    }
}

fn map_snapd_error(r: &Reply) -> SourceError {
    let kind = r.json["result"]["kind"].as_str().unwrap_or("");
    match kind {
        "snap-not-found"
        | "snap-not-installed"
        | "snap-channel-not-available"
        | "snap-revision-not-available" => SourceError::NotFound,
        "network-timeout" | "store-offline" | "no-network" => SourceError::Offline,
        "login-required" | "auth-cancelled" | "access-denied" => SourceError::Denied,
        "snap-already-installed" => SourceError::Other("That app is already installed.".into()),
        "snap-needs-classic" | "snap-needs-classic-system" | "snap-needs-devmode" => {
            SourceError::Other(
                "That app needs full access to your computer, so it can't be installed from here."
                    .into(),
            )
        }
        "snap-change-conflict" | "snap-busy" => SourceError::Busy,
        _ => match r.status {
            401 | 403 => SourceError::Denied,
            404 => SourceError::NotFound,
            _ => SourceError::Other("The Snap service couldn't do that.".into()),
        },
    }
}

/// A finished change's error text, in plain words. snapd's own text is never shown.
fn map_change_error(change: &Value, verb: &str) -> SourceError {
    let mut text = change["err"].as_str().unwrap_or("").to_ascii_lowercase();
    if let Some(tasks) = change["tasks"].as_array() {
        for t in tasks {
            for l in t["log"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                text.push('\n');
                text.push_str(&l.to_ascii_lowercase());
            }
        }
    }
    let has = |needles: &[&str]| needles.iter().any(|n| text.contains(n));
    if has(&["no space left", "not enough space", "disk quota"]) {
        SourceError::DiskFull
    } else if has(&[
        "name resolution",
        "dial tcp",
        "no such host",
        "network is unreachable",
        "i/o timeout",
        "connection refused",
        "connection reset",
        "offline",
    ]) {
        SourceError::Offline
    } else if has(&["interrupted", "cancel"]) {
        SourceError::Interrupted
    } else {
        SourceError::Other(format!("The Snap Store couldn't {verb} that app."))
    }
}

/// Polls a change until it ends. A change that is still going at the timeout is interrupted.
fn wait_for_change(
    b: &SnapBackend,
    id: &str,
    verb: &str,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), SourceError> {
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|c| c.is_ascii_digit()) {
        return Err(SourceError::Other(
            "The Snap service gave an answer that wasn't understood.".into(),
        ));
    }
    let deadline = Instant::now() + b.cfg.change_timeout;
    loop {
        let r = b.snapd("GET", &format!("/v2/changes/{id}"), None)?;
        let ch = &r.json["result"];
        match ch["status"].as_str().unwrap_or("") {
            "Done" => return Ok(()),
            "Error" | "Undone" | "Abort" | "Hold" => return Err(map_change_error(ch, verb)),
            _ => {}
        }
        if let Some(t) = ch["tasks"].as_array().and_then(|ts| {
            ts.iter().find(|t| {
                t["status"] == "Doing" && t["progress"]["total"].as_u64().unwrap_or(0) > 1
            })
        }) {
            let (done, total) = (
                t["progress"]["done"].as_u64().unwrap_or(0),
                t["progress"]["total"].as_u64().unwrap_or(1),
            );
            let step = pikko_appsrc::model::clean(t["summary"].as_str().unwrap_or("Working"), 100);
            progress(Progress {
                step,
                percent: Some((done.min(total) * 100 / total) as u8),
            });
        }
        if Instant::now() >= deadline {
            return Err(SourceError::Interrupted);
        }
        std::thread::sleep(b.cfg.poll);
    }
}

// ---------------------------------------------------------------------------------------
// What snapd and the store say about a snap

struct Candidate {
    name: String,
    title: String,
    summary: String,
    publisher: Option<String>,
    verified: bool,
    version: String,
    download: u64,
    installed: u64,
    updated: Option<i64>,
    categories: Vec<String>,
    icon_url: Option<String>,
    /// "strict", "classic" or "devmode"
    confinement: String,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn publisher_of(p: &Value) -> (Option<String>, bool) {
    let name = p["display-name"]
        .as_str()
        .or_else(|| p["username"].as_str())
        .filter(|s| !s.is_empty());
    (name.map(String::from), p["validation"] == "verified")
}

fn categories_of(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["name"].as_str())
        .map(String::from)
        .take(8)
        .collect()
}

fn icon_of(media: &Value) -> Option<String> {
    media
        .as_array()?
        .iter()
        .find(|m| m["type"] == "icon")
        .and_then(|m| m["url"].as_str())
        .map(String::from)
}

/// snapd's `/v2/find` item.
fn from_snapd(v: &Value) -> Option<Candidate> {
    if v["type"].as_str().is_some_and(|t| t != "app") {
        return None;
    }
    let name = v["name"].as_str()?;
    AppRef::parse(Source::Snap, name).ok()?;
    let (publisher, verified) = publisher_of(&v["publisher"]);
    let stable = &v["channels"]["latest/stable"];
    Some(Candidate {
        name: name.to_string(),
        title: v["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or(name)
            .to_string(),
        summary: text(&v["summary"]),
        publisher,
        verified,
        version: text(&v["version"]),
        download: v["download-size"].as_u64().unwrap_or(0),
        installed: v["installed-size"].as_u64().unwrap_or(0),
        updated: stable["released-at"].as_str().and_then(parse_rfc3339),
        categories: categories_of(&v["categories"]),
        icon_url: v["icon"]
            .as_str()
            .map(String::from)
            .or_else(|| icon_of(&v["media"])),
        confinement: v["confinement"].as_str().unwrap_or("strict").to_string(),
    })
}

/// The store's public `/v2/snaps/find` item: `name`, `snap-id`, `snap{..}`, `revision{..}`.
fn from_store(v: &Value) -> Option<Candidate> {
    if v["revision"]["type"].as_str().is_some_and(|t| t != "app") {
        return None;
    }
    let name = v["name"].as_str()?;
    AppRef::parse(Source::Snap, name).ok()?;
    let s = &v["snap"];
    let (publisher, verified) = publisher_of(&s["publisher"]);
    Some(Candidate {
        name: name.to_string(),
        title: s["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or(name)
            .to_string(),
        summary: text(&s["summary"]),
        publisher,
        verified,
        version: text(&v["revision"]["version"]),
        download: v["revision"]["download"]["size"].as_u64().unwrap_or(0),
        installed: 0,
        updated: None,
        categories: categories_of(&s["categories"]),
        icon_url: icon_of(&s["media"]),
        confinement: v["revision"]["confinement"]
            .as_str()
            .unwrap_or("strict")
            .to_string(),
    })
}

/// `2026-03-02T10:15:30.123456Z` (or with an offset) to Unix seconds.
fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !(b[10] == b'T' || b[10] == b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (
        num(0, 4)?,
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    );
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    let offset = match b.get(i)? {
        b'Z' | b'z' => 0,
        sign @ (b'+' | b'-') => {
            let (oh, om) = (num(i + 1, i + 3)?, num(i + 4, i + 6)?);
            (oh * 3600 + om * 60) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    // days since 1970-01-01 (Howard Hinnant's civil-from-days, inverted)
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se - offset)
}

// ---------------------------------------------------------------------------------------
// Icons: fetched here, never by the UI

pub fn sha_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn is_png_or_jpeg(b: &[u8]) -> bool {
    b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
        || b.starts_with(&[0xff, 0xd8, 0xff])
}

/// The cached file for an icon URL, fetching it if it isn't cached. Anything wrong (not
/// https, too slow, too big, not a PNG or JPEG by its first bytes) is dropped quietly.
fn cached_icon(cfg: &Config, url: &str) -> Option<PathBuf> {
    if !url.starts_with("https://") || url.len() > 2000 {
        return None;
    }
    let file = cfg.icon_dir.join(format!("{}.png", sha_hex(url)));
    if file.is_file() {
        return Some(file);
    }
    let bytes = (cfg.fetch)(&Fetch {
        url,
        max_bytes: ICON_MAX_BYTES + 1,
        timeout: ICON_TIMEOUT,
        store_header: false,
    })
    .ok()?;
    if bytes.len() > ICON_MAX_BYTES || !is_png_or_jpeg(&bytes) {
        return None;
    }
    std::fs::create_dir_all(&cfg.icon_dir).ok()?;
    let tmp = cfg
        .icon_dir
        .join(format!(".{}.{}.tmp", sha_hex(url), std::process::id()));
    std::fs::write(&tmp, &bytes).ok()?;
    std::fs::rename(&tmp, &file).ok().or_else(|| {
        let _ = std::fs::remove_file(&tmp);
        None
    })?;
    Some(file)
}

fn entry_of(c: &Candidate, icon: Option<PathBuf>) -> AppEntry {
    let mut e = AppEntry::new(
        AppRef {
            source: Source::Snap,
            id: c.name.clone(),
        },
        &c.title,
        &c.summary,
    );
    e.icon = icon;
    e.categories = c.categories.clone();
    e.download_size = c.download;
    e.installed_size = c.installed;
    e.version = pikko_appsrc::model::clean(&c.version, 64);
    e.updated_unix = c.updated;
    e.publisher = c
        .publisher
        .as_deref()
        .map(|p| pikko_appsrc::model::clean(p, 100));
    e.verified = c.verified;
    e
}

// ---------------------------------------------------------------------------------------
// The backend

impl SnapBackend {
    fn store_find(&self, query: &str) -> Result<Vec<Candidate>, SourceError> {
        let url = format!(
            "{}?q={}&fields={}",
            self.cfg.store_url,
            percent_encode(query),
            STORE_FIELDS
        );
        let body = (self.cfg.fetch)(&Fetch {
            url: &url,
            max_bytes: STORE_MAX_BYTES,
            timeout: STORE_TIMEOUT,
            store_header: true,
        })
        .map_err(|_| unavailable())?;
        let v: Value = serde_json::from_slice(&body).map_err(|_| unavailable())?;
        Ok(v["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(from_store)
            .collect())
    }

    fn snapd_find(&self, param: &str, value: &str) -> Result<Vec<Candidate>, SourceError> {
        let r = self.snapd(
            "GET",
            &format!("/v2/find?{param}={}", percent_encode(value)),
            None,
        )?;
        Ok(r.json["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(from_snapd)
            .collect())
    }

    /// The one snap called `name`, from snapd when it is there, else from the store.
    fn exact(&self, name: &str) -> Result<Candidate, SourceError> {
        let found = if self.snapd_up() {
            self.snapd_find("name", name)?
        } else {
            self.store_find(name)?
        };
        found
            .into_iter()
            .find(|c| c.name == name)
            .ok_or(SourceError::NotFound)
    }
}

/// The catalogue doesn't list a snap's plugs before it is installed, so only a
/// classic (unsandboxed) snap is answered; a strict one shows its lines.
fn answers_of(c: &Candidate) -> Vec<pikko_appsrc::Answer> {
    let open = c.confinement == "classic" || c.confinement == "devmode";
    answers_in_words(&Metadata::Snap {
        classic: open,
        plugs: &[],
    })
}

fn permissions_of(c: &Candidate) -> Vec<PermissionLine> {
    let open = c.confinement == "classic" || c.confinement == "devmode";
    let lines = permissions_in_words(&Metadata::Snap {
        classic: open,
        plugs: &[],
    });
    if lines.is_empty() {
        // the catalogue doesn't list a snap's plugs before it is installed
        return vec![PermissionLine {
            words: "Runs in a sandbox, apart from your other files".into(),
            level: Level::Info,
        }];
    }
    lines
}

impl SourceBackend for SnapBackend {
    fn source(&self) -> Source {
        Source::Snap
    }

    /// snapd refreshes its own snaps on a timer, and the public endpoint is read live.
    fn refresh(&self) -> Result<(), SourceError> {
        Ok(())
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<AppEntry>, SourceError> {
        let mut found = if self.snapd_up() {
            self.snapd_find("q", query)?
        } else {
            self.store_find(query)?
        };
        found.truncate(limit);
        let mut out = Vec::new();
        for (i, c) in found.iter().enumerate() {
            let icon = if i < ICONS_PER_SEARCH {
                c.icon_url
                    .as_deref()
                    .and_then(|u| cached_icon(&self.cfg, u))
            } else {
                None
            };
            out.push(entry_of(c, icon));
        }
        Ok(out)
    }

    fn plan(&self, app: &AppRef) -> Result<InstallPlan, SourceError> {
        let name = checked(app)?;
        let c = self.exact(name)?;
        let have_snapd = self.snapd_up();
        let mut download = c.download;
        let mut steps = vec![format!("Install {}", c.title)];
        if !have_snapd {
            download += self.apt.download_size("snapd")?;
            steps.insert(0, "Install the Snap service".to_string());
        }
        Ok(InstallPlan {
            app: app.clone(),
            name: pikko_appsrc::model::clean(&c.title, 100),
            download_size: download,
            installed_size: c.installed,
            permissions: permissions_of(&c),
            answers: answers_of(&c),
            needs_snapd: !have_snapd,
            steps,
        })
    }

    fn install(&self, app: &AppRef, progress: &mut dyn FnMut(Progress)) -> Result<(), SourceError> {
        let name = checked(app)?.to_string();
        let mut snapd_just_installed = false;
        if !self.snapd_up() {
            // 1. the Snap service, through Ubuntu's installer (polkit asks the person)
            progress(Progress {
                step: "Installing the Snap service".into(),
                percent: None,
            });
            self.apt.install("snapd", &mut |p| {
                progress(Progress {
                    step: "Installing the Snap service".into(),
                    percent: p.percent,
                })
            })?;
            // 2. its socket
            let deadline = Instant::now() + self.cfg.snapd_wait;
            while !self.snapd_up() {
                if Instant::now() >= deadline {
                    return Err(SourceError::Other(
                        "The Snap service was installed but didn't start. Please try again.".into(),
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            snapd_just_installed = true;
        }
        // 3. the app; after the Snap service worked, any failure says so
        progress(Progress {
            step: "Installing the app".into(),
            percent: None,
        });
        let result = self
            .snapd(
                "POST",
                &format!("/v2/snaps/{name}"),
                Some("{\"action\":\"install\"}"),
            )
            .and_then(|r| {
                change_id(&r).and_then(|id| wait_for_change(self, &id, "install", progress))
            });
        match result {
            Err(_) if snapd_just_installed => Err(SourceError::SnapdReadyAppFailed),
            r => r,
        }
    }

    fn uninstall(&self, app: &AppRef) -> Result<(), SourceError> {
        let name = checked(app)?.to_string();
        if !self.snapd_up() {
            return Err(unavailable());
        }
        let r = self.snapd(
            "POST",
            &format!("/v2/snaps/{name}"),
            Some("{\"action\":\"remove\"}"),
        )?;
        let id = change_id(&r)?;
        wait_for_change(self, &id, "remove", &mut |_| {})
    }

    /// No snapd means no snaps; this never installs it.
    fn installed(&self) -> Result<Vec<InstalledApp>, SourceError> {
        if !self.snapd_up() {
            return Ok(Vec::new());
        }
        let r = self.snapd("GET", "/v2/snaps", None)?;
        Ok(r.json["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["type"].as_str().is_none_or(|t| t == "app"))
            .filter_map(|s| {
                let name = s["name"].as_str()?;
                let app = AppRef::parse(Source::Snap, name).ok()?;
                let title = s["title"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .unwrap_or(name);
                Some(InstalledApp {
                    app,
                    name: pikko_appsrc::model::clean(title, 100),
                })
            })
            .collect())
    }
}

fn change_id(r: &Reply) -> Result<String, SourceError> {
    r.json["change"].as_str().map(String::from).ok_or_else(|| {
        SourceError::Other("The Snap service gave an answer that wasn't understood.".into())
    })
}
