//! The business's name, address, phone and email, each with the page it was
//! found on, by fixed rules (no model): structured data, the title, `tel:`
//! and `mailto:` links, `<address>`. Values are short single lines.

use serde::{Deserialize, Serialize};

use super::site::Page;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    pub value: String,
    /// The page's label ("the front page", "Contact").
    pub from: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Details {
    #[serde(default)]
    pub name: Option<Found>,
    #[serde(default)]
    pub address: Option<Found>,
    #[serde(default)]
    pub phone: Option<Found>,
    #[serde(default)]
    pub email: Option<Found>,
}

pub fn find_details(_pages: &[Page]) -> Details {
    todo!("slice 1")
}
