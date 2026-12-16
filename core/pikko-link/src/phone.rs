//! A scripted phone, for the tests and the rig. It speaks the same protocol
//! a real phone does (the PWA will be written against the link protocol
//! record), so tests drive the link exactly as a phone would.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use uuid::Uuid;

use crate::frame::{self, Frame, Joined, Reassembler};
use crate::noise::{self, Channel, KeyPair};
use crate::store::{unhex, unhex16};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug)]
pub struct PhoneError(pub String);

impl std::fmt::Display for PhoneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PhoneError {}

fn err<E: std::fmt::Display>(e: E) -> PhoneError {
    PhoneError(e.to_string())
}

/// What a QR's link holds after the `#`.
#[derive(Debug, Clone)]
pub struct Qr {
    pub room: [u8; 16],
    pub computer_key: Vec<u8>,
    pub secret: [u8; 32],
    pub relay: String,
}

fn unpct(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Qr {
    pub fn parse(fragment: &str) -> Result<Qr, PhoneError> {
        let get = |k: &str| {
            fragment
                .split('&')
                .find_map(|kv| kv.strip_prefix(&format!("{k}=")))
                .map(unpct)
        };
        Ok(Qr {
            room: get("r")
                .and_then(|s| unhex16(&s))
                .ok_or_else(|| err("no room"))?,
            computer_key: get("k")
                .and_then(|s| unhex(&s))
                .ok_or_else(|| err("no key"))?,
            secret: get("s")
                .and_then(|s| unhex(&s))
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| err("no secret"))?,
            relay: get("u").ok_or_else(|| err("no relay"))?,
        })
    }
}

/// The phone's pretend hardware approval key. Made from the phone's link key,
/// so a test that connects again with the same `KeyPair` signs with the same key.
pub fn approval_signing_key(keys: &KeyPair) -> SigningKey {
    let mut b = [0u8; 32];
    for (d, s) in b.iter_mut().zip(keys.private.iter()) {
        *d = *s;
    }
    b[0] &= 0x7f; // always below the curve's order
    b[31] |= 1; // never zero
    SigningKey::from_slice(&b).expect("a scalar below the order")
}

/// The approval key as pairing sends it: base64 of the 65-byte point.
pub fn approval_key_b64(keys: &KeyPair) -> String {
    STANDARD.encode(
        approval_signing_key(keys)
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes(),
    )
}

pub struct FakePhone {
    signer: SigningKey,
    /// The phone's own room (hex), once it is known. Signed into every answer.
    room: String,
    ws: Ws,
    chan: Channel,
    n_out: u64,
    last_in: u64,
    reasm: Reassembler,
    /// Every frame this phone sent, so a test can replay one.
    pub sent_frames: Vec<Vec<u8>>,
}

async fn join(relay: &str, room: &[u8; 16]) -> Result<Ws, PhoneError> {
    let url = format!(
        "{}/r/{}",
        relay.trim_end_matches('/'),
        crate::store::hex(room)
    );
    tokio_tungstenite::connect_async(url)
        .await
        .map(|(w, _)| w)
        .map_err(err)
}

async fn next_binary(ws: &mut Ws, wait: Duration) -> Result<Vec<u8>, PhoneError> {
    loop {
        let m = tokio::time::timeout(wait, ws.next())
            .await
            .map_err(|_| err("timed out"))?
            .ok_or_else(|| err("closed"))?
            .map_err(err)?;
        match m {
            Message::Binary(b) => return Ok(b.to_vec()),
            Message::Close(_) => return Err(err("closed")),
            _ => {}
        }
    }
}

impl FakePhone {
    /// Pairing, up to the compare code. The computer now waits for Allow.
    pub async fn pair_begin(
        qr: &Qr,
        name: &str,
        keys: &KeyPair,
    ) -> Result<(FakePhone, String), PhoneError> {
        Self::pair_begin_with_secret(qr, &qr.secret, name, keys).await
    }

    /// Like [`pair_begin`](Self::pair_begin) with a chosen secret (a wrong one fails).
    pub async fn pair_begin_with_secret(
        qr: &Qr,
        secret: &[u8; 32],
        name: &str,
        keys: &KeyPair,
    ) -> Result<(FakePhone, String), PhoneError> {
        let payload =
            |k: &KeyPair| json!({"v": 2, "name": name, "approval_key": approval_key_b64(k)});
        Self::pair_with_payload(qr, secret, keys, payload).await
    }

    /// Pairing with a chosen message 3 payload (an old phone, or one with a bad key).
    pub async fn pair_begin_with_payload(
        qr: &Qr,
        keys: &KeyPair,
        payload: Value,
    ) -> Result<(FakePhone, String), PhoneError> {
        Self::pair_with_payload(qr, &qr.secret, keys, |_| payload.clone()).await
    }

    async fn pair_with_payload(
        qr: &Qr,
        secret: &[u8; 32],
        keys: &KeyPair,
        payload: impl Fn(&KeyPair) -> Value,
    ) -> Result<(FakePhone, String), PhoneError> {
        let mut ws = join(&qr.relay, &qr.room).await?;
        let mut hs = noise::pair_initiator(&keys.private, secret, &qr.room).map_err(err)?;
        let m1 = noise::write(&mut hs, &[]).map_err(err)?;
        ws.send(Message::Binary(
            frame::handshake_frame(frame::KIND_PAIR, 1, &m1).into(),
        ))
        .await
        .map_err(err)?;
        let reply = next_binary(&mut ws, Duration::from_secs(10)).await?;
        let Some(Frame::Handshake { noise: m2, .. }) = frame::parse(&reply) else {
            return Err(err("not a handshake"));
        };
        noise::read(&mut hs, m2).map_err(err)?;
        // The computer's key must be the one in the QR.
        if hs.get_remote_static() != Some(&qr.computer_key[..]) {
            return Err(err("this is not the computer in the QR"));
        }
        let m3 = noise::write(&mut hs, payload(keys).to_string().as_bytes()).map_err(err)?;
        ws.send(Message::Binary(
            frame::handshake_frame(frame::KIND_PAIR, 3, &m3).into(),
        ))
        .await
        .map_err(err)?;
        let code = noise::compare_code(hs.get_handshake_hash());
        let chan = Channel::new(hs.into_transport_mode().map_err(err)?);
        Ok((Self::new(ws, chan, keys, String::new()), code))
    }

    fn new(ws: Ws, chan: Channel, keys: &KeyPair, room: String) -> Self {
        FakePhone {
            signer: approval_signing_key(keys),
            room,
            ws,
            chan,
            n_out: 0,
            last_in: 0,
            reasm: Reassembler::default(),
            sent_frames: Vec::new(),
        }
    }

    /// An ordinary connection to the phone's own room.
    pub async fn connect(
        relay: &str,
        room: &[u8; 16],
        computer_key: &[u8],
        keys: &KeyPair,
    ) -> Result<FakePhone, PhoneError> {
        let mut ws = join(relay, room).await?;
        let mut hs = noise::ik_initiator(&keys.private, computer_key, room).map_err(err)?;
        let m1 = noise::write(&mut hs, &[]).map_err(err)?;
        ws.send(Message::Binary(
            frame::handshake_frame(frame::KIND_IK, 1, &m1).into(),
        ))
        .await
        .map_err(err)?;
        let reply = next_binary(&mut ws, Duration::from_secs(5)).await?;
        let Some(Frame::Handshake { noise: m2, .. }) = frame::parse(&reply) else {
            return Err(err("not a handshake"));
        };
        noise::read(&mut hs, m2).map_err(err)?;
        Ok(Self::new(
            ws,
            Channel::new(hs.into_transport_mode().map_err(err)?),
            keys,
            crate::store::hex(room),
        ))
    }

    /// The next whole message from the computer.
    pub async fn recv(&mut self, wait: Duration) -> Result<Value, PhoneError> {
        loop {
            let bytes = next_binary(&mut self.ws, wait).await?;
            let Some(Frame::Transport(c)) = frame::parse(&bytes) else {
                continue;
            };
            let plain = self.chan.open(c).map_err(err)?;
            match self.reasm.push(&plain) {
                Joined::More => continue,
                Joined::Bad => return Err(err("bad piece")),
                Joined::Whole(w) => {
                    let v: Value = serde_json::from_slice(&w).map_err(err)?;
                    let n = v["n"].as_u64().unwrap_or(0);
                    if n <= self.last_in {
                        return Err(err("the computer's counter went backwards"));
                    }
                    self.last_in = n;
                    return Ok(v);
                }
            }
        }
    }

    /// Sends a message, numbering it.
    pub async fn send(&mut self, mut v: Value) -> Result<(), PhoneError> {
        self.n_out += 1;
        v["n"] = json!(self.n_out);
        self.send_numbered(v).await
    }

    /// Sends a message with the number it already holds (to try a repeat).
    pub async fn send_numbered(&mut self, v: Value) -> Result<(), PhoneError> {
        let bytes = serde_json::to_vec(&v).map_err(err)?;
        for piece in frame::split(&bytes) {
            let f = frame::transport_frame(&self.chan.seal(&piece).map_err(err)?);
            self.sent_frames.push(f.clone());
            self.ws.send(Message::Binary(f.into())).await.map_err(err)?;
        }
        Ok(())
    }

    /// Sends bytes exactly as given (a replayed frame).
    pub async fn send_raw(&mut self, frame: Vec<u8>) -> Result<(), PhoneError> {
        self.ws
            .send(Message::Binary(frame.into()))
            .await
            .map_err(err)
    }

    /// Sends `req` as request `id` and returns the first message that answers it.
    /// Events that arrive meanwhile are returned in the second part.
    pub async fn request(
        &mut self,
        id: u64,
        req: Value,
    ) -> Result<(Value, Vec<Value>), PhoneError> {
        self.send(json!({"id": id, "req": req})).await?;
        let mut events = Vec::new();
        loop {
            let m = self.recv(Duration::from_secs(60)).await?;
            if m["id"].as_u64() == Some(id) {
                return Ok((m, events));
            }
            events.push(m);
        }
    }

    /// The signature this phone's approval key makes over an answer.
    pub fn sign_answer(&self, room: &str, id: &str, yes: bool) -> String {
        let msg = match Uuid::parse_str(id) {
            Ok(u) => crate::approval::message(room, u, yes),
            Err(_) => format!("not-a-question:{id}"),
        };
        let sig: Signature = self.signer.sign(msg.as_bytes());
        STANDARD.encode(sig.to_der().as_bytes())
    }

    /// Approves or declines question `qid` as request `id`, signed.
    pub async fn answer(
        &mut self,
        id: u64,
        qid: &str,
        yes: bool,
    ) -> Result<(Value, Vec<Value>), PhoneError> {
        let sig = self.sign_answer(&self.room.clone(), qid, yes);
        let kind = if yes { "approve" } else { "decline" };
        self.request(id, json!({"type": kind, "id": qid, "sig": sig}))
            .await
    }

    /// Reads messages until one satisfies `want`.
    pub async fn wait_for(
        &mut self,
        wait: Duration,
        want: impl Fn(&Value) -> bool,
    ) -> Result<Value, PhoneError> {
        let end = tokio::time::Instant::now() + wait;
        loop {
            let left = end.saturating_duration_since(tokio::time::Instant::now());
            let m = self.recv(left).await?;
            if want(&m) {
                return Ok(m);
            }
        }
    }
}
