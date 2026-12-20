//! One page's JSON frames to PAP protobuf: ids moved into the host's id
//! space ([`Space`]), strings interned, the hidden bit cleared, secure
//! values dropped, and diffs cut into frames that fit.
//!
//! A host with one page per tree uses [`OnePage`]: the ids go out as the
//! page wrote them. A host that merges several pages into one tree (Office's
//! tabs, `pikko-web-host`'s `Layout`) gives each page its own part of the id
//! space with a [`Space`] of its own; what happens to a page's ids is all
//! that differs.

use pap_schema::{MAX_PART_BYTES, MAX_PART_NODES, MAX_STRING_BYTES, StringTable, pb, states};
use prost::Message;

use crate::types::{
    MAX_PAGE_ID, PapDiffFrame, PapInvokeStatus, PapPageNode, PapParamKind, PapRelationKind,
    PapRisk, PapRole, PapUndoKind, VerbDescriptorView,
};

/// App verbs start here; indices below are the standard verbs, which every
/// page shares.
pub const FIRST_APP_VERB: u32 = 100;
/// The largest action index a page may use: the bits above it are a
/// merging host's, for the page a verb belongs to.
pub const MAX_PAGE_VERB: u32 = 0xFFFF;

/// Where a page's node ids and action indices go in the tree its host
/// sends.
pub trait Space {
    /// The page's node id `local` in the host's space.
    fn node(&self, local: u64) -> Result<u64, String>;

    /// A focus id: 0 (nothing focused) stays 0.
    fn focus(&self, local: u64) -> Result<u64, String> {
        if local == 0 { Ok(0) } else { self.node(local) }
    }

    /// The page's action index `index` in the host's space.
    fn action(&self, index: u32) -> Result<u32, String>;

    /// Whether a verb's key shortcut goes out with it.
    fn shortcuts(&self) -> bool {
        true
    }
}

/// One page, its tree the host's: ids and action indices go out as the
/// page wrote them, once they are in range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OnePage;

impl Space for OnePage {
    fn node(&self, local: u64) -> Result<u64, String> {
        if !(1..=MAX_PAGE_ID).contains(&local) {
            return Err(format!("node id {local}"));
        }
        Ok(local)
    }

    fn action(&self, index: u32) -> Result<u32, String> {
        if index == 0 {
            return Err("action index 0".into());
        }
        if index > MAX_PAGE_VERB {
            return Err(format!("action index {index}"));
        }
        Ok(index)
    }
}

/// `s` in the string table; "" is ref 0. A full table is an error: the
/// frame can't be sent as the page meant it.
pub fn intern(strings: &mut StringTable, s: &str) -> Result<u32, String> {
    if s.is_empty() {
        return Ok(0);
    }
    if s.len() > MAX_STRING_BYTES {
        return Err("string too long".into());
    }
    match strings.intern(s) {
        0 => Err("string table full".into()),
        r => Ok(r),
    }
}

fn opt_ref(strings: &mut StringTable, s: &Option<String>) -> Result<Option<u32>, String> {
    s.as_deref().map(|s| intern(strings, s)).transpose()
}

fn relation_kind(k: PapRelationKind) -> pb::RelationKind {
    match k {
        PapRelationKind::LabelledBy => pb::RelationKind::LabelledBy,
        PapRelationKind::Controls => pb::RelationKind::Controls,
        PapRelationKind::ErrorMessage => pb::RelationKind::ErrorMessage,
    }
}

/// One page node as a protobuf node in the host's space. Every field the
/// page sent is present (a default value clears the field); the hidden bit,
/// the helper's alone, is cleared.
pub fn node_pb(
    n: &PapPageNode,
    space: &impl Space,
    strings: &mut StringTable,
) -> Result<pb::Node, String> {
    if n.role == Some(PapRole::Desktop) {
        return Err("role".into());
    }
    let ids = |list: &[u64]| -> Result<Vec<u64>, String> {
        list.iter().map(|&c| space.node(c)).collect()
    };
    let value = match &n.value {
        None => None,
        Some(v) => Some(pb::Value {
            kind: match (&v.text, v.number) {
                (Some(t), None) => Some(pb::value::Kind::Text(t.clone())),
                (None, Some(x)) => Some(pb::value::Kind::Number(x)),
                (None, None) => None,
                (Some(_), Some(_)) => return Err("value is text or a number".into()),
            },
        }),
    };
    Ok(pb::Node {
        id: space.node(n.id)?,
        key_ref: opt_ref(strings, &n.key)?,
        role: n.role.map(PapRole::number),
        role_raw_ref: opt_ref(strings, &n.role_raw)?,
        name_ref: opt_ref(strings, &n.name)?,
        description_ref: opt_ref(strings, &n.description)?,
        value,
        states: n.states.map(|s| s & !states::HIDDEN),
        bounds: n.bounds.map(|r| pb::Rect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
        }),
        children: n
            .children
            .as_deref()
            .map(ids)
            .transpose()?
            .map(|ids| pb::IdList { ids }),
        actions: n
            .actions
            .as_deref()
            .map(|a| {
                a.iter()
                    .map(|&i| space.action(i))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .map(|values| pb::U32List { values }),
        relations: n
            .relations
            .as_deref()
            .map(|rels| {
                rels.iter()
                    .map(|r| {
                        Ok(pb::Relation {
                            kind: relation_kind(r.kind) as i32,
                            targets: ids(&r.targets)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .transpose()?
            .map(|relations| pb::RelationList { relations }),
        text: n.text.as_ref().map(|t| pb::TextInfo {
            caret: t.caret,
            selection_start: t.selection_start,
            selection_end: t.selection_end,
            line_starts: t.line_starts.clone().unwrap_or_default(),
        }),
        row_count: n.row_count,
        // A page never names its own site: only the helper sets it.
        site_ref: None,
    })
}

/// Whether a node is secure, as far as it is known: by its secure bit, or
/// by being a password input even without one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Secrecy {
    pub bit: bool,
    pub password: bool,
}

impl Secrecy {
    pub fn secure(self) -> bool {
        self.bit || self.password
    }

    /// After an upsert that may set either.
    pub fn after(self, u: &pb::Node) -> Secrecy {
        Secrecy {
            bit: u.states.map_or(self.bit, |s| s & states::SECURE != 0),
            password: u
                .role
                .map_or(self.password, |r| r == pb::Role::PasswordInput as i32),
        }
    }
}

/// Drops a secure node's value and text info from an upsert, and clears
/// them when the upsert makes a node secure that had them: the helper must
/// never get a secure node's value, even from a page that sends one.
pub fn drop_secrets(u: &mut pb::Node, before: Option<Secrecy>) -> Secrecy {
    let was = before.unwrap_or_default();
    let now = was.after(u);
    if now.secure() {
        let newly = before.is_some() && !was.secure();
        if u.value.is_some() || newly {
            u.value = Some(pb::Value { kind: None });
        }
        if u.text.is_some() || newly {
            u.text = Some(pb::TextInfo::default());
        }
    }
    now
}

fn risk(r: PapRisk) -> pb::Risk {
    match r {
        PapRisk::Read => pb::Risk::Read,
        PapRisk::Change => pb::Risk::Change,
        PapRisk::Send => pb::Risk::Send,
        PapRisk::Delete => pb::Risk::Delete,
        PapRisk::Spend => pb::Risk::Spend,
    }
}

fn undo(u: PapUndoKind) -> pb::UndoKind {
    match u {
        PapUndoKind::App => pb::UndoKind::App,
        PapUndoKind::Files => pb::UndoKind::Files,
        PapUndoKind::None => pb::UndoKind::None,
    }
}

fn param_kind(k: PapParamKind) -> pb::ParamKind {
    match k {
        PapParamKind::String => pb::ParamKind::String,
        PapParamKind::Number => pb::ParamKind::Number,
        PapParamKind::Boolean => pb::ParamKind::Boolean,
        PapParamKind::OneOf => pb::ParamKind::OneOf,
        PapParamKind::FileToken => pb::ParamKind::FileToken,
    }
}

/// One verb descriptor in the host's space.
pub fn action_pb(
    a: &VerbDescriptorView,
    space: &impl Space,
    strings: &mut StringTable,
) -> Result<pb::ActionDescriptor, String> {
    Ok(pb::ActionDescriptor {
        index: space.action(a.index)?,
        id: a.id.clone(),
        label_ref: intern(strings, &a.label)?,
        params: a
            .params
            .iter()
            .map(|p| pb::ParamSpec {
                name: p.name.clone(),
                kind: param_kind(p.kind) as i32,
                choices: p.choices.clone().unwrap_or_default(),
            })
            .collect(),
        risk: risk(a.risk) as i32,
        undo: undo(a.undo) as i32,
        // A merging host may keep a page's keys back (Office: a key goes to
        // the tab that shows, whichever tab the verb is of).
        shortcut: a.shortcut.clone().filter(|_| space.shortcuts()),
    })
}

pub fn status(s: PapInvokeStatus) -> pb::InvokeStatus {
    match s {
        PapInvokeStatus::Done => pb::InvokeStatus::Done,
        PapInvokeStatus::Refused => pb::InvokeStatus::Refused,
        PapInvokeStatus::Failed => pb::InvokeStatus::Failed,
    }
}

/// What one more element of a repeated field costs in a message: its tag,
/// its length and its body.
fn field_len(body: usize) -> usize {
    1 + prost::encoding::encoded_len_varint(body as u64) + body
}

/// Room left in a frame for its fixed fields (focus, more).
const SLACK: usize = 32;

/// One page diff, already converted, cut into diff frames of at most
/// `MAX_PART_BYTES` and `MAX_PART_NODES` upserts. The strings the page diff
/// added ride on the first frame. Every frame has `more = true`; the caller
/// clears it on the last frame of the change. A node too big for a frame of
/// its own is an error.
pub fn cut_diff(
    upserts: Vec<pb::Node>,
    removed: Vec<u64>,
    focus: Option<u64>,
    actions: Vec<pb::ActionDescriptor>,
    new_strings: Vec<String>,
) -> Result<Vec<pb::Diff>, String> {
    let budget = MAX_PART_BYTES - SLACK;
    let mut out = Vec::new();
    let mut cur = pb::Diff {
        more: true,
        ..pb::Diff::default()
    };
    let mut size = 0;
    for s in new_strings {
        let len = field_len(s.len());
        if size + len > budget {
            out.push(std::mem::take(&mut cur));
            size = 0;
        }
        size += len;
        cur.new_strings.push(s);
    }
    for u in upserts {
        let len = field_len(u.encoded_len());
        if len > budget {
            return Err("a node too big for a frame".into());
        }
        if size + len > budget || cur.upserts.len() >= MAX_PART_NODES {
            out.push(std::mem::take(&mut cur));
            size = 0;
        }
        size += len;
        cur.upserts.push(u);
    }
    for id in removed {
        // A packed id: at most ten bytes, plus the field's own tag and
        // length once (in SLACK).
        let len = prost::encoding::encoded_len_varint(id);
        if size + len + 8 > budget {
            out.push(std::mem::take(&mut cur));
            size = 0;
        }
        size += len;
        cur.removed.push(id);
    }
    for a in actions {
        let len = field_len(a.encoded_len());
        if len > budget {
            return Err("an action too big for a frame".into());
        }
        if size + len > budget {
            out.push(std::mem::take(&mut cur));
            size = 0;
        }
        size += len;
        cur.actions.push(a);
    }
    cur.focus = focus;
    out.push(cur);
    for d in &mut out {
        d.more = true;
    }
    Ok(out)
}

/// The frames a page diff becomes, before strings are taken: its
/// upserts and actions converted in order.
pub struct DiffParts {
    pub upserts: Vec<pb::Node>,
    pub removed: Vec<u64>,
    pub actions: Vec<pb::ActionDescriptor>,
}

pub fn diff_parts(
    d: &PapDiffFrame,
    space: &impl Space,
    strings: &mut StringTable,
) -> Result<DiffParts, String> {
    Ok(DiffParts {
        upserts: d
            .upserts
            .iter()
            .map(|n| node_pb(n, space, strings))
            .collect::<Result<_, _>>()?,
        removed: d
            .removed
            .iter()
            .map(|&id| space.node(id))
            .collect::<Result<_, _>>()?,
        actions: d
            .actions
            .iter()
            .flatten()
            .map(|a| action_pb(a, space, strings))
            .collect::<Result<_, _>>()?,
    })
}

/// About the memory a held page diff takes, decoded: what a node, a string
/// and an id cost in memory, not on the wire.
pub fn held_cost(d: &PapDiffFrame) -> usize {
    let str_cost = |s: &Option<String>| s.as_ref().map_or(0, |s| 24 + s.len());
    let node = |n: &PapPageNode| {
        256 + str_cost(&n.key)
            + str_cost(&n.role_raw)
            + str_cost(&n.name)
            + str_cost(&n.description)
            + n.value
                .as_ref()
                .and_then(|v| v.text.as_ref())
                .map_or(0, String::len)
            + 8 * n.children.as_ref().map_or(0, Vec::len)
            + 4 * n.actions.as_ref().map_or(0, Vec::len)
            + n.relations.as_ref().map_or(0, |r| {
                r.iter().map(|r| 32 + 8 * r.targets.len()).sum::<usize>()
            })
            + 4 * n
                .text
                .as_ref()
                .and_then(|t| t.line_starts.as_ref())
                .map_or(0, Vec::len)
    };
    let action = |a: &VerbDescriptorView| {
        128 + a.id.len()
            + a.label.len()
            + a.params
                .iter()
                .map(|p| {
                    64 + p.name.len()
                        + p.choices
                            .iter()
                            .flatten()
                            .map(|c| 24 + c.len())
                            .sum::<usize>()
                })
                .sum::<usize>()
    };
    256 + d.upserts.iter().map(node).sum::<usize>()
        + 8 * d.removed.len()
        + d.actions.iter().flatten().map(action).sum::<usize>()
}
