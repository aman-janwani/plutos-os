//! Plutos Browser (stub for the failing run).
pub mod doctor;
pub mod env;

mod assets {
    #![allow(dead_code)]
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

use doctor::SandboxReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageGate {
    Allow,
    Refuse,
}

impl From<&SandboxReport> for PageGate {
    fn from(_: &SandboxReport) -> PageGate {
        PageGate::Allow
    }
}
