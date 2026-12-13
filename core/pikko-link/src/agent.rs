//! The link's one door to agentd: the ordinary Unix socket, as the person.
//! One JSON line out, one JSON line back; and one long subscription.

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
        })
    }
}

pub struct Subscription {
    r: BufReader<tokio::net::unix::OwnedReadHalf>,
    _w: tokio::net::unix::OwnedWriteHalf,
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
            if let Ok(r) = serde_json::from_str::<Response>(&line) {
                return Ok(Some(r));
            }
            // A line this version does not know is skipped, never guessed at.
        }
    }
}
