//! Pinned web apps as validated `.desktop` entries (GTK-free).
//!
//! A pinned web app is a Desktop Entry that opens one https site in a new
//! Firefox window. Every entry we write carries `X-Pikko-WebApp=true`; we
//! never overwrite or remove a file without that key.
//!
//! [`ready`] is the list of ready-made web apps, which open in Plutos
//! Browser's engine instead, each as an app of its own.
#![allow(
    clippy::collapsible_if,
    clippy::needless_range_loop,
    clippy::type_complexity
)]

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub mod ready;

/// The key that marks an entry of ours that opens a website: one the person
/// added, or a ready-made one ([`ready`]).
pub const KEY: &str = "X-Pikko-WebApp";
const URL_KEY: &str = "X-Pikko-WebUrl";
const ID_PREFIX: &str = "pikko-web-";
const ICON: &str = "pikko-web-letter";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebApp {
    pub id: String,
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebAppError {
    NotHttps,
    BadHost,
    UserInfo,
    BadPort,
    BadUrlCharacter,
    BadName,
}

impl fmt::Display for WebAppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotHttps => "only https addresses can be pinned",
            Self::BadHost => "the address needs a real site name such as example.com",
            Self::UserInfo => "addresses with a user name or password are not allowed",
            Self::BadPort => "only the standard https port is allowed",
            Self::BadUrlCharacter => "the address has a character that is not allowed",
            Self::BadName => "the name must be 1 to 40 characters",
        })
    }
}

impl std::error::Error for WebAppError {}

pub fn validate(name: &str, url: &str) -> Result<WebApp, WebAppError> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().to_string();
    let n = name.chars().count();
    if !(1..=40).contains(&n) {
        return Err(WebAppError::BadName);
    }
    let url = validate_url(url)?;
    Ok(WebApp {
        id: make_id(&name),
        name,
        url,
    })
}

fn validate_url(url: &str) -> Result<String, WebAppError> {
    if url.chars().any(|c| c.is_control() || c.is_whitespace())
        || url.contains(['"', '\\', '`', '$', '<', '>', '\''])
    {
        return Err(WebAppError::BadUrlCharacter);
    }
    if url.len() < 8 || !url[..8].eq_ignore_ascii_case("https://") {
        return Err(WebAppError::NotHttps);
    }
    let rest = &url[8..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (auth, tail) = rest.split_at(end);
    if auth.contains('@') {
        return Err(WebAppError::UserInfo);
    }
    if auth.starts_with('[') {
        return Err(WebAppError::BadHost);
    }
    let host = match auth.split_once(':') {
        None => auth,
        Some((h, port)) => {
            if port != "443" {
                return Err(WebAppError::BadPort);
            }
            h
        }
    };
    check_host(host)?;
    if !tail.is_ascii() {
        // Non-ASCII path characters must be percent-encoded.
        return Err(WebAppError::BadUrlCharacter);
    }
    Ok(format!("https://{}{}", host.to_ascii_lowercase(), tail))
}

fn check_host(host: &str) -> Result<(), WebAppError> {
    if host.is_empty() || !host.contains('.') {
        return Err(WebAppError::BadHost);
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return Err(WebAppError::BadHost);
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels
        .iter()
        .any(|l| l.is_empty() || l.starts_with('-') || l.ends_with('-'))
    {
        return Err(WebAppError::BadHost);
    }
    // IP addresses (v4) are refused: the last label of a name is never all digits.
    if labels
        .last()
        .is_some_and(|l| l.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(WebAppError::BadHost);
    }
    Ok(())
}

fn make_id(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let slug: String = slug.chars().take(40).collect();
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("{ID_PREFIX}{:08x}", fnv1a(name.as_bytes()))
    } else {
        format!("{ID_PREFIX}{slug}")
    }
}

fn fnv1a(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in bytes {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn escape_value(s: &str) -> String {
    s.replace('\\', "\\\\")
}

fn unescape_value(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// One Exec argument, quoted per the Desktop Entry spec when it needs it.
/// The reserved characters were already refused in URLs; `%` is doubled
/// because it starts a field code.
fn exec_arg(s: &str, always_quote: bool) -> String {
    let s = s.replace('%', "%%");
    let plain = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+%".contains(c));
    if plain && !always_quote {
        s
    } else {
        let s = s
            .replace('\\', "\\\\\\\\")
            .replace('"', "\\\\\"")
            .replace('`', "\\\\`")
            .replace('$', "\\\\$");
        format!("\"{s}\"")
    }
}

pub fn desktop_entry(app: &WebApp, browser: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={} --new-window {}\nIcon={}\nTerminal=false\nStartupWMClass={}\n{}=true\n{}={}\n",
        escape_value(&app.name),
        exec_arg(&browser.to_string_lossy(), false),
        exec_arg(&app.url, true),
        ICON,
        app.id,
        KEY,
        URL_KEY,
        app.url,
    )
}

pub fn find_browser() -> Option<PathBuf> {
    ["/usr/bin/firefox", "/snap/bin/firefox"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
}

fn is_ours(text: &str) -> bool {
    text.lines().any(|l| l.trim() == format!("{KEY}=true"))
}

fn valid_id(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
        && id.len() > ID_PREFIX.len()
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn file_for(dir: &Path, id: &str) -> io::Result<PathBuf> {
    if !valid_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a pinned web app id",
        ));
    }
    Ok(dir.join(format!("{id}.desktop")))
}

pub fn write(dir: &Path, app: &WebApp, browser: &Path) -> io::Result<PathBuf> {
    let path = file_for(dir, &app.id)?;
    std::fs::create_dir_all(dir)?;
    match std::fs::read_to_string(&path) {
        Ok(existing) if !is_ours(&existing) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a file with this name exists and was not made by Plutos",
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let tmp = dir.join(format!(".{}.tmp", app.id));
    std::fs::write(&tmp, desktop_entry(app, browser))?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(path)
}

pub fn list(dir: &Path) -> Vec<WebApp> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".desktop"))
        else {
            continue;
        };
        if !valid_id(id) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !is_ours(&text) {
            continue;
        }
        let get = |k: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
                .map(str::to_string)
        };
        let (Some(name), Some(url)) = (get("Name"), get(URL_KEY)) else {
            continue;
        };
        out.push(WebApp {
            id: id.to_string(),
            name: unescape_value(&name),
            url,
        });
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    out
}

pub fn remove(dir: &Path, id: &str) -> io::Result<()> {
    let path = file_for(dir, id)?;
    let text = std::fs::read_to_string(&path)?;
    if !is_ours(&text) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "this entry was not made by Plutos",
        ));
    }
    std::fs::remove_file(path)
}
