//! The Plutos Agent Protocol (PAP) in the helper: what it reads, as PAP
//! nodes. Stage 1 has one source, the AT-SPI bridge (`bridge`); node ids
//! come from `ids`. `desktop` merges every window into one desktop tree and
//! keeps the trees it sent; `serve` answers `PapRead` with frames.
//! `interim` takes Plutos's own apps' and shell's trees on a socket (stage
//! 2 only); `consumer` takes any app's from its ring, through the compositor
//! (Task 22; `scene` is one ring's stream, `pace`
//! what it may take); `invoke` has them do named
//! actions (Task 17).

pub mod bridge;
#[cfg(target_os = "linux")]
pub mod consumer;
pub mod desktop;
pub mod ids;
pub mod interim;
pub mod invoke;
pub mod pace;
pub mod scene;
pub mod serve;
