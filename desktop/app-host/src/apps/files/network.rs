//! Network folders: the address a person types, and the connection.
//!
//! Only `smb://`, `sftp://` and `davs://` are accepted, typed into one box.
//! A password never travels in the address (or through the page at all): when
//! the server wants one, the host asks in its own window (`passwd.rs`) and
//! the answer goes straight to the `GMountOperation`.

use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use pikko_app_bridge::DriveView;

use super::drives::Remote;
use super::passwd::{NativePrompt, SecretPrompt};
use super::{Files, NOT_THERE};
use crate::backend::{AppCtx, TokenTarget};

/// The longest address, in characters.
pub const MAX_ADDRESS_CHARS: usize = 300;
/// How long a connection may take before the person is told.
const CONNECT_SECONDS: u32 = 60;

pub const COULD_NOT_REACH: &str = "I couldn't reach that.";
const PASSWORD_IN_ADDRESS: &str = "Don't put your password in the address. I'll ask for it safely.";

/// An address that passed [`parse_address`]. Never holds a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    /// Starts with `/` (or is empty); as typed, percent-escapes kept.
    pub path: String,
}

impl Url {
    /// The address as GIO takes it.
    pub fn to_uri(&self) -> String {
        let mut s = format!("{}://", self.scheme);
        if let Some(u) = &self.user {
            s.push_str(u);
            s.push('@');
        }
        s.push_str(&self.host);
        if let Some(p) = self.port {
            s.push(':');
            s.push_str(&p.to_string());
        }
        s.push_str(if self.path.is_empty() {
            "/"
        } else {
            &self.path
        });
        s
    }

    /// A name for the sidebar: the share or folder, then the server.
    pub fn label(&self) -> String {
        let last = self
            .path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(percent_decode);
        match last {
            Some(l) => format!("{l} on {}", self.host),
            None => self.host.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    Empty,
    TooLong,
    /// Not smb, sftp or davs.
    Scheme,
    NoHost,
    PasswordInAddress,
    Malformed,
}

impl NetError {
    /// Plain words for the person.
    pub fn words(&self) -> &'static str {
        match self {
            NetError::PasswordInAddress => PASSWORD_IN_ADDRESS,
            NetError::Empty => "Type the address of the folder, like smb://server/share.",
            NetError::TooLong => "That address is too long.",
            NetError::Scheme => "I can connect to smb://, sftp:// and davs:// folders.",
            NetError::NoHost => "That address needs a server name.",
            NetError::Malformed => "I couldn't read that address.",
        }
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.words())
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    pikko_apps_core::files::display_name(std::ffi::OsStr::new(
        &String::from_utf8_lossy(&out).into_owned(),
    ))
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

/// Reads what the person typed. Only `smb`, `sftp` and `davs`; a host is
/// required; no password in the address; 300 characters at most.
pub fn parse_address(s: &str) -> Result<Url, NetError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(NetError::Empty);
    }
    if s.chars().count() > MAX_ADDRESS_CHARS {
        return Err(NetError::TooLong);
    }
    if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(NetError::Malformed);
    }
    let (scheme, rest) = s.split_once("://").ok_or(NetError::Scheme)?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "smb" | "sftp" | "davs") {
        return Err(NetError::Scheme);
    }
    // Nothing after the path that GIO would take as more than a place.
    if rest.contains('?') || rest.contains('#') || rest.contains('\\') || rest.contains("%00") {
        return Err(NetError::Malformed);
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (user, hostport) = match authority.rfind('@') {
        Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
        None => (None, authority),
    };
    if let Some(u) = user {
        // A colon in the user part is `user:password`.
        if u.contains(':') {
            return Err(NetError::PasswordInAddress);
        }
        if u.is_empty() || u.contains('@') || u.contains('[') || u.contains(']') {
            return Err(NetError::Malformed);
        }
    }
    let (host, port) = split_host_port(hostport)?;
    if host.is_empty() {
        return Err(NetError::NoHost);
    }
    Ok(Url {
        scheme,
        user: user.map(str::to_owned),
        host: host.to_owned(),
        port,
        path: path.to_owned(),
    })
}

fn split_host_port(hp: &str) -> Result<(&str, Option<u16>), NetError> {
    let (host, port_text) = if let Some(inner) = hp.strip_prefix('[') {
        // [::1] or [::1]:445
        let (v6, after) = inner.split_once(']').ok_or(NetError::Malformed)?;
        if v6.is_empty()
            || !v6
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        {
            return Err(NetError::Malformed);
        }
        let port = match after {
            "" => None,
            a => Some(a.strip_prefix(':').ok_or(NetError::Malformed)?),
        };
        (&hp[..v6.len() + 2], port)
    } else {
        match hp.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hp, None),
        }
    };
    if !host.starts_with('[')
        && !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    {
        return Err(if host.is_empty() {
            NetError::NoHost
        } else {
            NetError::Malformed
        });
    }
    let port = match port_text {
        None => None,
        Some(p) => {
            let n: u16 = p.parse().map_err(|_| NetError::Malformed)?;
            if n == 0 {
                return Err(NetError::Malformed);
            }
            Some(n)
        }
    };
    Ok((host, port))
}

// ------------------------------------------------------------- connecting

/// The operation GIO uses for any question the server has. The real
/// `ask-password` signal is connected here: the answer is read from the
/// native prompt and goes straight to `set_password`; nothing else sees it.
pub fn make_mount_operation(prompt: Rc<dyn SecretPrompt>) -> gio::MountOperation {
    let op = gio::MountOperation::new();
    op.connect_ask_password(move |op, message, default_user, _domain, flags| {
        if !flags.contains(gio::AskPasswordFlags::NEED_PASSWORD) {
            // Only a user name or a domain was asked for: nothing is
            // guessed on the person's behalf.
            op.reply(gio::MountOperationResult::Aborted);
            return;
        }
        let user = (!default_user.is_empty()).then_some(default_user);
        let remember = flags.contains(gio::AskPasswordFlags::SAVING_SUPPORTED);
        match prompt.ask(message, user, remember) {
            Some(secret) => {
                if flags.contains(gio::AskPasswordFlags::NEED_USERNAME)
                    && let Some(u) = secret.user()
                {
                    op.set_username(Some(u));
                }
                op.set_password(Some(secret.expose()));
                // "Remember" is gvfs's own keyring path (ruling 10).
                op.set_password_save(if secret.remember() {
                    gio::PasswordSave::Permanently
                } else {
                    gio::PasswordSave::Never
                });
                drop(secret);
                op.reply(gio::MountOperationResult::Handled);
            }
            None => op.reply(gio::MountOperationResult::Aborted),
        }
    });
    op
}

fn mount_words(e: &glib::Error) -> &'static str {
    if e.matches(gio::IOErrorEnum::FailedHandled) || e.matches(gio::IOErrorEnum::Cancelled) {
        "Okay, I didn't connect."
    } else if e.matches(gio::IOErrorEnum::PermissionDenied) {
        "That user name or password wasn't accepted."
    } else {
        COULD_NOT_REACH
    }
}

/// `FilesConnect`: mounts the folder and makes it a place the page can open.
pub async fn connect(files: &Files, ctx: &AppCtx, address: &str) -> Result<DriveView, String> {
    let url = parse_address(address).map_err(|e| e.words().to_owned())?;
    let uri = url.to_uri();
    let hub = files.hub(ctx);

    let prompt: Rc<dyn SecretPrompt> = Rc::new(NativePrompt::new(ctx.window.parent()));
    let op = make_mount_operation(prompt);
    let file = gio::File::for_uri(&uri);
    let mount = file.mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&op));
    let timeout = glib::timeout_future_seconds(CONNECT_SECONDS);
    futures_util::pin_mut!(mount);
    let outcome = match futures_util::future::select(mount, timeout).await {
        futures_util::future::Either::Left((r, _)) => r,
        // The mount future is dropped here, which cancels it.
        futures_util::future::Either::Right(_) => return Err(COULD_NOT_REACH.to_owned()),
    };
    match outcome {
        Ok(()) => {}
        Err(e) if e.matches(gio::IOErrorEnum::AlreadyMounted) => {}
        Err(e) => return Err(mount_words(&e).to_owned()),
    }

    // gvfs's FUSE mount is how the rest of Files reads it. Without it the
    // folder is connected but can't be shown here.
    let path: PathBuf = file
        .path()
        .and_then(|p| std::fs::canonicalize(p).ok())
        .ok_or_else(|| "I connected, but I can't show that folder here.".to_owned())?;
    let label = url.label();
    hub.add_remote(Remote {
        uri: uri.clone(),
        label: label.clone(),
        path,
    });
    let token = ctx.tokens.borrow_mut().issue(TokenTarget::Uri(uri));
    Ok(DriveView {
        label,
        token,
        mounted: true,
        removable: false,
        network: true,
    })
}

/// Disconnects a network folder (`FilesEject` on its token): refused while
/// anything is being copied, as for a drive.
pub async fn disconnect(files: &Files, ctx: &AppCtx, uri: &str) -> Result<(), String> {
    let hub = files.hub(ctx);
    hub.check_idle()?;
    let file = gio::File::for_uri(uri);
    // GIO has no async form of this lookup; it asks the in-process mount list.
    let mount = file
        .find_enclosing_mount(gio::Cancellable::NONE)
        .map_err(|_| NOT_THERE.to_owned())?;
    mount
        .unmount_with_operation_future(gio::MountUnmountFlags::NONE, gio::MountOperation::NONE)
        .await
        .map_err(|_| "I couldn't disconnect that. Something may still be using it.".to_owned())?;
    hub.remove_remote(uri);
    Ok(())
}
