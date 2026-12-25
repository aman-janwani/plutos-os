//! Starter kits: data files we write (`data/kits/*.toml`), built into agentd.
//! A page can pick one and fill in the business's details; it can never add
//! to a kit, give a job more rights, or bring a kit of its own.

use pikko_ipc::JobSpec;

/// A kit, as checked when it loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kit {
    pub id: String,
    pub name: String,
    /// What the business does, for "a starter kit for …".
    pub described: String,
    /// Words that point to this kind of business, lower case.
    pub words: Vec<String>,
    pub templates: Vec<KitTemplate>,
    /// Offered from slice 2.
    pub apps: Vec<KitApp>,
    /// Offered from slice 2. Each says what it looks at and carries no grant.
    pub jobs: Vec<JobSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitTemplate {
    /// One of [`TEMPLATES`].
    pub template: String,
    /// The made file's title and name.
    pub title: String,
    /// True when the business's name, address, phone and email go in.
    #[serde(default)]
    pub fill: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitApp {
    pub name: String,
    pub describe: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct KitError(pub String);

/// The templates a kit may name (`generate::templates::named`).
pub const TEMPLATES: &[&str] = &["invoice", "letter", "timetable", "budget", "report"];

pub fn parse_kit(_toml: &str) -> Result<Kit, KitError> {
    todo!("slice 1")
}

pub fn builtin_kits() -> &'static [Kit] {
    todo!("slice 1")
}

pub fn kit_by_id(id: &str) -> Option<&'static Kit> {
    builtin_kits().iter().find(|k| k.id == id)
}

/// The kit whose words appear most in `text`, with at least `min` different
/// words; none when no kit has that many or two kits tie.
pub fn match_kit(_text: &str, _min: usize) -> Option<&'static Kit> {
    todo!("slice 1")
}
