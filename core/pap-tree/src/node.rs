//! The mirror's node and action types: `pb` messages with their string refs
//! resolved and their enums read.

use bitflags::bitflags;
use pap_schema::{pb, states};

pub use pb::{ParamSpec, RelationKind, Role, TextInfo};

bitflags! {
    /// `Node.states`, bits 0-13 in the spec's order. Bits 14-31 are dropped.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct States: u32 {
        const ENABLED = states::ENABLED;
        const FOCUSED = states::FOCUSED;
        const SELECTED = states::SELECTED;
        const CHECKED = states::CHECKED;
        const EXPANDED = states::EXPANDED;
        const BUSY = states::BUSY;
        const OFFSCREEN = states::OFFSCREEN;
        const SECURE = states::SECURE;
        const REQUIRED = states::REQUIRED;
        const INVALID = states::INVALID;
        /// Set by the helper only, on a window it hides whole (F9), or a
        /// web document it closes (Task 44a).
        const HIDDEN = states::HIDDEN;
        /// Set by the provider: the agent may read the node and everything
        /// under it, and act on none of it (scrolling aside).
        const SEE_ONLY = states::SEE_ONLY;
        /// Set by the helper only, on a window whose own app id isn't the
        /// one its unit names (Task 24).
        const UNPROVEN = states::UNPROVEN;
        /// Set by a web page's provider: the node's name for the agent is
        /// not what the screen shows for it.
        const NAME_DIFFERS = states::NAME_DIFFERS;
    }
}

/// A node's value: text or a number.
#[derive(Debug, Clone)]
pub enum NodeValue {
    Text(String),
    Number(f64),
}

impl PartialEq for NodeValue {
    /// Numbers compare by bits, so a NaN equals itself and a diff doesn't
    /// resend it every time.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (NodeValue::Text(a), NodeValue::Text(b)) => a == b,
            (NodeValue::Number(a), NodeValue::Number(b)) => a.to_bits() == b.to_bits(),
            _ => false,
        }
    }
}

/// A rectangle in pixels. `w` and `h` are never negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// One relation from a node to other nodes. Relations of a kind this reader
/// doesn't know are dropped on apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    pub kind: RelationKind,
    pub targets: Vec<u64>,
}

/// One element of a surface's tree, as the mirror holds it.
///
/// In a mirror every node is normalized: a secure node has no value and no
/// text info, and an all-zero `bounds`, an all-default `text`, a `row_count`
/// of 0 and an empty `key`, `role_raw` or `site` are `None`. That is what lets a
/// [`crate::diff`] clear a field.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Node {
    pub id: u64,
    pub key: Option<String>,
    pub role: Role,
    pub role_raw: Option<String>,
    pub name: String,
    pub description: String,
    pub value: Option<NodeValue>,
    pub states: States,
    pub bounds: Option<RectI>,
    pub children: Vec<u64>,
    pub actions: Vec<u32>,
    pub relations: Vec<Relation>,
    pub text: Option<TextInfo>,
    pub row_count: Option<u32>,
    /// A browser's top-level document: the site the browser reports for
    /// it, as [`crate::Site`] writes it. Set by the helper only.
    pub site: Option<String>,
}

/// What a node costs the mirror's byte budget besides its strings and lists:
/// about the size of the struct and its map entry.
pub(crate) const NODE_OVERHEAD: usize = 320;

impl Node {
    /// A node with only its id and role set.
    pub fn new(id: u64, role: Role) -> Node {
        Node {
            id,
            role,
            ..Node::default()
        }
    }

    /// True for a node whose value must never be read: the `SECURE` bit, or
    /// a password input even if the provider forgot the bit.
    pub fn is_secure(&self) -> bool {
        self.states.contains(States::SECURE) || self.role == Role::PasswordInput
    }

    /// The text value, if the value is text.
    pub fn value_text(&self) -> Option<&str> {
        match &self.value {
            Some(NodeValue::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// Puts the node in the form every mirror holds (see [`Node`]).
    pub(crate) fn normalize(&mut self) {
        if self.is_secure() {
            self.value = None;
            self.text = None;
        }
        // A card number is never kept, whatever holds it (Task 44f).
        if let Some(NodeValue::Text(t)) = &mut self.value {
            let hidden = match crate::hide_card_numbers(t) {
                std::borrow::Cow::Owned(h) => Some(h),
                std::borrow::Cow::Borrowed(_) => None,
            };
            if let Some(h) = hidden {
                *t = h;
            }
        }
        if self.bounds == Some(RectI::default()) {
            self.bounds = None;
        }
        if self
            .text
            .as_ref()
            .is_some_and(|t| *t == TextInfo::default())
        {
            self.text = None;
        }
        if self.row_count == Some(0) {
            self.row_count = None;
        }
        if self.key.as_deref() == Some("") {
            self.key = None;
        }
        if self.role_raw.as_deref() == Some("") {
            self.role_raw = None;
        }
        if self.site.as_deref() == Some("") {
            self.site = None;
        }
    }

    /// What the node costs the mirror's byte budget.
    pub(crate) fn cost(&self) -> usize {
        NODE_OVERHEAD
            + opt_str_cost(&self.key)
            + opt_str_cost(&self.role_raw)
            + opt_str_cost(&self.site)
            + self.name.len()
            + self.description.len()
            + value_cost(&self.value)
            + ids_cost(&self.children)
            + u32s_cost(&self.actions)
            + relations_cost(&self.relations)
            + text_cost(&self.text)
    }
}

pub(crate) fn opt_str_cost(s: &Option<String>) -> usize {
    s.as_ref().map_or(0, String::len)
}

pub(crate) fn value_cost(v: &Option<NodeValue>) -> usize {
    match v {
        Some(NodeValue::Text(t)) => t.len(),
        _ => 0,
    }
}

pub(crate) fn ids_cost(v: &[u64]) -> usize {
    v.len() * 8
}

pub(crate) fn u32s_cost(v: &[u32]) -> usize {
    v.len() * 4
}

pub(crate) fn relations_cost(v: &[Relation]) -> usize {
    v.iter().map(|r| 32 + ids_cost(&r.targets)).sum()
}

pub(crate) fn text_cost(t: &Option<TextInfo>) -> usize {
    t.as_ref().map_or(0, |t| u32s_cost(&t.line_starts))
}

/// What the app says an action does. Ordered: the tier uses the higher of
/// this and Plutos's own judgment. In JSON: `"read"` … `"spend"`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Read,
    Change,
    Send,
    Delete,
    Spend,
}

impl Risk {
    /// Unspecified, or a value from a newer schema, reads as `Read`: the
    /// action is then judged by Plutos's own rules alone, since a low risk
    /// never lowers the tier.
    pub fn from_pb(v: i32) -> Risk {
        match pb::Risk::try_from(v) {
            Ok(pb::Risk::Change) => Risk::Change,
            Ok(pb::Risk::Send) => Risk::Send,
            Ok(pb::Risk::Delete) => Risk::Delete,
            Ok(pb::Risk::Spend) => Risk::Spend,
            _ => Risk::Read,
        }
    }

    pub fn to_pb(self) -> pb::Risk {
        match self {
            Risk::Read => pb::Risk::Read,
            Risk::Change => pb::Risk::Change,
            Risk::Send => pb::Risk::Send,
            Risk::Delete => pb::Risk::Delete,
            Risk::Spend => pb::Risk::Spend,
        }
    }
}

/// How an action is undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UndoKind {
    App,
    Files,
    None,
}

impl UndoKind {
    /// Unspecified, or a value from a newer schema, reads as `None`.
    pub fn from_pb(v: i32) -> UndoKind {
        match pb::UndoKind::try_from(v) {
            Ok(pb::UndoKind::App) => UndoKind::App,
            Ok(pb::UndoKind::Files) => UndoKind::Files,
            _ => UndoKind::None,
        }
    }

    pub fn to_pb(self) -> pb::UndoKind {
        match self {
            UndoKind::App => pb::UndoKind::App,
            UndoKind::Files => pb::UndoKind::Files,
            UndoKind::None => pb::UndoKind::None,
        }
    }
}

/// One action a surface offers (a `pb::ActionDescriptor` with its label
/// resolved).
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub index: u32,
    pub id: String,
    pub label: String,
    pub params: Vec<ParamSpec>,
    pub risk: Risk,
    pub undo: UndoKind,
    pub shortcut: Option<String>,
}

impl Action {
    /// Send and spend actions never have undo, whatever the app says.
    pub(crate) fn normalize(&mut self) {
        if matches!(self.risk, Risk::Send | Risk::Spend) {
            self.undo = UndoKind::None;
        }
    }

    pub(crate) fn cost(&self) -> usize {
        128 + self.id.len()
            + self.label.len()
            + opt_str_cost(&self.shortcut)
            + self
                .params
                .iter()
                .map(|p| 64 + p.name.len() + p.choices.iter().map(|c| 24 + c.len()).sum::<usize>())
                .sum::<usize>()
    }
}
