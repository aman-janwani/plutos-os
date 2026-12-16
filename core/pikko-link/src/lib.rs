//! The phone link: the one process that lets a paired phone reach agentd.
//!
//! See `docs/design/2026-12-13-phone-control-pairing-and-keys.md` and
//! `docs/design/2026-12-13-phone-control-link-protocol.md`.

pub mod agent;
pub mod allow;
pub mod approval;
pub mod control;
pub mod frame;
pub mod link;
pub mod noise;
pub mod phone;
pub mod questions;
pub mod store;
