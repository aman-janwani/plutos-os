//! Open in Firefox (Task 45j): what is handed to Firefox, and which sites
//! are known to need it. Stub for the failing run.

use serde::Deserialize;

use crate::Origin;

pub struct Handoff {
    pub program: &'static str,
    pub args: Vec<String>,
}

pub fn handoff(_url: &str, _private: bool) -> Option<Handoff> {
    None
}

pub fn firefox_alone(_private: bool) -> Handoff {
    Handoff { program: "", args: Vec::new() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    Drm,
    Calls,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KnownSite {
    pub host: String,
    pub needs: Needs,
}

pub fn known_sites() -> &'static [KnownSite] {
    &[]
}

pub fn known_site(_origin: &Origin) -> Option<Needs> {
    None
}
