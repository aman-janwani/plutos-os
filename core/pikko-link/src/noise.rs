//! The Noise handshakes, all through `snow` (no primitive is written here).
//!
//! Pairing: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`, the QR secret as the
//! pre-shared key. Every later connection: `Noise_IK_25519_ChaChaPoly_BLAKE2s`.
//! The phone is always the initiator. The prologue is `pikko-link/1` and the
//! room id, so a handshake for one room cannot be replayed into another.

use snow::{Builder, HandshakeState};

pub const PAIR_PARAMS: &str = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s";
pub const IK_PARAMS: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
/// The link protocol's number, carried in the handshake payloads.
pub const PROTOCOL: u32 = 1;
/// Longest Noise message.
pub const NOISE_MAX: usize = 65_535;

#[derive(Debug)]
pub struct NoiseError(pub String);

impl std::fmt::Display for NoiseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoiseError {}

impl From<snow::Error> for NoiseError {
    fn from(e: snow::Error) -> Self {
        NoiseError(e.to_string())
    }
}

/// An X25519 key pair.
#[derive(Clone)]
pub struct KeyPair {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyPair([hidden])")
    }
}

pub fn generate() -> Result<KeyPair, NoiseError> {
    let kp = Builder::new(IK_PARAMS.parse()?).generate_keypair()?;
    Ok(KeyPair {
        private: kp.private,
        public: kp.public,
    })
}

pub fn prologue(room: &[u8; 16]) -> Vec<u8> {
    let mut p = b"pikko-link/1".to_vec();
    p.extend(room);
    p
}

/// The computer's side of a pairing handshake.
pub fn pair_responder(
    private: &[u8],
    secret: &[u8; 32],
    room: &[u8; 16],
) -> Result<HandshakeState, NoiseError> {
    Ok(Builder::new(PAIR_PARAMS.parse()?)
        .local_private_key(private)?
        .psk(3, secret)?
        .prologue(&prologue(room))?
        .build_responder()?)
}

/// The phone's side of a pairing handshake.
pub fn pair_initiator(
    private: &[u8],
    secret: &[u8; 32],
    room: &[u8; 16],
) -> Result<HandshakeState, NoiseError> {
    Ok(Builder::new(PAIR_PARAMS.parse()?)
        .local_private_key(private)?
        .psk(3, secret)?
        .prologue(&prologue(room))?
        .build_initiator()?)
}

/// The computer's side of an ordinary connection.
pub fn ik_responder(private: &[u8], room: &[u8; 16]) -> Result<HandshakeState, NoiseError> {
    Ok(Builder::new(IK_PARAMS.parse()?)
        .local_private_key(private)?
        .prologue(&prologue(room))?
        .build_responder()?)
}

/// The phone's side of an ordinary connection.
pub fn ik_initiator(
    private: &[u8],
    computer_public: &[u8],
    room: &[u8; 16],
) -> Result<HandshakeState, NoiseError> {
    Ok(Builder::new(IK_PARAMS.parse()?)
        .local_private_key(private)?
        .remote_public_key(computer_public)?
        .prologue(&prologue(room))?
        .build_initiator()?)
}

/// Writes one handshake message.
pub fn write(hs: &mut HandshakeState, payload: &[u8]) -> Result<Vec<u8>, NoiseError> {
    let mut buf = vec![0u8; NOISE_MAX];
    let n = hs.write_message(payload, &mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

/// Reads one handshake message; returns its payload.
pub fn read(hs: &mut HandshakeState, msg: &[u8]) -> Result<Vec<u8>, NoiseError> {
    let mut buf = vec![0u8; NOISE_MAX];
    let n = hs.read_message(msg, &mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

/// The 4-digit code both screens show once a pairing handshake is done: the
/// first four bytes of the handshake hash, as a number, modulo 10,000.
pub fn compare_code(handshake_hash: &[u8]) -> String {
    let mut b = [0u8; 4];
    for (i, v) in handshake_hash.iter().take(4).enumerate() {
        b[i] = *v;
    }
    format!("{:04}", u32::from_be_bytes(b) % 10_000)
}

/// An encrypted channel, one direction at a time in order.
pub struct Channel {
    t: snow::TransportState,
}

impl Channel {
    pub fn new(t: snow::TransportState) -> Self {
        Channel { t }
    }

    pub fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>, NoiseError> {
        let mut buf = vec![0u8; plain.len() + 16];
        let n = self.t.write_message(plain, &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }

    /// Fails on a message that was changed, replayed, dropped before it or
    /// reordered: the cipher's counter is part of the key stream.
    pub fn open(&mut self, cipher: &[u8]) -> Result<Vec<u8>, NoiseError> {
        let mut buf = vec![0u8; cipher.len()];
        let n = self.t.read_message(cipher, &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }
}
