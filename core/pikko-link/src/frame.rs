//! Framing: what one relay message holds, and how a long message is split.
//!
//! Handshake frame: `[0x01][kind][step][noise message]`.
//! Transport frame: `[0x02][noise ciphertext]`; its plaintext is
//! `[flag][bytes]`, flag 0 = last piece, 1 = more follow.

/// Frame types.
pub const HANDSHAKE: u8 = 0x01;
pub const TRANSPORT: u8 = 0x02;

/// Handshake kinds: pairing (`XXpsk3`) and an ordinary connection (`IK`).
pub const KIND_PAIR: u8 = 0x00;
pub const KIND_IK: u8 = 0x01;

/// A Noise message is at most 65,535 bytes; the cipher adds 16, the flag 1.
pub const PIECE: usize = 60_000;
/// The largest whole application message.
pub const MAX_MESSAGE: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame<'a> {
    Handshake { kind: u8, step: u8, noise: &'a [u8] },
    Transport(&'a [u8]),
}

/// Reads one relay message. `None` for anything that is not a frame.
pub fn parse(bytes: &[u8]) -> Option<Frame<'_>> {
    match *bytes.first()? {
        HANDSHAKE if bytes.len() >= 3 => Some(Frame::Handshake {
            kind: bytes[1],
            step: bytes[2],
            noise: &bytes[3..],
        }),
        TRANSPORT if bytes.len() >= 2 => Some(Frame::Transport(&bytes[1..])),
        _ => None,
    }
}

pub fn handshake_frame(kind: u8, step: u8, noise: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(noise.len() + 3);
    v.extend([HANDSHAKE, kind, step]);
    v.extend(noise);
    v
}

pub fn transport_frame(cipher: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(cipher.len() + 1);
    v.push(TRANSPORT);
    v.extend(cipher);
    v
}

/// Splits a message into plaintext pieces, each `[flag][bytes]`.
pub fn split(message: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunks = message.chunks(PIECE).peekable();
    if chunks.peek().is_none() {
        return vec![vec![0]];
    }
    while let Some(c) = chunks.next() {
        let mut p = Vec::with_capacity(c.len() + 1);
        p.push(u8::from(chunks.peek().is_some()));
        p.extend(c);
        out.push(p);
    }
    out
}

/// Joins pieces back into whole messages.
#[derive(Default)]
pub struct Reassembler {
    buf: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Joined {
    /// More pieces are needed.
    More,
    Whole(Vec<u8>),
    /// A bad flag or a message over [`MAX_MESSAGE`]: close the connection.
    Bad,
}

impl Reassembler {
    pub fn push(&mut self, piece: &[u8]) -> Joined {
        let Some((&flag, rest)) = piece.split_first() else {
            return Joined::Bad;
        };
        if flag > 1 || self.buf.len() + rest.len() > MAX_MESSAGE {
            self.buf.clear();
            return Joined::Bad;
        }
        self.buf.extend(rest);
        if flag == 1 {
            Joined::More
        } else {
            Joined::Whole(std::mem::take(&mut self.buf))
        }
    }
}
