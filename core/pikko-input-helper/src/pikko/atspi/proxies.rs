//! `ZbusAtspi`: the real AT-SPI reader (Linux). Connects to the accessibility
//! bus whose address `org.a11y.Bus.GetAddress` gives on the session bus, and
//! asks `org.a11y.atspi.Accessible`, `Component`, `EditableText` and `Text`
//! (and, in a detailed read for the PAP bridge, `Action` and `Value`)
//! directly. No Wayland is involved.
//!
//! zbus 6 has no blocking API, so the reader owns a small tokio runtime and
//! blocks on it; call it from a blocking thread (`spawn_blocking`), never from
//! inside an async task.
//!
//! Limits: 300 ms per call, 3 s per read (from `begin_read`). A call that
//! errors or times out makes `raw` answer None; `AtspiTree` then stops asking
//! that app for the rest of the read.
//!
//! Task 41: the actions the PAP bridge's named actions use (`DoAction`,
//! `SetTextContents`, `Value.CurrentValue`, `GrabFocus`), each within the
//! invoke's own timeout, and change signals. From the first detailed read
//! the reader follows every `org.a11y.atspi.Event.*` signal on the bus
//! (registering only for state, children and property changes and window
//! events, as toolkits that ask the registry who listens need) and keeps
//! only which object each named;
//! a signal's own data (inserted text, say) is never read. A full queue,
//! or a follower that stopped, makes the next `changes` say `Unknown`.
//!
//! The `Cache` interface is not used: GTK lists in it only objects someone
//! already asked about, without extents or actions, so it can't stand in
//! for the first walk, and its `AddAccessible` signals fire for the
//! reader's own walk.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pikko_agent::computer::{HelperError, Rect};
use zbus::{Connection, Message, OwnedObjectPath, OwnedVariant, Variant};

use super::{AtspiApp, AtspiRead, CallMiss, Changes, NodeRef, Raw, SecureMemory, may_read_text};

pub const CALL_TIMEOUT: Duration = Duration::from_millis(300);
pub const READ_BUDGET: Duration = Duration::from_secs(3);

const REGISTRY_BUS: &str = "org.a11y.atspi.Registry";
const REGISTRY_ROOT: &str = "/org/a11y/atspi/accessible/root";
const IFACE_ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const IFACE_COMPONENT: &str = "org.a11y.atspi.Component";
const IFACE_EDITABLE: &str = "org.a11y.atspi.EditableText";
const IFACE_TEXT: &str = "org.a11y.atspi.Text";
const IFACE_ACTION: &str = "org.a11y.atspi.Action";
const IFACE_VALUE: &str = "org.a11y.atspi.Value";
const REGISTRY_PATH: &str = "/org/a11y/atspi/registry";
const IFACE_REGISTRY: &str = "org.a11y.atspi.Registry";
/// The events the reader registers for while it follows signals: only what
/// changes the tree it keeps (states, children, names and other
/// properties) and windows. Never typed text: a toolkit that asks the
/// registry who listens then sends nobody's typing to the bus for us, and
/// text fields are read afresh every time instead (`AtspiTree`).
const FOLLOWED_EVENTS: [&str; 4] = [
    "object:state-changed",
    "object:children-changed",
    "object:property-change",
    "window:",
];
/// Signal interfaces are `org.a11y.atspi.Event.<kind>`.
const EVENT_PREFIX: &str = "org.a11y.atspi.Event.";
/// At most this many changed objects are remembered between reads; past
/// it the next read walks afresh.
const MAX_DIRTY: usize = 20_000;
/// At most this many characters of one object's text are read, so the value
/// stays within the PAP mirror's per-node limit (4 bytes a character at most).
const MAX_TEXT_CHARS: i32 = (pap_tree::MAX_VALUE_BYTES / 4) as i32;
/// How many children (and then grandchildren) of a text field are looked at
/// for a password field inside it before its text is read.
const WRAPPED_CHILDREN: usize = 8;
const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// `Component.GetExtents` coord type WINDOW.
const COORD_WINDOW: u32 = 1;

/// AT-SPI state bit numbers (`AtspiStateType`) to state names. Only the
/// ones the helper looks at are named; the rest keep their numbers out.
const STATE_NAMES: &[(u32, &str)] = &[
    (1, "active"),
    (3, "busy"),
    (4, "checked"),
    (7, "editable"),
    (8, "enabled"),
    (9, "expandable"),
    (10, "expanded"),
    (11, "focusable"),
    (12, "focused"),
    (17, "multi line"),
    (20, "pressed"),
    (23, "selected"),
    (24, "sensitive"),
    (25, "showing"),
    (26, "single line"),
    (30, "visible"),
    (33, "required"),
    (36, "invalid entry"),
    (39, "default"),
];

/// `AtspiRole` values to the names libatspi gives them (`atspi_role_get_name`),
/// which are the role words the recordings and `translate_role` use. GTK 4's
/// own `GetRoleName` answers differently ("window", "generic", "text box").
const ROLE_NAMES: [&str; 131] = [
    "invalid",
    "accelerator label",
    "alert",
    "animation",
    "arrow",
    "calendar",
    "canvas",
    "check box",
    "check menu item",
    "color chooser",
    "column header",
    "combo box",
    "date editor",
    "desktop icon",
    "desktop frame",
    "dial",
    "dialog",
    "directory pane",
    "drawing area",
    "file chooser",
    "filler",
    "focus traversable",
    "font chooser",
    "frame",
    "glass pane",
    "html container",
    "icon",
    "image",
    "internal frame",
    "label",
    "layered pane",
    "list",
    "list item",
    "menu",
    "menu bar",
    "menu item",
    "option pane",
    "page tab",
    "page tab list",
    "panel",
    "password text",
    "popup menu",
    "progress bar",
    "button",
    "radio button",
    "radio menu item",
    "root pane",
    "row header",
    "scroll bar",
    "scroll pane",
    "separator",
    "slider",
    "spin button",
    "split pane",
    "status bar",
    "table",
    "table cell",
    "table column header",
    "table row header",
    "tearoff menu item",
    "terminal",
    "text",
    "toggle button",
    "tool bar",
    "tool tip",
    "tree",
    "tree table",
    "unknown",
    "viewport",
    "window",
    "extended",
    "header",
    "footer",
    "paragraph",
    "ruler",
    "application",
    "autocomplete",
    "editbar",
    "embedded",
    "entry",
    "chart",
    "caption",
    "document frame",
    "heading",
    "page",
    "section",
    "redundant object",
    "form",
    "link",
    "input method window",
    "table row",
    "tree item",
    "document spreadsheet",
    "document presentation",
    "document text",
    "document web",
    "document email",
    "comment",
    "list box",
    "grouping",
    "image map",
    "notification",
    "info bar",
    "level bar",
    "title bar",
    "block quote",
    "audio",
    "video",
    "definition",
    "article",
    "landmark",
    "log",
    "marquee",
    "math",
    "rating",
    "timer",
    "static",
    "math fraction",
    "math root",
    "subscript",
    "superscript",
    "description list",
    "description term",
    "description value",
    "footnote",
    "content deletion",
    "content insertion",
    "mark",
    "suggestion",
    "push button menu",
    "switch",
];

/// Why a call gave nothing: it did not answer in time, or it answered with an
/// error (no such interface, object gone).
#[derive(Debug, PartialEq)]
enum Miss {
    Timeout,
    Error,
}

pub struct ZbusAtspi {
    rt: tokio::runtime::Runtime,
    conn: Connection,
    read_started: Option<Instant>,
    /// This read also asks for the detail fields (`AtspiRead::set_detail`).
    detail: bool,
    /// Password fields seen so far (Task 41).
    secure: SecureMemory,
    /// The change-signal follower, from the first detailed read.
    follower: Option<Follower>,
}

/// What the follower task has seen since `changes` last asked.
#[derive(Debug, Default)]
struct Followed {
    dirty: HashSet<NodeRef>,
    /// A signal may have been lost (or the follower only just started).
    missed: bool,
    /// The follower is subscribed and reading.
    running: bool,
}

struct Follower {
    seen: Arc<Mutex<Followed>>,
    task: tokio::task::JoinHandle<()>,
}

impl ZbusAtspi {
    pub fn connect() -> Result<ZbusAtspi, HelperError> {
        let fail = |what: &str, e: &dyn std::fmt::Display| {
            HelperError::Failed(format!("AT-SPI: {what}: {e}"))
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| fail("runtime", &e))?;
        let conn = rt.block_on(async {
            let session = Connection::session()
                .await
                .map_err(|e| fail("session bus", &e))?;
            let reply = tokio::time::timeout(
                Duration::from_secs(2),
                session.call_method(
                    Some("org.a11y.Bus"),
                    "/org/a11y/bus",
                    Some("org.a11y.Bus"),
                    "GetAddress",
                    &(),
                ),
            )
            .await
            .map_err(|_| HelperError::Unreachable)?
            .map_err(|_| HelperError::Unreachable)?;
            let address: String = reply
                .body()
                .deserialize()
                .map_err(|e| fail("bus address", &e))?;
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .map_err(|e| fail("accessibility bus", &e))
        })?;
        Ok(ZbusAtspi {
            rt,
            conn,
            read_started: None,
            detail: false,
            secure: SecureMemory::default(),
            follower: None,
        })
    }

    fn out_of_time(&self) -> bool {
        self.read_started.is_some_and(|t| t.elapsed() > READ_BUDGET)
    }
}

async fn call(
    conn: &Connection,
    bus: &str,
    path: &str,
    iface: &str,
    member: &str,
    body: &impl serde_like::Body,
) -> Result<Message, Miss> {
    call_within(conn, (bus, path), iface, member, body, CALL_TIMEOUT).await
}

/// As `call`, waiting at most `wait`.
async fn call_within(
    conn: &Connection,
    (bus, path): (&str, &str),
    iface: &str,
    member: &str,
    body: &impl serde_like::Body,
    wait: Duration,
) -> Result<Message, Miss> {
    match tokio::time::timeout(wait, body.send(conn, bus, path, iface, member)).await {
        Err(_) => Err(Miss::Timeout),
        Ok(Err(_)) => Err(Miss::Error),
        Ok(Ok(m)) => Ok(m),
    }
}

impl From<Miss> for CallMiss {
    fn from(m: Miss) -> CallMiss {
        match m {
            Miss::Timeout => CallMiss::Timeout,
            Miss::Error => CallMiss::Error,
        }
    }
}

/// An action call's answer: its boolean, or true for a call that answers
/// nothing (a property set).
async fn act_call(
    conn: &Connection,
    n: &NodeRef,
    iface: &str,
    member: &str,
    body: &impl serde_like::Body,
    wait: Duration,
) -> Result<bool, CallMiss> {
    let m = call_within(
        conn,
        (n.bus.as_str(), n.path.as_str()),
        iface,
        member,
        body,
        wait,
    )
    .await?;
    if member == "Set" {
        return Ok(true);
    }
    m.body().deserialize::<bool>().map_err(|_| CallMiss::Error)
}

/// The few body shapes the reader sends, kept here so no other crate's serde
/// has to be named.
mod serde_like {
    use zbus::{Connection, Message};

    pub(super) trait Body {
        async fn send(
            &self,
            conn: &Connection,
            bus: &str,
            path: &str,
            iface: &str,
            member: &str,
        ) -> zbus::Result<Message>;
    }

    macro_rules! body {
        ($t:ty) => {
            impl Body for $t {
                async fn send(
                    &self,
                    conn: &Connection,
                    bus: &str,
                    path: &str,
                    iface: &str,
                    member: &str,
                ) -> zbus::Result<Message> {
                    conn.call_method(Some(bus), path, Some(iface), member, self)
                        .await
                }
            }
        };
    }
    body!(());
    body!((u32,));
    body!((&str,));
    body!((&str, &str));
    body!((i32, i32));
    body!((i32, &str, i32));
    body!((i32,));
    body!((&str, &str, zbus::Variant<'_>));
}

async fn property(
    conn: &Connection,
    n: &NodeRef,
    iface: &str,
    name: &str,
) -> Result<OwnedVariant, Miss> {
    let m = call(
        conn,
        &n.bus,
        &n.path,
        IFACE_PROPERTIES,
        "Get",
        &(iface, name),
    )
    .await?;
    m.body().deserialize().map_err(|_| Miss::Error)
}

async fn property_string(
    conn: &Connection,
    n: &NodeRef,
    iface: &str,
    name: &str,
) -> Result<String, Miss> {
    String::try_from(property(conn, n, iface, name).await?).map_err(|_| Miss::Error)
}

/// A call whose error is normal (the object lacks the interface or the
/// property): `Some(None)`. A timeout is a miss of the whole object: `None`.
fn optional<T>(r: Result<T, Miss>) -> Option<Option<T>> {
    match r {
        Ok(v) => Some(Some(v)),
        Err(Miss::Error) => Some(None),
        Err(Miss::Timeout) => None,
    }
}

/// The detail fields the PAP bridge needs. Only the interfaces the object
/// says it has are asked, and its text only when `may_read_text` allows it,
/// so a password's text is never asked for. None if any call timed out.
async fn read_detail(
    conn: &Connection,
    n: &NodeRef,
    raw: &mut Raw,
    secure: &mut SecureMemory,
) -> Option<()> {
    raw.description = optional(property_string(conn, n, IFACE_ACCESSIBLE, "Description").await)?
        .unwrap_or_default();
    raw.accessible_id = optional(property_string(conn, n, IFACE_ACCESSIBLE, "AccessibleId").await)?
        .filter(|s| !s.is_empty());
    let interfaces: Vec<String> = optional(
        call(
            conn,
            &n.bus,
            &n.path,
            IFACE_ACCESSIBLE,
            "GetInterfaces",
            &(),
        )
        .await,
    )?
    .and_then(|m| m.body().deserialize().ok())
    .unwrap_or_default();
    let has = |i: &str| interfaces.iter().any(|x| x == i);
    raw.editable_text = has(IFACE_EDITABLE);
    // A field that ever was a password is one still (Task 41).
    secure.check(n, raw);
    if has(IFACE_ACTION) {
        let m = optional(call(conn, &n.bus, &n.path, IFACE_ACTION, "GetActions", &()).await)?;
        raw.actions = m
            .and_then(|m| m.body().deserialize::<Vec<(String, String, String)>>().ok())
            .map(|all| all.into_iter().map(|(name, _, _)| name).collect())
            .unwrap_or_default();
    }
    if has(IFACE_VALUE) {
        raw.current_value = optional(property(conn, n, IFACE_VALUE, "CurrentValue").await)?
            .and_then(|v| f64::try_from(v).ok())
            .filter(|x| x.is_finite());
    }
    // A text field around a password field (a toolkit may wrap one so) is a
    // password field too: it is marked secure and its text is never asked
    // for. A child whose role can't be read leaves the text unread.
    let mut wraps = Wraps::Nothing;
    if has(IFACE_TEXT) && may_read_text(&raw.role, &raw.states) {
        wraps = wrapped(conn, n, &raw.children).await;
        if wraps == Wraps::Password {
            raw.states.push("secure".into());
            super::note_wrapped_password();
            secure.check(n, raw);
        }
    }
    if has(IFACE_TEXT) && wraps == Wraps::Nothing && may_read_text(&raw.role, &raw.states) {
        // Offsets are in characters (code points), as AT-SPI counts them.
        let count = optional(property(conn, n, IFACE_TEXT, "CharacterCount").await)?
            .and_then(|v| i32::try_from(v).ok());
        raw.value = match count {
            Some(0) => Some(String::new()),
            Some(c) if c > 0 => optional(
                call(
                    conn,
                    &n.bus,
                    &n.path,
                    IFACE_TEXT,
                    "GetText",
                    &(0i32, c.min(MAX_TEXT_CHARS)),
                )
                .await,
            )?
            .and_then(|m| m.body().deserialize::<String>().ok()),
            _ => None,
        };
        // The object may have turned into a password field (or secure)
        // between the first look and the text: look again, and drop the text
        // if it is secure now or can't be told.
        if raw.value.is_some() {
            let now = match read_role(conn, n).await {
                Some(role) => read_state_bits(conn, n)
                    .await
                    .map(|bits| (role, state_names(&bits))),
                None => None,
            };
            match now {
                Some((role, states)) => {
                    raw.role = role;
                    raw.states = states;
                    secure.check(n, raw);
                    if !may_read_text(&raw.role, &raw.states) {
                        raw.value = None;
                    }
                }
                None => raw.value = None,
            }
        }
    }
    Some(())
}

/// What a text field's first children say about reading its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wraps {
    Nothing,
    Password,
    /// A child's role didn't come back.
    Unknown,
}

/// Looks at the first `WRAPPED_CHILDREN` children of `n` on its own bus,
/// then at as many of theirs, for a password field.
async fn wrapped(conn: &Connection, n: &NodeRef, kids: &[NodeRef]) -> Wraps {
    let mut out = Wraps::Nothing;
    let mut grandkids = Vec::new();
    let mine = |k: &&NodeRef| k.bus == n.bus;
    for k in kids.iter().filter(mine).take(WRAPPED_CHILDREN) {
        match read_role(conn, k).await {
            Some(role) if crate::pikko::atspi_roles::is_secure_role(&role) => {
                return Wraps::Password;
            }
            Some(_) => match children_of(conn, k).await {
                Some(theirs) => grandkids.extend(theirs),
                None => out = Wraps::Unknown,
            },
            None => out = Wraps::Unknown,
        }
    }
    for g in grandkids.iter().filter(mine).take(WRAPPED_CHILDREN) {
        match read_role(conn, g).await {
            Some(role) if crate::pikko::atspi_roles::is_secure_role(&role) => {
                return Wraps::Password;
            }
            Some(_) => {}
            None => out = Wraps::Unknown,
        }
    }
    out
}

async fn children_of(conn: &Connection, n: &NodeRef) -> Option<Vec<NodeRef>> {
    let kids: Vec<(String, OwnedObjectPath)> =
        call(conn, &n.bus, &n.path, IFACE_ACCESSIBLE, "GetChildren", &())
            .await
            .ok()?
            .body()
            .deserialize()
            .ok()?;
    Some(
        kids.into_iter()
            .map(|(bus, path)| NodeRef {
                bus,
                path: path.to_string(),
            })
            .collect(),
    )
}

/// The role (GetRole), named as libatspi names it; an enum value beyond the
/// table falls back to the app's own role name.
async fn read_role(conn: &Connection, n: &NodeRef) -> Option<String> {
    let role_id: u32 = call(conn, &n.bus, &n.path, IFACE_ACCESSIBLE, "GetRole", &())
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    match ROLE_NAMES.get(role_id as usize) {
        Some(name) => Some((*name).to_string()),
        None => call(conn, &n.bus, &n.path, IFACE_ACCESSIBLE, "GetRoleName", &())
            .await
            .ok()?
            .body()
            .deserialize()
            .ok(),
    }
}

async fn read_state_bits(conn: &Connection, n: &NodeRef) -> Option<Vec<u32>> {
    call(conn, &n.bus, &n.path, IFACE_ACCESSIBLE, "GetState", &())
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()
}

fn state_names(bits: &[u32]) -> Vec<String> {
    let set = |bit: u32| {
        bits.get((bit / 32) as usize)
            .is_some_and(|w| w & (1 << (bit % 32)) != 0)
    };
    STATE_NAMES
        .iter()
        .filter(|(bit, _)| set(*bit))
        .map(|(_, n)| n.to_string())
        .collect()
}

async fn read_raw(
    conn: &Connection,
    n: &NodeRef,
    detail: bool,
    secure: &mut SecureMemory,
) -> Option<Raw> {
    let name = property_string(conn, n, IFACE_ACCESSIBLE, "Name")
        .await
        .ok()?;
    let role = read_role(conn, n).await?;
    let bits = read_state_bits(conn, n).await?;
    let kids: Vec<(String, OwnedObjectPath)> =
        call(conn, &n.bus, &n.path, IFACE_ACCESSIBLE, "GetChildren", &())
            .await
            .ok()?
            .body()
            .deserialize()
            .ok()?;
    // No Component interface is normal (a label may not have one); a timeout
    // is a miss of the whole object.
    let rel_extents = match call(
        conn,
        &n.bus,
        &n.path,
        IFACE_COMPONENT,
        "GetExtents",
        &(COORD_WINDOW,),
    )
    .await
    {
        Ok(m) => m
            .body()
            .deserialize::<(i32, i32, i32, i32)>()
            .ok()
            .map(|(x, y, w, h)| Rect {
                x: f64::from(x),
                y: f64::from(y),
                width: f64::from(w),
                height: f64::from(h),
            }),
        Err(Miss::Timeout) => return None,
        Err(Miss::Error) => None,
    };
    let states = state_names(&bits);
    let is_default = states.iter().any(|s| s == "default");
    let mut raw = Raw {
        role,
        name,
        states,
        children: kids
            .into_iter()
            .map(|(bus, path)| NodeRef {
                bus,
                path: path.to_string(),
            })
            .collect(),
        rel_extents,
        is_default,
        ..Raw::default()
    };
    if detail {
        read_detail(conn, n, &mut raw, secure).await?;
    } else {
        secure.check(n, &mut raw);
    }
    Some(raw)
}

/// The object as it is now, for the check before an action (`AtspiRead::now`).
async fn read_now(
    conn: &Connection,
    n: &NodeRef,
    secure: &mut SecureMemory,
) -> Result<Raw, CallMiss> {
    let name = property_string(conn, n, IFACE_ACCESSIBLE, "Name").await?;
    let role = read_role(conn, n).await.ok_or(CallMiss::Error)?;
    let bits = read_state_bits(conn, n).await.ok_or(CallMiss::Error)?;
    let kids = children_of(conn, n).await.unwrap_or_default();
    let mut raw = Raw {
        role,
        name,
        states: state_names(&bits),
        children: kids,
        ..Raw::default()
    };
    raw.accessible_id = property_string(conn, n, IFACE_ACCESSIBLE, "AccessibleId")
        .await
        .ok()
        .filter(|s| !s.is_empty());
    let interfaces: Vec<String> = call(
        conn,
        &n.bus,
        &n.path,
        IFACE_ACCESSIBLE,
        "GetInterfaces",
        &(),
    )
    .await?
    .body()
    .deserialize()
    .unwrap_or_default();
    let has = |i: &str| interfaces.iter().any(|x| x == i);
    raw.editable_text = has(IFACE_EDITABLE);
    if has(IFACE_ACTION) {
        raw.actions = call(conn, &n.bus, &n.path, IFACE_ACTION, "GetActions", &())
            .await?
            .body()
            .deserialize::<Vec<(String, String, String)>>()
            .map(|all| all.into_iter().map(|(name, _, _)| name).collect())
            .unwrap_or_default();
    }
    if has(IFACE_VALUE) {
        raw.current_value = property(conn, n, IFACE_VALUE, "CurrentValue")
            .await
            .ok()
            .and_then(|v| f64::try_from(v).ok())
            .filter(|x| x.is_finite());
    }
    secure.check(n, &mut raw);
    // A field around a password field is one too; one whose children
    // can't be looked at counts as one.
    if may_read_text(&raw.role, &raw.states)
        && wrapped(conn, n, &raw.children.clone()).await != Wraps::Nothing
    {
        raw.states.push("secure".into());
        secure.check(n, &mut raw);
    }
    raw.children.clear();
    Ok(raw)
}

/// The parents of `n`, nearest first (`Accessible.Parent`), up to its app's
/// root: at most 64, and none on another bus.
async fn parents_of(conn: &Connection, n: &NodeRef) -> Result<Vec<NodeRef>, CallMiss> {
    let mut out = Vec::new();
    let mut at = n.clone();
    while out.len() < 64 {
        let v = property(conn, &at, IFACE_ACCESSIBLE, "Parent").await?;
        let (bus, path) = <(String, OwnedObjectPath)>::try_from(v).map_err(|_| CallMiss::Error)?;
        let path = path.to_string();
        // The registry's null object ends the chain.
        if bus != n.bus || path == "/org/a11y/atspi/null" {
            break;
        }
        let parent = NodeRef { bus, path };
        if parent == at || out.contains(&parent) {
            break;
        }
        out.push(parent.clone());
        at = parent;
    }
    Ok(out)
}

/// Reads every change signal on the bus until it ends, noting which object
/// each names (see the module docs).
async fn follow(
    conn: Connection,
    seen: Arc<Mutex<Followed>>,
    ready: tokio::sync::oneshot::Sender<()>,
) {
    use std::future::poll_fn;
    use zbus::export::futures_core::Stream;

    fn lock(s: &Mutex<Followed>) -> std::sync::MutexGuard<'_, Followed> {
        s.lock().unwrap_or_else(|e| e.into_inner())
    }
    let Ok(rule) = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .build()
    else {
        return;
    };
    let Ok(stream) =
        zbus::MessageStream::for_match_rule(rule, &conn, std::num::NonZeroUsize::new(65_536)).await
    else {
        return;
    };
    // Toolkits that ask the registry who listens emit only what someone
    // registered for. GTK 4 emits all the same.
    for event in FOLLOWED_EVENTS {
        let _ = call(
            &conn,
            REGISTRY_BUS,
            REGISTRY_PATH,
            IFACE_REGISTRY,
            "RegisterEvent",
            &(event,),
        )
        .await;
    }
    {
        let mut s = lock(&seen);
        s.running = true;
        // From here on every change is seen; the read that started the
        // follower walks afresh anyway.
        s.missed = false;
    }
    let _ = ready.send(());
    let mut stream = std::pin::pin!(stream);
    while let Some(next) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        let Ok(msg) = next else {
            lock(&seen).missed = true;
            continue;
        };
        let h = msg.header();
        let (Some(iface), Some(sender), Some(path)) = (h.interface(), h.sender(), h.path()) else {
            continue;
        };
        let Some(kind) = iface.as_str().strip_prefix(EVENT_PREFIX) else {
            continue;
        };
        // The caret and selection move as people type; they change nothing
        // the bridge reads.
        let member = h
            .member()
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        if kind == "Object" && matches!(member.as_str(), "TextCaretMoved" | "TextSelectionChanged")
        {
            continue;
        }
        let mut s = lock(&seen);
        if s.dirty.len() >= MAX_DIRTY {
            s.missed = true;
            s.dirty.clear();
        }
        if !s.missed {
            s.dirty.insert(NodeRef {
                bus: sender.to_string(),
                path: path.to_string(),
            });
        }
    }
    let mut s = lock(&seen);
    s.running = false;
    s.missed = true;
}

async fn pid_of(conn: &Connection, bus: &str) -> Option<i32> {
    let m = call(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetConnectionUnixProcessID",
        &(bus,),
    )
    .await
    .ok()?;
    let pid: u32 = m.body().deserialize().ok()?;
    i32::try_from(pid).ok()
}

impl AtspiRead for ZbusAtspi {
    fn raw(&mut self, n: &NodeRef) -> Option<Raw> {
        if self.out_of_time() {
            return None;
        }
        let conn = self.conn.clone();
        self.rt
            .block_on(read_raw(&conn, n, self.detail, &mut self.secure))
    }

    fn app_roots(&mut self) -> Option<Vec<AtspiApp>> {
        let conn = self.conn.clone();
        self.rt.block_on(async move {
            let m = call(
                &conn,
                REGISTRY_BUS,
                REGISTRY_ROOT,
                IFACE_ACCESSIBLE,
                "GetChildren",
                &(),
            )
            .await
            .ok()?;
            let kids: Vec<(String, OwnedObjectPath)> = m.body().deserialize().ok()?;
            let mut apps = Vec::new();
            for (bus, path) in kids {
                let root = NodeRef {
                    bus: bus.clone(),
                    path: path.to_string(),
                };
                // An app that won't say its name is left out: it can't be read.
                let Ok(name) = property_string(&conn, &root, IFACE_ACCESSIBLE, "Name").await else {
                    continue;
                };
                let pid = pid_of(&conn, &bus).await;
                apps.push(AtspiApp { root, name, pid });
            }
            Some(apps)
        })
    }

    fn insert_text(&mut self, n: &NodeRef, text: &str) -> Result<(), String> {
        let conn = self.conn.clone();
        self.rt.block_on(async move {
            let at = {
                let m = call(
                    &conn,
                    &n.bus,
                    &n.path,
                    IFACE_PROPERTIES,
                    "Get",
                    &(IFACE_TEXT, "CaretOffset"),
                )
                .await
                .map_err(|_| "caret position not known".to_string())?;
                let v: OwnedVariant = m
                    .body()
                    .deserialize()
                    .map_err(|_| "caret position not known".to_string())?;
                i32::try_from(v).map_err(|_| "caret position not known".to_string())?
            };
            let chars =
                i32::try_from(text.chars().count()).map_err(|_| "text too long".to_string())?;
            let m = call(
                &conn,
                &n.bus,
                &n.path,
                IFACE_EDITABLE,
                "InsertText",
                &(at, text, chars),
            )
            .await
            .map_err(|_| "InsertText failed".to_string())?;
            let ok: bool = m
                .body()
                .deserialize()
                .map_err(|_| "InsertText failed".to_string())?;
            if ok {
                Ok(())
            } else {
                Err("the object refused the text".into())
            }
        })
    }

    fn begin_read(&mut self) {
        self.read_started = Some(Instant::now());
    }

    fn set_detail(&mut self, on: bool) {
        self.detail = on;
        let stopped = self.follower.as_ref().is_some_and(|f| f.task.is_finished());
        if on && (self.follower.is_none() || stopped) {
            let seen = Arc::new(Mutex::new(Followed {
                missed: true,
                ..Followed::default()
            }));
            let (ready, started) = tokio::sync::oneshot::channel();
            let task = self
                .rt
                .spawn(follow(self.conn.clone(), seen.clone(), ready));
            // Subscribed before the walk, so nothing it reads can change
            // unseen; a follower slower than this is caught by the next
            // read's fresh walk (it says it missed).
            let _ = self
                .rt
                .block_on(tokio::time::timeout(CALL_TIMEOUT, started));
            self.follower = Some(Follower { seen, task });
        }
    }

    fn now(&mut self, n: &NodeRef, wait: Duration) -> Result<Raw, CallMiss> {
        let conn = self.conn.clone();
        let read = read_now(&conn, n, &mut self.secure);
        // The whole look within the invoke's own time.
        self.rt
            .block_on(tokio::time::timeout(wait, read))
            .unwrap_or(Err(CallMiss::Timeout))
    }

    fn ancestors(&mut self, n: &NodeRef, wait: Duration) -> Result<Vec<NodeRef>, CallMiss> {
        let conn = self.conn.clone();
        self.rt
            .block_on(tokio::time::timeout(wait, parents_of(&conn, n)))
            .unwrap_or(Err(CallMiss::Timeout))
    }

    fn do_action(&mut self, n: &NodeRef, index: i32, wait: Duration) -> Result<bool, CallMiss> {
        let conn = self.conn.clone();
        self.rt.block_on(act_call(
            &conn,
            n,
            IFACE_ACTION,
            "DoAction",
            &(index,),
            wait,
        ))
    }

    fn set_text(&mut self, n: &NodeRef, text: &str, wait: Duration) -> Result<bool, CallMiss> {
        let conn = self.conn.clone();
        self.rt.block_on(act_call(
            &conn,
            n,
            IFACE_EDITABLE,
            "SetTextContents",
            &(text,),
            wait,
        ))
    }

    fn set_number(&mut self, n: &NodeRef, v: f64, wait: Duration) -> Result<bool, CallMiss> {
        let conn = self.conn.clone();
        let body = (IFACE_VALUE, "CurrentValue", Variant::from(v));
        self.rt
            .block_on(act_call(&conn, n, IFACE_PROPERTIES, "Set", &body, wait))
    }

    fn grab_focus(&mut self, n: &NodeRef, wait: Duration) -> Result<bool, CallMiss> {
        let conn = self.conn.clone();
        self.rt
            .block_on(act_call(&conn, n, IFACE_COMPONENT, "GrabFocus", &(), wait))
    }

    fn changes(&mut self) -> Changes {
        let Some(f) = &self.follower else {
            return Changes::Unknown;
        };
        let mut s = f.seen.lock().unwrap_or_else(|e| e.into_inner());
        let dirty = std::mem::take(&mut s.dirty);
        if !s.running || std::mem::take(&mut s.missed) {
            return Changes::Unknown;
        }
        Changes::Since(dirty)
    }

    fn stop_following(&mut self) {
        if let Some(f) = self.follower.take() {
            f.task.abort();
            let conn = self.conn.clone();
            self.rt.block_on(async move {
                for event in FOLLOWED_EVENTS {
                    let _ = call(
                        &conn,
                        REGISTRY_BUS,
                        REGISTRY_PATH,
                        IFACE_REGISTRY,
                        "DeregisterEvent",
                        &(event,),
                    )
                    .await;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_table_names_the_roles_the_helper_translates() {
        assert_eq!(ROLE_NAMES[23], "frame");
        assert_eq!(ROLE_NAMES[40], "password text");
        assert_eq!(ROLE_NAMES[43], "button");
        assert_eq!(ROLE_NAMES[61], "text");
        assert_eq!(ROLE_NAMES[95], "document web");
        assert_eq!(ROLE_NAMES[130], "switch");
    }

    #[test]
    fn state_table_names_the_bits_the_bridge_reads() {
        let bit = |name: &str| {
            STATE_NAMES
                .iter()
                .find(|(_, n)| *n == name)
                .map(|(b, _)| *b)
        };
        assert_eq!(bit("busy"), Some(3));
        assert_eq!(bit("expanded"), Some(10));
        assert_eq!(bit("selected"), Some(23));
        assert_eq!(bit("required"), Some(33));
        assert_eq!(bit("invalid entry"), Some(36));
    }

    #[test]
    fn state_bits_become_names() {
        // ENABLED (8) and DEFAULT (39: second word, bit 7)
        let bits = [1u32 << 8, 1u32 << 7];
        assert_eq!(
            state_names(&bits),
            vec!["enabled".to_string(), "default".to_string()]
        );
        assert!(state_names(&[]).is_empty());
    }
}
