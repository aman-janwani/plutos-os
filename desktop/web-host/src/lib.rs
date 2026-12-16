//! Hosting Pikko's web UI, shared by every process that shows it (the shell,
//! and later the lock screen and the greeter), so all of them follow the
//! same loading rules:
//!
//! - [`scheme`]: UI bundles embedded in the binary, served from
//!   `pikko://shell/<surface>/` with a strict CSP; everything else is 404.
//! - [`view`]: one WebKit context, one ephemeral network session and one web
//!   process for every view; navigation away refused, no pop-ups, no
//!   permissions, no developer tools in release builds; the bridge (one
//!   message handler with replies) and host → page events.
//! - [`layer`]: gtk4-layer-shell windows that remember their [`layer::LayerSpec`].
//! - [`slots`] and [`password`]: native widgets (the password and key fields)
//!   placed over a web view; secrets are typed into these, never into web code.
//! - [`stats`]: what was refused, for the test hooks.
//! - [`pap`]: a page's PAP tree, checked, encoded and handed to its carrier.
//! - [`pap_interim`]: the stage 2 carrier on the main loop (connects, watches
//!   the connection, and waits on a folder watch, not a timer, while the
//!   helper's socket is away).

pub mod layer;
pub mod pap;
pub mod pap_interim;
pub mod password;
pub mod scheme;
pub mod slots;
pub mod stats;
pub mod view;
