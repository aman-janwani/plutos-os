//! The Pikko backend of the input helper: Wayland to `pikko-labwc`, AT-SPI
//! and the shell. `screens`, `capture` (Task 18) and `elements`, `element_at`
//! and `focused` (Task 19) are wired; the shell client and the pause
//! latch (`shellbus`, `activity`, Task 22) are wired; the input actions (Task 29) run
//! through `input` and `keymap`, and `perform` (Task 30) decides every action.
//! Every screen copy is taken with the shell's teaching marks hidden (`teach`,
//! PAP Task 31).

pub mod activity;
pub mod breakflag;
pub mod config;
pub mod elements;
pub mod input;
pub mod keymap;
pub mod perform;
pub mod shellbus;
pub mod teach;
#[cfg(target_os = "linux")]
pub mod xkb;

#[cfg(target_os = "linux")]
mod capture;
#[cfg(target_os = "linux")]
mod helper;
#[cfg(target_os = "linux")]
mod outputs;
#[cfg(target_os = "linux")]
mod wl;
#[cfg(target_os = "linux")]
pub use helper::PikkoHelper;

pub mod a11y_switch;
pub mod atspi;
pub mod atspi_roles;
pub mod frames;
pub mod layout;
pub mod read_plan;
#[cfg(target_os = "linux")]
pub mod selftest;
pub mod tiles;
#[cfg(target_os = "linux")]
pub mod toplevels;
pub mod windows;
