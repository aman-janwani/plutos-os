//! The helper socket's wire format: one JSON request per line, one JSON
//! response per line, mirroring every `InputHelper` method.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use super::action::{ComputerAction, Element, Point, Rect};
use super::helper::{BarState, Capture, HelperError, HelperEvent, InputHelper, Permission};
use super::pap::{
    Mark, PapConfig, PapFiles, PapFilesQuery, PapInvoke, PapInvokeOutcome, PapOut, PapRead,
    PapScope,
};

/// The largest request line the helper reads (typed text is the big one).
pub const MAX_REQUEST_BYTES: u64 = 1024 * 1024;
/// The largest response line the client reads (a screen image is the big one).
pub const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

/// The most characters one `Type` action may carry. The helper refuses more,
/// whatever the daemon's rules said (the daemon checks too).
pub const MAX_TYPED_CHARS: usize = 2000;
/// What a longer `Type` is refused with.
pub const TOO_MUCH_TO_TYPE: &str = "That's too much to type at once.";

pub(crate) const GARBLED: &str = "The screen helper sent something I didn't understand.";
/// What a helper answers a line it can't read as a request, such as a
/// request newer than the helper (`RemoteHelper` turns it into "This helper
/// can't read app trees." for the PAP requests).
pub(crate) const BAD_REQUEST: &str = "The screen helper didn't understand that request.";
const TOO_BIG: &str = "That request was too big.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Screens,
    Capture {
        window: Option<String>,
    },
    Elements,
    ElementAt {
        at: Point,
    },
    Focused,
    Perform {
        action: ComputerAction,
        /// The seq of the PAP tree the model saw, for a key ref in
        /// `action` (`InputHelper::perform_seen`). Left out when None, so
        /// an older helper reads the request as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pap_seq: Option<u64>,
    },
    /// "Was there hardware input in the last `window_ms` milliseconds?"
    UserActiveSince {
        window_ms: u64,
    },
    Bar {
        state: BarState,
    },
    Events,
    /// Opens the System Settings pane for one permission. Sent only when the
    /// person asks for it; the helper never does this on its own.
    OpenSettings {
        which: Permission,
    },
    /// "Is the screen being shared with someone else?"
    Shared,
    /// `do --even-while-sharing`: for the session that starts (`true`) or
    /// ends (`false`), a shared screen is not a reason to refuse.
    AllowShared {
        allow: bool,
    },
    /// One read of the merged desktop tree as PAP frames (Task 4): a diff
    /// from `since` if the helper still keeps that tree, else a snapshot.
    PapRead {
        #[serde(default)]
        since: Option<u64>,
        scope: PapScope,
        #[serde(default)]
        shape: pap_tree::Shape,
        /// False: a pure look, nothing kept (see `PapRead::keep`).
        #[serde(
            default = "super::pap::wire::keep_by_default",
            skip_serializing_if = "super::pap::wire::is_true"
        )]
        keep: bool,
    },
    /// agentd's `[pap]` values, once at session start (F28).
    PapConfig {
        config: PapConfig,
    },
    /// Nobody needs the apps' trees for now (`InputHelper::pap_end`).
    PapEnd,
    /// The apps' rights the text loop decided (`InputHelper::pap_rights`).
    PapRights {
        rights: std::collections::BTreeMap<String, u8>,
    },
    /// The sites' rights the text loop decided (`InputHelper::pap_sites`,
    /// Task 44a), on their own line.
    PapSites {
        sites: std::collections::BTreeMap<String, u8>,
    },
    /// One named action (Task 17).
    PapInvoke {
        invoke: PapInvoke,
    },
    /// The files a named action may change (Task 17a).
    PapFiles {
        query: PapFilesQuery,
    },
    /// Waits for a condition on the apps' trees, at most `timeout_ms`
    /// (Task 28): `pap_tree::parse`'s grammar.
    PapWait {
        cond: String,
        timeout_ms: u32,
    },
    /// Teaching marks pinned to nodes, drawn until the next (Task 32); an
    /// empty list takes them away.
    PapTeach {
        marks: Vec<Mark>,
    },
    /// A picture of one canvas node alone (Task 35), answered as `Capture`.
    PapCanvas {
        node: u64,
    },
}

/// Every request and answer line carries a number. The answer echoes its
/// request's number, so an answer can never be taken for a different call.
///
/// Written with the body's fields beside `id`. Read back by hand rather
/// than with `serde(flatten)`, which would copy the whole line (a screen
/// image's base64 is most of it) into a buffer before looking at it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Envelope<T> {
    pub id: u64,
    #[serde(flatten)]
    pub body: T,
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Envelope<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(EnvelopeVisitor(std::marker::PhantomData))
    }
}

struct EnvelopeVisitor<T>(std::marker::PhantomData<T>);

/// The entries of the line other than `id`, passed on as they are read.
struct WithoutId<A> {
    map: A,
    id: Option<u64>,
}

impl<'de, A: serde::de::MapAccess<'de>> serde::de::MapAccess<'de> for WithoutId<A> {
    type Error = A::Error;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        use serde::de::{Error, IntoDeserializer};
        while let Some(key) = self.map.next_key::<String>()? {
            if key == "id" {
                if self.id.replace(self.map.next_value()?).is_some() {
                    return Err(A::Error::duplicate_field("id"));
                }
                continue;
            }
            return seed
                .deserialize(IntoDeserializer::<A::Error>::into_deserializer(key))
                .map(Some);
        }
        Ok(None)
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, A::Error> {
        self.map.next_value_seed(seed)
    }
}

impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for EnvelopeVisitor<T> {
    type Value = Envelope<T>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a numbered request or answer")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Envelope<T>, A::Error> {
        let mut rest = WithoutId { map, id: None };
        let body = T::deserialize(serde::de::value::MapAccessDeserializer::new(&mut rest))?;
        // Entries the body didn't ask for are still to be read: `id` may come last.
        while serde::de::MapAccess::next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>(
            &mut rest,
        )?
        .is_some()
        {}
        let id = rest
            .id
            .ok_or_else(|| <A::Error as serde::de::Error>::missing_field("id"))?;
        Ok(Envelope { id, body })
    }
}

/// A screen image on the wire: the PNG travels as base64 text, written
/// straight from the bytes and decoded straight into them, so the text is
/// never held as a second copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireCapture {
    #[serde(with = "base64_bytes")]
    pub png: Vec<u8>,
    pub origin: Point,
    pub scale: f64,
}

mod base64_bytes {
    use base64::Engine;
    use base64::display::Base64Display;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&Base64Display::new(bytes, &STANDARD))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct Text;
        impl de::Visitor<'_> for Text {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("base64 text")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Vec<u8>, E> {
                STANDARD.decode(v).map_err(|_| E::custom("not base64"))
            }
        }
        d.deserialize_str(Text)
    }
}

impl From<Capture> for WireCapture {
    /// Takes the image as it is: no copy.
    fn from(c: Capture) -> Self {
        Self {
            png: c.png,
            origin: c.origin,
            scale: c.scale,
        }
    }
}

impl WireCapture {
    pub fn into_capture(self) -> Capture {
        Capture {
            png: self.png,
            origin: self.origin,
            scale: self.scale,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Response {
    Screens(Vec<Rect>),
    Capture(WireCapture),
    Elements(Vec<Element>),
    Element(Option<Element>),
    Active(bool),
    Events(Vec<HelperEvent>),
    Shared(bool),
    /// The answer to `PapRead`: whole frames, each as base64 text.
    PapFrames {
        frames: Vec<String>,
    },
    /// The answer to a `PapRead` that keeps, from a helper with fd 4: its
    /// frames are the `count` ones there from seq `first` on, and no others
    /// (`pap::stream`).
    PapStreamed {
        first: u64,
        count: u32,
    },
    /// The answer to `PapInvoke`.
    PapInvoked(PapInvokeOutcome),
    /// The answer to `PapFiles`.
    PapFiles(PapFiles),
    /// The answer to `PapWait`, once its condition held or its time was up.
    PapWaited {
        outcome: pap_tree::WaitOutcome,
    },
    Done,
    /// The answer to a lesson's `PapConfig` (ADR-0040): the helper now
    /// expects the person's input and refuses the assistant's own. An
    /// older helper answers `Done`, and no lesson starts.
    LessonOn,
    Error(HelperError),
}

/// Runs one request against a helper.
pub async fn handle(helper: &dyn InputHelper, req: Request) -> Response {
    let answer = match req {
        Request::Screens => helper.screens().await.map(Response::Screens),
        Request::Capture { window } => helper
            .capture(window.as_deref())
            .await
            .map(|c| Response::Capture(c.into())),
        Request::Elements => helper.elements().await.map(Response::Elements),
        Request::ElementAt { at } => helper.element_at(at).await.map(Response::Element),
        Request::Focused => helper.focused().await.map(Response::Element),
        Request::Perform { action, pap_seq } => match &action {
            // The helper's own limit: it never types more, whoever asks.
            ComputerAction::Type { text } if text.chars().nth(MAX_TYPED_CHARS).is_some() => {
                Err(HelperError::Failed(TOO_MUCH_TO_TYPE.into()))
            }
            _ => helper
                .perform_seen(&action, pap_seq)
                .await
                .map(|()| Response::Done),
        },
        Request::UserActiveSince { window_ms } => {
            match Instant::now().checked_sub(Duration::from_millis(window_ms)) {
                Some(since) => helper.user_active_since(since).await.map(Response::Active),
                // A window longer than this computer has been on: say "active",
                // the answer that pauses rather than acts.
                None => Ok(Response::Active(true)),
            }
        }
        Request::Bar { state } => helper.bar(state).await.map(|()| Response::Done),
        Request::Events => helper.events().await.map(Response::Events),
        Request::OpenSettings { which } => {
            helper.open_settings(which).await.map(|()| Response::Done)
        }
        Request::Shared => helper.shared().await.map(Response::Shared),
        Request::AllowShared { allow } => helper.allow_shared(allow).await.map(|()| Response::Done),
        Request::PapRead {
            since,
            scope,
            shape,
            keep,
        } => helper
            .pap_read(PapRead {
                since,
                scope,
                shape,
                keep,
            })
            .await
            .map(|u| Response::PapFrames {
                frames: u.to_base64(),
            }),
        Request::PapConfig { config } => {
            let lesson = config.lesson;
            helper.pap_config(config).await.map(|()| {
                if lesson {
                    Response::LessonOn
                } else {
                    Response::Done
                }
            })
        }
        Request::PapEnd => helper.pap_end().await.map(|()| Response::Done),
        Request::PapRights { rights } => helper.pap_rights(rights).await.map(|()| Response::Done),
        Request::PapSites { sites } => helper.pap_sites(sites).await.map(|()| Response::Done),
        Request::PapInvoke { invoke } => helper.pap_invoke(invoke).await.map(Response::PapInvoked),
        Request::PapFiles { query } => helper.pap_files(query).await.map(Response::PapFiles),
        Request::PapWait { cond, timeout_ms } => helper
            .pap_wait(&cond, Duration::from_millis(u64::from(timeout_ms)))
            .await
            .map(|outcome| Response::PapWaited { outcome }),
        Request::PapTeach { marks } => helper.pap_teach(marks).await.map(|()| Response::Done),
        Request::PapCanvas { node } => helper
            .pap_canvas(node)
            .await
            .map(|c| Response::Capture(c.into())),
    };
    answer.unwrap_or_else(Response::Error)
}

/// Writes `response` and its line end to `out`, which grows once: an
/// image's line is allocated at its full size up front.
pub fn write_envelope(out: &mut Vec<u8>, response: &Envelope<Response>) -> serde_json::Result<()> {
    let framing = 256;
    out.reserve(match &response.body {
        Response::Capture(c) => c.png.len().div_ceil(3) * 4 + framing,
        Response::PapFrames { frames } => {
            frames.iter().map(|f| f.len() + 3).sum::<usize>() + framing
        }
        _ => framing,
    });
    serde_json::to_writer(&mut *out, response)?;
    out.push(b'\n');
    Ok(())
}

async fn write_line(
    write: &mut (impl AsyncWriteExt + Unpin),
    response: &Envelope<Response>,
) -> bool {
    let mut out = Vec::new();
    if write_envelope(&mut out, response).is_err() {
        return false;
    }
    write.write_all(&out).await.is_ok()
}

/// Answers requests on one connection until it closes. Each line is
/// answered in order; a line that isn't a request gets an error answer.
/// A line longer than `MAX_REQUEST_BYTES` is refused and the connection closed.
pub async fn serve_connection(helper: &dyn InputHelper, stream: UnixStream) {
    serve_connection_pap(helper, stream, None).await;
}

/// As [`serve_connection`], with the frames of reads that keep on `out`
/// (fd 4) when there is one.
pub async fn serve_connection_pap(
    helper: &dyn InputHelper,
    stream: UnixStream,
    mut out: Option<PapOut>,
) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read.take(MAX_REQUEST_BYTES + 1));
    loop {
        let mut line = Vec::new();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if !line.ends_with(b"\n") && reader.get_ref().limit() == 0 {
            let refused = Envelope {
                id: 0,
                body: Response::Error(HelperError::Failed(TOO_BIG.into())),
            };
            write_line(&mut write, &refused).await;
            return;
        }
        let response = match serde_json::from_slice::<Envelope<Request>>(line.trim_ascii()) {
            Ok(req) => Envelope {
                id: req.id,
                body: match (req.body, &mut out) {
                    (
                        Request::PapRead {
                            since,
                            scope,
                            shape,
                            keep: true,
                        },
                        Some(out),
                    ) => {
                        let read = PapRead {
                            since,
                            scope,
                            shape,
                            keep: true,
                        };
                        out.answer(helper, read).await
                    }
                    (body, _) => handle(helper, body).await,
                },
            },
            Err(_) => {
                // Echo the number if the line has one, so the caller can tell.
                let id = serde_json::from_slice::<serde_json::Value>(line.trim_ascii())
                    .ok()
                    .and_then(|v| v.get("id").and_then(serde_json::Value::as_u64))
                    .unwrap_or(0);
                Envelope {
                    id,
                    body: Response::Error(HelperError::Failed(BAD_REQUEST.into())),
                }
            }
        };
        if !write_line(&mut write, &response).await {
            return;
        }
        // The next request gets its own byte budget.
        reader.get_mut().set_limit(MAX_REQUEST_BYTES + 1);
    }
}
