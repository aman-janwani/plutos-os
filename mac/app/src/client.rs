//! Talking to agentd: one JSON line per message over its Unix socket.

use std::path::{Path, PathBuf};

use pikko_ipc::{AppReply, AppRequest, Request, Response};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// What an agentd that doesn't know a request answers.
const OLD_AGENTD_WORDS: &str = "I didn't understand that request.";

/// The longest answer line read. A longer one is an error, not memory.
const LINE_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum ClientError {
    /// Nobody answered on the socket.
    NotRunning(std::io::Error),
    Io(std::io::Error),
    /// agentd closed the connection before its last reply.
    Closed,
    /// This agentd is older than the app and doesn't know its messages.
    TooOld,
    /// agentd answered with an error.
    Agent(String),
    /// An answer that doesn't belong to this request.
    Unexpected(Box<Response>),
    /// A line that isn't an answer, or is longer than any answer.
    BadLine(String),
}

/// Words a person may read. The details (an OS error, the answer that came)
/// stay in the value and its `source`, never in these words.
impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ClientError::NotRunning(_) => "The assistant isn't running.",
            ClientError::Io(_) => "The assistant couldn't be reached.",
            ClientError::Closed => "The assistant stopped before it answered.",
            ClientError::TooOld => "The assistant is older than this app.",
            ClientError::Agent(_) => "The assistant couldn't do that.",
            ClientError::Unexpected(_) | ClientError::BadLine(_) => {
                "The assistant gave an answer this app doesn't understand."
            }
        })
    }
}

impl std::error::Error for ClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ClientError::NotRunning(e) | ClientError::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// Whether `reply` is the last one to a request. Steps and questions waiting
/// for a yes come before it.
pub fn is_final(reply: &AppReply) -> bool {
    !matches!(reply, AppReply::Step { .. } | AppReply::Asking { .. })
}

/// A client of the agentd at one socket. Each call has its own connection.
#[derive(Debug, Clone)]
pub struct AgentClient {
    socket: PathBuf,
}

impl AgentClient {
    pub fn new(socket: impl AsRef<Path>) -> AgentClient {
        AgentClient {
            socket: socket.as_ref().to_path_buf(),
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Sends one request and reads its one answer. Not for streamed asks.
    /// An `App` request an older agentd doesn't know is `TooOld`.
    pub async fn request(&self, request: Request) -> Result<Response, ClientError> {
        let stream = self.connect().await?;
        exchange(stream, &request).await
    }

    /// Sends `request` on a connection of its own and hands each reply to
    /// `on`, in order, until the last one (see [`is_final`]).
    pub async fn run(
        &self,
        request: AppRequest,
        mut on: impl FnMut(AppReply),
    ) -> Result<(), ClientError> {
        let stream = self.connect().await?;
        let (read, mut write) = stream.into_split();
        send(&mut write, &Request::App(request)).await?;
        let mut reader = BufReader::new(read);
        loop {
            match read_response(&mut reader).await? {
                Response::App(reply) => {
                    let last = is_final(&reply);
                    on(reply);
                    if last {
                        return Ok(());
                    }
                }
                Response::Error { message } => return Err(refused(message)),
                other => return Err(ClientError::Unexpected(Box::new(other))),
            }
        }
    }

    async fn connect(&self) -> Result<UnixStream, ClientError> {
        UnixStream::connect(&self.socket)
            .await
            .map_err(ClientError::NotRunning)
    }
}

/// One request and its one answer on `stream`.
pub(crate) async fn exchange(
    stream: UnixStream,
    request: &Request,
) -> Result<Response, ClientError> {
    let (read, mut write) = stream.into_split();
    send(&mut write, request).await?;
    let response = read_response(&mut BufReader::new(read)).await?;
    match response {
        Response::Error { message } if matches!(request, Request::App(_)) => Err(refused(message)),
        other => Ok(other),
    }
}

fn refused(message: String) -> ClientError {
    if message == OLD_AGENTD_WORDS {
        ClientError::TooOld
    } else {
        ClientError::Agent(message)
    }
}

async fn send<W: AsyncWriteExt + Unpin>(
    write: &mut W,
    request: &Request,
) -> Result<(), ClientError> {
    let mut line =
        serde_json::to_string(request).map_err(|e| ClientError::BadLine(e.to_string()))?;
    line.push('\n');
    write
        .write_all(line.as_bytes())
        .await
        .map_err(ClientError::Io)
}

async fn read_response<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
) -> Result<Response, ClientError> {
    let mut line = Vec::new();
    let n = (&mut *reader)
        .take(LINE_LIMIT)
        .read_until(b'\n', &mut line)
        .await
        .map_err(ClientError::Io)?;
    if n == 0 {
        return Err(ClientError::Closed);
    }
    if line.last() != Some(&b'\n') {
        return Err(if n as u64 >= LINE_LIMIT {
            ClientError::BadLine("longer than any answer".into())
        } else {
            ClientError::Closed
        });
    }
    serde_json::from_slice(&line).map_err(|e| ClientError::BadLine(e.to_string()))
}
