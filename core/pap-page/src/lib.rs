//! PAP (the Plutos Agent Protocol) for pages: the contract between a page's
//! provider and its host, and the encoder that turns one page's frames into
//! PAP protobuf.
//!
//! Two kinds of host share it: the built-in apps' (`pikko-app-bridge` checks
//! the frames, `pikko-web-host` encodes them) and, later, the browser
//! add-on's. Both check a page's frames with the same types and limits
//! ([`decode_frame`], [`check_frame`]) and encode them the same way
//! ([`encode`]), so a page is held to one set of rules wherever it runs.
//!
//! A page never names its own site, and never sets the hidden bit: the
//! contract has no site field (unknown fields are refused), and the encoder
//! clears the hidden bit, which is the helper's alone.
//!
//! [`browser`] holds the messages of the browser add-on's way to the
//! helper (Task 44c).

pub mod browser;
pub mod encode;
mod types;

use serde_json::Value;

pub use encode::{
    DiffParts, FIRST_APP_VERB, MAX_PAGE_VERB, OnePage, Secrecy, Space, action_pb, cut_diff,
    diff_parts, drop_secrets, held_cost, intern, node_pb, status,
};
pub use types::{
    MAX_PAGE_ID, MAX_PAP_DOCUMENTS, MAX_PAP_MESSAGE_BYTES, MAX_PAP_REQUEST_ID,
    MAX_PAP_RESULT_MESSAGE_BYTES, PapActivatedFrame, PapDiffFrame, PapHostEvent, PapInvokeStatus,
    PapPageFrame, PapPageInvoke, PapPageNode, PapPageResult, PapParam, PapParamKind, PapRect,
    PapRelationJson, PapRelationKind, PapRisk, PapRole, PapSettleFrame, PapSnapshotFrame,
    PapTextDeltaFrame, PapTextInfoJson, PapUndoKind, PapValueJson, ParamSpecView,
    VerbDescriptorView, check_frame, check_result, pap_invoke_event, pap_observed_event,
    pap_resync_event,
};

/// Why a page's frame or invoke result was refused (the text is for logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageError(pub String);

impl std::fmt::Display for PageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PageError {}

/// A page frame sent as JSON, held to its canonical shape (unknown fields
/// refused, a whole number allowed in a float field) and PAP's limits. The
/// host caps the message's size before parsing.
pub fn decode_frame(sent: &Value) -> Result<PapPageFrame, PageError> {
    let bad = |e: serde_json::Error| PageError(e.to_string());
    let frame: PapPageFrame = serde_json::from_value(sent.clone()).map_err(bad)?;
    let canonical = serde_json::to_value(&frame).map_err(bad)?;
    if !same_shape(&canonical, sent) {
        return Err(PageError("not the canonical form".into()));
    }
    check_frame(&frame)?;
    Ok(frame)
}

/// Whether a message as sent is the canonical form of what it decoded to:
/// written back out it must equal the message as parsed, except that a key
/// whose value is `null` may be left out (JSON.stringify drops `undefined`).
pub fn same_shape(canonical: &Value, sent: &Value) -> bool {
    match (canonical, sent) {
        (Value::Object(c), Value::Object(s)) => {
            s.keys().all(|k| c.contains_key(k))
                && c.iter().all(|(k, cv)| match s.get(k) {
                    Some(sv) => same_shape(cv, sv),
                    None => cv.is_null(),
                })
        }
        (Value::Array(c), Value::Array(s)) => {
            c.len() == s.len() && c.iter().zip(s).all(|(cv, sv)| same_shape(cv, sv))
        }
        // A float field (PAP's values) written back is `2.0` where the page
        // sent `2`: the same number. An integer field never reads a float, so
        // this lets nothing else through.
        (Value::Number(c), Value::Number(s)) if c.is_f64() || s.is_f64() => {
            c.as_f64() == s.as_f64()
        }
        _ => canonical == sent,
    }
}
