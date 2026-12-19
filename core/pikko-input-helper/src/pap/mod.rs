//! The Plutos Agent Protocol (PAP) in the helper: what it reads, as PAP
//! nodes. Stage 1 has one source, the AT-SPI bridge (`bridge`); node ids
//! come from `ids`. `desktop` merges every window into one desktop tree and
//! keeps the trees it sent; `serve` answers `PapRead` with frames.
//! `sources` are the trees apps send of themselves: `consumer` takes each
//! from its ring, through the compositor (Task 22; `scene` is one ring's
//! stream, `pace` what it may take); `invoke` has them do named actions
//! (Task 17); `wait` waits for a condition on them (Task 28); `teach`
//! places teaching marks on their nodes, frame by frame (Task 32);
//! `bridge_act` does them on nodes the bridge read, through the apps' own
//! accessibility actions (Task 41).

pub mod bridge;
pub mod bridge_act;
#[cfg(target_os = "linux")]
pub mod consumer;
pub mod desktop;
pub mod ids;
pub mod invoke;
pub mod pace;
pub mod scene;
pub mod serve;
pub mod sources;
pub mod teach;
pub mod wait;
