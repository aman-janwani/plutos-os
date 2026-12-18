//! Reading the AT-SPI tree of the Pikko desktop (Task 15).
//!
//! `AtspiRead` is the narrow seam to the accessibility bus: `ZbusAtspi` (Linux
//! only, in `proxies.rs`) talks to the real bus, `FixtureAtspi` plays back a
//! recorded or made-up tree so everything above it is tested on any system.
//! `AtspiTree` (in `tree.rs`) turns a reader plus the compositor's window list
//! into the `walk::Tree` the shared walker reads.

pub mod tree;

#[cfg(target_os = "linux")]
pub mod proxies;

use std::collections::{HashMap, HashSet};

use pikko_agent::computer::Rect;
use serde_json::Value;

#[cfg(target_os = "linux")]
#[allow(unused_imports)]
pub use proxies::ZbusAtspi;
#[allow(unused_imports)] // used from Task 19 on
pub use tree::AtspiTree;

/// One accessible object: the unique bus name of its app and its object path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NodeRef {
    pub bus: String,
    pub path: String,
}

/// What one accessible object says about itself, before translation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Raw {
    /// `Accessible.GetRoleName`, e.g. "push button", "frame", "password text".
    pub role: String,
    pub name: String,
    /// State names with spaces ("multi line"); the default-button state is
    /// "default".
    pub states: Vec<String>,
    pub children: Vec<NodeRef>,
    /// `Component.GetExtents(WINDOW)`: relative to the window the object is
    /// drawn in. None if the object has no extents.
    pub rel_extents: Option<Rect>,
    pub is_default: bool,
    // The rest is read only when the read asks for detail (the PAP bridge,
    // `AtspiRead::set_detail`); a plain read leaves it empty.
    /// `Accessible.Description`.
    pub description: String,
    /// `Text.GetText`: read only for an editable object that isn't secure
    /// (`may_read_text`), so a password's text is never asked for.
    pub value: Option<String>,
    /// `Value.CurrentValue`, for sliders, spin buttons and level bars.
    pub current_value: Option<f64>,
    /// `Accessible.AccessibleId`: the app's own stable name for the object.
    pub accessible_id: Option<String>,
    /// `Action.GetActions`: the action names, e.g. "click".
    pub actions: Vec<String>,
}

static WRAPPED_PASSWORDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A text field around a password field was found and its text left
/// unread. Counted; each PAP read logs and resets the count
/// (`take_wrapped_passwords`), so the live test can tell which layer marked
/// the field.
pub fn note_wrapped_password() {
    WRAPPED_PASSWORDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// How many text fields around a password field were found since the last
/// call.
pub fn take_wrapped_passwords() -> usize {
    WRAPPED_PASSWORDS.swap(0, std::sync::atomic::Ordering::Relaxed)
}

/// A password field (by role) or anything in the `secure` state: its text is
/// never read.
pub fn is_secure(role: &str, states: &[String]) -> bool {
    crate::pikko::atspi_roles::is_secure_role(role) || states.iter().any(|s| s == "secure")
}

/// Whether a detailed read may ask for the object's text: only an editable
/// object that isn't secure. Both readers ask this before `Text.GetText`.
pub fn may_read_text(role: &str, states: &[String]) -> bool {
    !is_secure(role, states) && states.iter().any(|s| s == "editable")
}

/// An application on the accessibility bus.
#[derive(Debug, Clone, PartialEq)]
pub struct AtspiApp {
    pub root: NodeRef,
    pub name: String,
    pub pid: Option<i32>,
}

/// What a reader knows changed since it last said (`AtspiRead::changes`).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Changes {
    /// It can't tell (it doesn't listen, or it may have missed events):
    /// read everything again.
    #[default]
    Unknown,
    /// The objects that said they changed (AT-SPI object events), and the
    /// apps (bus names) whose events the reader trusts to say so.
    Known {
        objects: HashSet<NodeRef>,
        steady: HashSet<String>,
    },
}

/// What may change about an object without a word of its own: what it is,
/// its states, and where it is (a scroll moves rows; the event comes from
/// the list or the scroll bar).
#[derive(Debug, Clone, PartialEq)]
pub struct Fresh {
    pub role: String,
    pub states: Vec<String>,
    pub rel_extents: Option<Rect>,
}

pub trait AtspiRead {
    /// The object's details, or None if it didn't answer in time.
    fn raw(&mut self, n: &NodeRef) -> Option<Raw>;
    /// Each of `ns` as `raw` answers it, in order. The real reader asks the
    /// bus about many objects at once (`ZbusAtspi`); this one asks in turn.
    fn raw_many(&mut self, ns: &[NodeRef]) -> Vec<Option<Raw>> {
        ns.iter().map(|n| self.raw(n)).collect()
    }
    /// What changed since the last call. Asked right after `app_roots`,
    /// whose answers come after any event the apps sent before them.
    fn changes(&mut self) -> Changes {
        Changes::Unknown
    }
    /// Each of `ns`'s role, states and extents now, or None if it didn't
    /// answer.
    fn refresh_many(&mut self, ns: &[NodeRef]) -> Vec<Option<Fresh>> {
        ns.iter()
            .map(|n| {
                self.raw(n).map(|r| Fresh {
                    role: r.role,
                    states: r.states,
                    rel_extents: r.rel_extents,
                })
            })
            .collect()
    }
    /// Listen to the apps' events (a session reads), or stop. A reader that
    /// can't listen ignores it, and `changes` can't tell.
    fn set_listening(&mut self, _on: bool) {}
    /// Every application on the bus, or None if the registry didn't answer.
    fn app_roots(&mut self) -> Option<Vec<AtspiApp>>;
    /// Types `text` into an editable object at its caret.
    fn insert_text(&mut self, n: &NodeRef, text: &str) -> Result<(), String>;
    /// A new read starts: per-read limits begin again.
    fn begin_read(&mut self) {}
    /// Whether `raw` also reads the detail fields of `Raw` (description,
    /// text, value, accessible id, actions). Off until asked for in each
    /// read: `AtspiTree::begin_read` turns it off, so the screenshot loop's
    /// reads cost what they did.
    fn set_detail(&mut self, _on: bool) {}
}

struct FixtureNode {
    raw: Raw,
    unanswered: bool,
}

/// A recorded (or made-up) tree. JSON shape, as `atspi_record.py` writes it:
/// `{"apps":[{"name","pid","root":NODE}]}` with
/// `NODE = {"role","name","states":[..],"extents":{"x","y","width","height"}|null,
/// "default":bool,"children":[NODE..]}`. A node with `"unanswered":true`
/// answers nothing (as a hung app). Optional keys, given only to a detailed
/// read: `"description"`, `"value"` (a string is the text, a number the
/// current value), `"accessible_id"` and `"actions":[name..]`. Nodes get bus
/// `:fixture.<app index>` and the path `/0`, `/0/<child>`,
/// `/0/<child>/<grandchild>`. A child `{"ref":{"app":i,"path":p}}` names
/// node `p` of app `i` instead of a node of its own.
#[derive(Default)]
pub struct FixtureAtspi {
    nodes: HashMap<NodeRef, FixtureNode>,
    order: Vec<NodeRef>,
    apps: Vec<AtspiApp>,
    /// Every `raw` call made, in order.
    pub raw_calls: Vec<NodeRef>,
    /// How many objects each `raw_many` call asked about, in order.
    pub batches: Vec<usize>,
    /// How many objects each `refresh_many` call asked about, in order.
    pub refreshed: Vec<usize>,
    /// It says what changed (`listen`), as the real reader does with AT-SPI
    /// events; else it can't tell.
    listening: bool,
    changed: HashSet<NodeRef>,
    /// Every successful `insert_text`.
    pub inserted: Vec<(NodeRef, String)>,
    /// The detail calls the real reader would have made, in order:
    /// "Text.GetText", "Value.CurrentValue", "Action.GetActions".
    pub detail_calls: Vec<(&'static str, NodeRef)>,
    detail: bool,
}

fn rect_of(v: &Value) -> Option<Rect> {
    let o = v.as_object()?;
    let f = |k: &str| o.get(k).and_then(Value::as_f64);
    Some(Rect {
        x: f("x")?,
        y: f("y")?,
        width: f("width")?,
        height: f("height")?,
    })
}

impl FixtureAtspi {
    /// As the real reader: is a password field among `n`'s first 8 children
    /// on its bus, or among the first 8 of theirs?
    fn wraps_password(&self, n: &NodeRef, raw: &Raw) -> bool {
        let secure = |k: &NodeRef| {
            self.nodes
                .get(k)
                .is_some_and(|c| crate::pikko::atspi_roles::is_secure_role(&c.raw.role))
        };
        let kids: Vec<&NodeRef> = raw
            .children
            .iter()
            .filter(|k| k.bus == n.bus)
            .take(8)
            .collect();
        kids.iter().any(|k| secure(k))
            || kids
                .iter()
                .filter_map(|k| self.nodes.get(*k))
                .flat_map(|c| c.raw.children.iter())
                .filter(|g| g.bus == n.bus)
                .take(8)
                .any(secure)
    }

    pub fn from_json(s: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(s).map_err(|e| format!("fixture is not JSON: {e}"))?;
        let apps = v
            .get("apps")
            .and_then(Value::as_array)
            .ok_or("fixture has no \"apps\" list")?;
        let mut out = FixtureAtspi::default();
        for (i, app) in apps.iter().enumerate() {
            let bus = format!(":fixture.{i}");
            let root = NodeRef {
                bus: bus.clone(),
                path: "/0".into(),
            };
            out.add(&root, app.get("root").ok_or("app without a root")?)?;
            out.apps.push(AtspiApp {
                root,
                name: app
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                pid: app
                    .get("pid")
                    .and_then(Value::as_i64)
                    .and_then(|p| i32::try_from(p).ok()),
            });
        }
        Ok(out)
    }

    fn add(&mut self, at: &NodeRef, v: &Value) -> Result<(), String> {
        let str_of = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let states: Vec<String> = v
            .get("states")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let kids: &[Value] = v
            .get("children")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        // A child `{"ref":{"app":<index>,"path":<path>}}` is not a node of
        // its own: it names another node, on any app's bus, as an app may.
        let children: Vec<NodeRef> = kids
            .iter()
            .enumerate()
            .map(|(i, k)| match k.get("ref") {
                Some(r) => NodeRef {
                    bus: format!(
                        ":fixture.{}",
                        r.get("app").and_then(Value::as_u64).unwrap_or(0)
                    ),
                    path: r
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                },
                None => NodeRef {
                    bus: at.bus.clone(),
                    path: format!("{}/{i}", at.path),
                },
            })
            .collect();
        let is_default = v.get("default").and_then(Value::as_bool).unwrap_or(false)
            || states.iter().any(|s| s == "default");
        let value = v.get("value");
        let raw = Raw {
            role: str_of("role"),
            name: str_of("name"),
            states,
            children: children.clone(),
            rel_extents: v.get("extents").and_then(rect_of),
            is_default,
            description: str_of("description"),
            value: value.and_then(Value::as_str).map(str::to_string),
            current_value: value.and_then(Value::as_f64),
            accessible_id: v
                .get("accessible_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            actions: v
                .get("actions")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        };
        let unanswered = v
            .get("unanswered")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.order.push(at.clone());
        self.nodes
            .insert(at.clone(), FixtureNode { raw, unanswered });
        for (child, kv) in children.iter().zip(kids) {
            if kv.get("ref").is_none() {
                self.add(child, kv)?;
            }
        }
        Ok(())
    }

    /// The first node (in tree order) with this role name and name.
    pub fn find(&self, role: &str, name: &str) -> Option<NodeRef> {
        self.order
            .iter()
            .find(|n| {
                self.nodes
                    .get(*n)
                    .is_some_and(|f| f.raw.role == role && f.raw.name == name)
            })
            .cloned()
    }

    /// Every node in tree order.
    pub fn all(&self) -> Vec<NodeRef> {
        self.order.clone()
    }

    pub fn apps(&self) -> &[AtspiApp] {
        &self.apps
    }

    /// From now on it says what changed, as the real reader does with
    /// AT-SPI events, and every app's word is trusted.
    pub fn listen(&mut self) {
        self.listening = true;
    }

    /// Changes node `n`. With `event`, the app says so (an AT-SPI object
    /// event); without, it changes silently.
    pub fn edit(&mut self, n: &NodeRef, event: bool, f: impl FnOnce(&mut Raw)) {
        if let Some(node) = self.nodes.get_mut(n) {
            f(&mut node.raw);
            if event {
                self.changed.insert(n.clone());
            }
        }
    }

    /// Makes a node stop answering.
    pub fn hang(&mut self, n: &NodeRef) {
        if let Some(f) = self.nodes.get_mut(n) {
            f.unanswered = true;
        }
    }
}

impl AtspiRead for FixtureAtspi {
    fn raw(&mut self, n: &NodeRef) -> Option<Raw> {
        self.raw_calls.push(n.clone());
        let f = self.nodes.get(n)?;
        if f.unanswered {
            return None;
        }
        let mut raw = f.raw.clone();
        if !self.detail {
            raw.description.clear();
            raw.value = None;
            raw.current_value = None;
            raw.accessible_id = None;
            raw.actions.clear();
            return Some(raw);
        }
        // As the real reader does: the text only when it may be read, the
        // other interfaces only when the object has them.
        // As the real reader: a text field around a password field is
        // secure, and its text is never asked for.
        let wraps = may_read_text(&raw.role, &raw.states) && self.wraps_password(n, &raw);
        if wraps {
            raw.states.push("secure".into());
            note_wrapped_password();
        }
        if may_read_text(&raw.role, &raw.states) {
            self.detail_calls.push(("Text.GetText", n.clone()));
        } else {
            raw.value = None;
        }
        if raw.current_value.is_some() {
            self.detail_calls.push(("Value.CurrentValue", n.clone()));
        }
        if !raw.actions.is_empty() {
            self.detail_calls.push(("Action.GetActions", n.clone()));
        }
        Some(raw)
    }

    fn set_detail(&mut self, on: bool) {
        self.detail = on;
    }

    fn raw_many(&mut self, ns: &[NodeRef]) -> Vec<Option<Raw>> {
        self.batches.push(ns.len());
        ns.iter().map(|n| self.raw(n)).collect()
    }

    fn changes(&mut self) -> Changes {
        if !self.listening {
            return Changes::Unknown;
        }
        Changes::Known {
            objects: std::mem::take(&mut self.changed),
            steady: self.apps.iter().map(|a| a.root.bus.clone()).collect(),
        }
    }

    fn refresh_many(&mut self, ns: &[NodeRef]) -> Vec<Option<Fresh>> {
        self.refreshed.push(ns.len());
        ns.iter()
            .map(|n| {
                let f = self.nodes.get(n).filter(|f| !f.unanswered)?;
                Some(Fresh {
                    role: f.raw.role.clone(),
                    states: f.raw.states.clone(),
                    rel_extents: f.raw.rel_extents,
                })
            })
            .collect()
    }

    fn app_roots(&mut self) -> Option<Vec<AtspiApp>> {
        Some(self.apps.clone())
    }

    fn insert_text(&mut self, n: &NodeRef, text: &str) -> Result<(), String> {
        let f = self
            .nodes
            .get(n)
            .filter(|f| !f.unanswered)
            .ok_or("no such object")?;
        if !f.raw.states.iter().any(|s| s == "editable") {
            return Err("not editable".into());
        }
        self.inserted.push((n.clone(), text.to_string()));
        Ok(())
    }
}
