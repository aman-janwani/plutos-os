//! The local control socket: how Settings (and the `pikko` command, later)
//! drive pairing and the phone list. One JSON line in, one JSON line out.
//!
//! It is a 0600 socket in the person's own runtime folder. A phone can never
//! reach it: the phone's requests only ever go through the allow-list.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::allow::Level;
use crate::link::{Link, PairStatus};

/// Binds the socket, private from the first moment.
pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    // A mask of 0o177 makes the socket 0600 at birth, however open the umask.
    // SAFETY: umask only sets this process's file-creation mask.
    let old = unsafe { libc::umask(0o177) };
    let bound = UnixListener::bind(path);
    unsafe { libc::umask(old) };
    let l = bound?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

pub async fn serve(listener: UnixListener, link: Link) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let link = link.clone();
        tokio::spawn(async move { connection(stream, link).await });
    }
}

async fn connection(stream: UnixStream, link: Link) {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(v) => handle(&link, &v).await,
            Err(_) => json!({"ok": false, "error": "That isn't a request."}),
        };
        let mut out = reply.to_string();
        out.push('\n');
        if w.write_all(out.as_bytes()).await.is_err() {
            return;
        }
    }
}

fn level_of(s: &str) -> Option<Level> {
    serde_json::from_value(json!(s)).ok()
}

pub async fn handle(link: &Link, v: &Value) -> Value {
    let ok = |extra: Value| {
        let mut o = json!({"ok": true});
        if let (Some(a), Some(b)) = (o.as_object_mut(), extra.as_object()) {
            a.extend(b.clone());
        }
        o
    };
    let err = |e: &str| json!({"ok": false, "error": e});
    match v["cmd"].as_str().unwrap_or("") {
        "pair_start" => match link.pair_start().await {
            Ok(p) => ok(
                json!({"room": p.room, "fragment": p.fragment, "expires_in": p.expires_in.as_secs()}),
            ),
            Err(e) => err(e),
        },
        "pair_status" => match link.pair_status() {
            PairStatus::Idle => ok(json!({"state": "idle"})),
            PairStatus::Waiting { expires_in } => {
                ok(json!({"state": "waiting", "expires_in": expires_in.as_secs()}))
            }
            PairStatus::Request {
                name,
                code,
                expires_in,
            } => ok(
                json!({"state": "request", "name": name, "code": code, "expires_in": expires_in.as_secs()}),
            ),
        },
        "pair_allow" => match link.pair_allow(v["code"].as_str().unwrap_or("")) {
            Ok(()) => ok(json!({})),
            Err(e) => err(e),
        },
        "pair_deny" => {
            link.pair_deny();
            ok(json!({}))
        }
        "pair_cancel" => {
            link.pair_cancel();
            ok(json!({}))
        }
        "phones" => ok(json!({"phones": link.phones().into_iter().map(|p| json!({
            "id": p.id, "name": p.name, "level": p.level, "paired_unix": p.paired_unix,
        })).collect::<Vec<_>>()})),
        "set_level" => match (v["id"].as_str(), v["level"].as_str().and_then(level_of)) {
            (Some(id), Some(level)) if link.set_level(id, level) => ok(json!({})),
            _ => err("No such phone or level."),
        },
        "remove" => match v["id"].as_str() {
            Some(id) if link.remove(id) => ok(json!({})),
            _ => err("No such phone."),
        },
        "remove_all" => ok(json!({"removed": link.remove_all()})),
        _ => err("Unknown command."),
    }
}
