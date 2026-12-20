//! The helper's `pikko` modules the integration tests need, included from
//! `src/` (the helper is a binary crate, so they can't be imported).
#![allow(dead_code, unused_imports)]

#[path = "../../src/pikko/a11y_switch.rs"]
pub mod a11y_switch;
#[path = "../../src/pikko/atspi/mod.rs"]
pub mod atspi;
#[path = "../../src/pikko/atspi_roles.rs"]
pub mod atspi_roles;
#[path = "../../src/pikko/config.rs"]
pub mod config;
#[path = "../../src/pikko/frames.rs"]
pub mod frames;
#[path = "../../src/pikko/layout.rs"]
pub mod layout;
#[path = "../../src/pikko/read_plan.rs"]
pub mod read_plan;
#[path = "../../src/pikko/tiles.rs"]
pub mod tiles;
#[path = "../../src/pikko/windows.rs"]
pub mod windows;
