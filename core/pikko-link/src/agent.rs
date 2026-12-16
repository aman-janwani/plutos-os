//! The link's one door to agentd: the ordinary Unix socket, as the person.
//! One JSON line out, one JSON line back; and one long subscription.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use pikko_agent::ipc::{Request, Response};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// The longest reply line read (a picture is about 110 KB).
pub const MAX_LINE: usize = 4 * 1024 * 1024;
/// How long one request may take. A model can be slow; a hung socket is not.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Agent {
    pub socket: PathBuf,
}

async fn read_line<R: AsyncBufReadExt + Unpin>(r: &mut R) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    loop {
        let (done, used) = {
            let buf = r.fill_buf().await?;
            if buf.is_empty() {
                return Ok(if line.is_empty() {
                    None
                } else {
                    Some(String::from_utf8_lossy(&line).into_owned())
                });
            }
            match buf.iter().position(|b| *b == b'\n') {
                Some(i) => {
                    line.extend(&buf[..i]);
                    (true, i + 1)
                }
                None => {
                    line.extend(buf);
                    (false, buf.len())
                }
            }
        };
        r.consume(used);
        if line.len() > MAX_LINE {
            return Err(std::io::Error::other("agentd sent a line that is too long"));
        }
        if done {
            return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
        }
    }
}

impl Agent {
    pub fn new(socket: PathBuf) -> Self {
        Agent { socket }
    }

    /// One request, one reply.
    pub async fn call(&self, req: &Request) -> std::io::Result<Response> {
        let fut = async {
            let stream = UnixStream::connect(&self.socket).await?;
            let (r, mut w) = stream.into_split();
            let mut line = serde_json::to_string(req).map_err(std::io::Error::other)?;
            line.push('\n');
            w.write_all(line.as_bytes()).await?;
            let mut r = BufReader::new(r);
            let reply = read_line(&mut r)
                .await?
                .ok_or_else(|| std::io::Error::other("agentd hung up"))?;
            serde_json::from_str::<Response>(&reply).map_err(std::io::Error::other)
        };
        tokio::time::timeout(CALL_TIMEOUT, fut)
            .await
            .map_err(|_| std::io::Error::other("agentd took too long"))?
    }

    /// Opens a subscription: the first reply is the `Status`; events follow.
    pub async fn subscribe(&self) -> std::io::Result<Subscription> {
        let stream = UnixStream::connect(&self.socket).await?;
        let (r, mut w) = stream.into_split();
        w.write_all(b"{\"type\":\"subscribe\"}\n").await?;
        Ok(Subscription {
            r: BufReader::new(r),
            _w: w,
            noted: HashSet::new(),
        })
    }
}

pub struct Subscription {
    r: BufReader<tokio::net::unix::OwnedReadHalf>,
    _w: tokio::net::unix::OwnedWriteHalf,
    /// Event types already reported as unreadable (each is said once).
    noted: HashSet<String>,
}

impl Subscription {
    /// The next event, or `None` when agentd hung up.
    pub async fn next(&mut self) -> std::io::Result<Option<Response>> {
        loop {
            let Some(line) = read_line(&mut self.r).await? else {
                return Ok(None);
            };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Response>(&line) {
                Ok(r) => return Ok(Some(r)),
                // A line this version can't read is skipped, never guessed at,
                // and said once per event type so a mismatch is easy to spot.
                Err(e) => {
                    if let Some(note) = skip_note(&mut self.noted, &line, &e) {
                        eprintln!("{note}");
                    }
                }
            }
        }
    }
}

/// The longest event type named in a note.
const MAX_TYPE: usize = 40;

/// What to say about an event line that couldn't be read: its type and where
/// reading stopped, never its content (it can hold a question or a file
/// name). `None` once that type has been reported.
fn skip_note(noted: &mut HashSet<String>, line: &str, err: &serde_json::Error) -> Option<String> {
    let kind = serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| v.get("type")?.as_str().map(str::to_owned))
        .filter(|t| {
            t.len() <= MAX_TYPE && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .unwrap_or_else(|| "unreadable".to_owned());
    if !noted.insert(kind.clone()) {
        return None;
    }
    Some(format!(
        "agentd sent a {kind} event this link can't read ({:?} error at line {}, column {}); skipped. Further {kind} events like it are skipped quietly.",
        err.classify(),
        err.line(),
        err.column(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err_for(line: &str) -> serde_json::Error {
        serde_json::from_str::<Response>(line).unwrap_err()
    }

    #[test]
    fn a_bad_question_is_named_once_without_its_content() {
        let line = r#"{"type":"question","data":{"id":"e2e-question","summary":"Delete my thesis?","approve_label":"Delete","where":"device","expires_in_secs":600}}"#;
        let mut noted = HashSet::new();
        let note = skip_note(&mut noted, line, &err_for(line)).expect("first time is said");
        assert!(note.contains("question event"), "{note}");
        assert!(
            !note.contains("thesis"),
            "content must not be logged: {note}"
        );
        assert!(
            !note.contains("e2e-question"),
            "content must not be logged: {note}"
        );
        assert_eq!(skip_note(&mut noted, line, &err_for(line)), None);
    }

    #[test]
    fn an_unknown_type_is_named_and_odd_types_are_not_echoed() {
        let mut noted = HashSet::new();
        let line = r#"{"type":"from_the_future","data":{}}"#;
        let note = skip_note(&mut noted, line, &err_for(line)).unwrap();
        assert!(note.contains("from_the_future event"), "{note}");
        let odd = r#"{"type":"<script> secret stuff","data":{}}"#;
        let note = skip_note(&mut noted, odd, &err_for(odd)).unwrap();
        assert!(
            note.contains("unreadable event") && !note.contains("secret"),
            "{note}"
        );
        let junk = "not json at all";
        assert_eq!(
            skip_note(&mut noted, junk, &err_for(junk)),
            None,
            "unreadable was already said"
        );
    }
}
