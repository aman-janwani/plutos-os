//! Frames: a header plus one body message.

use prost::Message;

use crate::MAX_PART_NODES;
use crate::header::{FrameError, HEADER_LEN, Header, SCHEMA_VERSION};
use crate::pb;

/// The frame kinds and their header numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum FrameKind {
    /// Not sent: `plutos_agent_v1`'s `hello` request is the exchange. The
    /// number stays taken.
    Hello = 1,
    Snapshot = 2,
    Diff = 3,
    TextDelta = 4,
    Settle = 5,
    InvokeResult = 6,
    Activated = 7,
}

impl FrameKind {
    pub fn from_u16(n: u16) -> Option<FrameKind> {
        Some(match n {
            1 => FrameKind::Hello,
            2 => FrameKind::Snapshot,
            3 => FrameKind::Diff,
            4 => FrameKind::TextDelta,
            5 => FrameKind::Settle,
            6 => FrameKind::InvokeResult,
            7 => FrameKind::Activated,
            _ => return None,
        })
    }
}

/// A frame's decoded body.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Hello(pb::Hello),
    Snapshot(pb::Snapshot),
    Diff(pb::Diff),
    TextDelta(pb::TextDelta),
    Settle(pb::Settle),
    InvokeResult(pb::InvokeResult),
    Activated(pb::Activated),
    /// A kind this reader doesn't know (from a newer producer): skipped, not
    /// an error. Holds the header's kind number; the body is not kept.
    Unknown(u16),
}

impl Body {
    /// The header kind number of this body.
    pub fn kind(&self) -> u16 {
        match self {
            Body::Hello(_) => FrameKind::Hello as u16,
            Body::Snapshot(_) => FrameKind::Snapshot as u16,
            Body::Diff(_) => FrameKind::Diff as u16,
            Body::TextDelta(_) => FrameKind::TextDelta as u16,
            Body::Settle(_) => FrameKind::Settle as u16,
            Body::InvokeResult(_) => FrameKind::InvokeResult as u16,
            Body::Activated(_) => FrameKind::Activated as u16,
            Body::Unknown(k) => *k,
        }
    }

    pub(crate) fn encoded_len(&self) -> usize {
        match self {
            Body::Hello(m) => m.encoded_len(),
            Body::Snapshot(m) => m.encoded_len(),
            Body::Diff(m) => m.encoded_len(),
            Body::TextDelta(m) => m.encoded_len(),
            Body::Settle(m) => m.encoded_len(),
            Body::InvokeResult(m) => m.encoded_len(),
            Body::Activated(m) => m.encoded_len(),
            Body::Unknown(_) => 0,
        }
    }
}

/// A decoded frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub header: Header,
    pub body: Body,
}

/// The body's Protocol Buffers bytes (no header). `Unknown` has none.
pub fn encode_body(body: &Body) -> Vec<u8> {
    match body {
        Body::Hello(m) => m.encode_to_vec(),
        Body::Snapshot(m) => m.encode_to_vec(),
        Body::Diff(m) => m.encode_to_vec(),
        Body::TextDelta(m) => m.encode_to_vec(),
        Body::Settle(m) => m.encode_to_vec(),
        Body::InvokeResult(m) => m.encode_to_vec(),
        Body::Activated(m) => m.encode_to_vec(),
        Body::Unknown(_) => Vec::new(),
    }
}

/// Header plus body. Panics only if the body is over 4 GiB, which no
/// producer in Plutos can build (parts are at most 64 KiB).
pub fn encode_frame(seq: u64, base_seq: u64, body: &Body) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + body.encoded_len());
    let header = Header {
        version: SCHEMA_VERSION,
        kind: body.kind(),
        seq,
        base_seq,
        body_len: u32::try_from(body.encoded_len()).expect("PAP frame body over 4 GiB"),
    };
    out.extend_from_slice(&header.encode());
    out.extend_from_slice(&encode_body(body));
    out
}

/// Encodes a part sequence (from [`crate::split_snapshot`]) at seqs
/// `first_seq`, `first_seq + 1`, …: the first frame has base_seq 0 and each
/// later frame base_seq = the previous frame's seq.
pub fn encode_parts(first_seq: u64, parts: &[Body]) -> Vec<Vec<u8>> {
    let mut base = 0;
    let mut seq = first_seq;
    parts
        .iter()
        .map(|p| {
            let f = encode_frame(seq, base, p);
            base = seq;
            seq = seq.wrapping_add(1);
            f
        })
        .collect()
}

/// Decodes the frame at the start of `bytes`. Bytes after the frame
/// (`HEADER_LEN + header.body_len`) are not looked at, so a stream reader can
/// advance by that much.
///
/// `max_body` is the reader's limit on the body length, checked before the
/// body is read. A `Snapshot` or `Diff` with more than [`MAX_PART_NODES`]
/// nodes is refused, counted before the body is decoded.
///
/// Memory: a decoded node takes a few hundred bytes while an empty one takes
/// two on the wire, so the node cap is what bounds a snapshot or diff. Every
/// other repeated element costs at least one or two body bytes and decodes
/// to a small struct, so the rest is bounded by `max_body` times a small
/// constant.
pub fn decode_frame(bytes: &[u8], max_body: usize) -> Result<Frame, FrameError> {
    let header = Header::decode(bytes)?;
    let len = header.body_len as usize;
    if len > max_body {
        return Err(FrameError::TooBig(header.body_len));
    }
    let Some(raw) = bytes[HEADER_LEN..].get(..len) else {
        return Err(FrameError::Truncated);
    };
    let bad = |e: prost::DecodeError| FrameError::Body(e.to_string());
    // Snapshot.nodes is field 2 and Diff.upserts field 1; count them before
    // decoding.
    let nodes_field = match FrameKind::from_u16(header.kind) {
        Some(FrameKind::Snapshot) => Some(2),
        Some(FrameKind::Diff) => Some(1),
        _ => None,
    };
    if let Some(field) = nodes_field
        && count_field(raw, field, MAX_PART_NODES)? > MAX_PART_NODES
    {
        return Err(FrameError::Body(format!(
            "more than {MAX_PART_NODES} nodes in one frame"
        )));
    }
    let body = match FrameKind::from_u16(header.kind) {
        Some(FrameKind::Hello) => Body::Hello(pb::Hello::decode(raw).map_err(bad)?),
        Some(FrameKind::Snapshot) => Body::Snapshot(pb::Snapshot::decode(raw).map_err(bad)?),
        Some(FrameKind::Diff) => Body::Diff(pb::Diff::decode(raw).map_err(bad)?),
        Some(FrameKind::TextDelta) => Body::TextDelta(pb::TextDelta::decode(raw).map_err(bad)?),
        Some(FrameKind::Settle) => Body::Settle(pb::Settle::decode(raw).map_err(bad)?),
        Some(FrameKind::InvokeResult) => {
            Body::InvokeResult(pb::InvokeResult::decode(raw).map_err(bad)?)
        }
        Some(FrameKind::Activated) => Body::Activated(pb::Activated::decode(raw).map_err(bad)?),
        None => Body::Unknown(header.kind),
    };
    Ok(Frame { header, body })
}

/// Counts the top-level length-delimited fields numbered `field` in a
/// Protocol Buffers message without decoding it, stopping once the count is
/// over `stop_after`. Malformed input is a body error.
fn count_field(mut buf: &[u8], field: u64, stop_after: usize) -> Result<usize, FrameError> {
    use prost::encoding::decode_varint;
    let bad = |e: prost::DecodeError| FrameError::Body(e.to_string());
    let cut = || FrameError::Body("field runs past the body".into());
    let mut n = 0;
    while !buf.is_empty() {
        let key = decode_varint(&mut buf).map_err(bad)?;
        let skip = match key & 7 {
            0 => {
                decode_varint(&mut buf).map_err(bad)?;
                0
            }
            1 => 8,
            2 => {
                let len = decode_varint(&mut buf).map_err(bad)?;
                if key >> 3 == field {
                    n += 1;
                    if n > stop_after {
                        return Ok(n);
                    }
                }
                usize::try_from(len).map_err(|_| cut())?
            }
            5 => 4,
            w => return Err(FrameError::Body(format!("unsupported wire type {w}"))),
        };
        buf = buf.get(skip..).ok_or_else(cut)?;
    }
    Ok(n)
}
