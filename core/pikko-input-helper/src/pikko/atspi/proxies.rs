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
//! Speed: an object takes 5 calls (8 or more in a detailed read). They go
//! out together, not one after another, and `raw_many` reads up to
//! `IN_FLIGHT` objects at once, so a 200-row list costs a few dozen round
//! trips instead of thousands (Task 8's bench: 5.6 s, one call at a time).
//!
//! Task 41: the actions the PAP bridge's named actions use (`DoAction`,
//! `SetTextContents`, `Value.CurrentValue`, `GrabFocus`), each within the
//! invoke's own timeout. What changed between reads comes from the object
//! events the reader listens to while a session reads (`set_listening`).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::Poll;
use std::time::{Duration, Instant};

use pikko_agent::computer::{HelperError, Rect};
use zbus::export::futures_core::Stream;
use zbus::{Connection, Message, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

use super::{
    AtspiApp, AtspiRead, CallMiss, Changes, Drawn, Fresh, MAX_DRAWN_WORDS, MAX_OWN_TEXT_CHARS,
    NodeRef, Raw, SecureMemory, hidden_by_attrs, is_document_role, may_read_text, own_text_pieces,
    reads_words, words_of,
};

pub const CALL_TIMEOUT: Duration = Duration::from_millis(300);
pub const READ_BUDGET: Duration = Duration::from_secs(3);
/// Most objects `raw_many` asks about at once.
pub const IN_FLIGHT: usize = 64;
/// The AT-SPI object events (state, children, name, text, bounds...).
const EVENT_RULE: &str = "type='signal',interface='org.a11y.atspi.Event.Object'";
/// Most events held between two reads. A full queue holds back what comes
/// after it until we take them: `app_roots` takes them as it waits.
const EVENT_QUEUE: usize = 1 << 16;
const REGISTRY_PATH: &str = "/org/a11y/atspi/registry";
const IFACE_REGISTRY: &str = "org.a11y.atspi.Registry";
const IFACE_APPLICATION: &str = "org.a11y.atspi.Application";

const REGISTRY_BUS: &str = "org.a11y.atspi.Registry";
const REGISTRY_ROOT: &str = "/org/a11y/atspi/accessible/root";
const IFACE_ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const IFACE_COMPONENT: &str = "org.a11y.atspi.Component";
const IFACE_EDITABLE: &str = "org.a11y.atspi.EditableText";
const IFACE_TEXT: &str = "org.a11y.atspi.Text";
const IFACE_ACTION: &str = "org.a11y.atspi.Action";
const IFACE_VALUE: &str = "org.a11y.atspi.Value";
const IFACE_DOCUMENT: &str = "org.a11y.atspi.Document";
/// At most this many characters of one object's text are read, so the value
/// stays within the PAP mirror's per-node limit (4 bytes a character at most).
const MAX_TEXT_CHARS: i32 = (pap_tree::MAX_VALUE_BYTES / 4) as i32;
/// How many children (and then grandchildren) of a text field are looked at
/// for a password field inside it before its text is read.
const WRAPPED_CHILDREN: usize = 8;
const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// `Component.GetExtents` coord type WINDOW.
const COORD_WINDOW: u32 = 1;
/// Coord type SCREEN, for the hit test: Firefox answers
/// `GetAccessibleAtPoint` in WINDOW coordinates with the document alone, in
/// SCREEN ones with what is really there (seen on 153 ESR, Task 44f).
/// Extents and point are asked in the same frame.
const COORD_SCREEN: u32 = 0;
/// At most this much of a button's visible text is read (Task 44f).
const MAX_SHOWN_CHARS: i32 = 512;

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
    /// The apps' object events, while a session reads (`set_listening`).
    events: Option<Listener>,
    /// Most events held between two reads (`EVENT_QUEUE`; tests set less).
    event_queue: usize,
    /// Per app: GTK 4, whose tree and events don't depend on the
    /// accessibility switch the helper turns on only for a read (R16).
    steady: HashMap<String, bool>,
    /// Password fields seen so far (Task 41).
    secure: SecureMemory,
}

impl ZbusAtspi {
    pub fn connect() -> Result<ZbusAtspi, HelperError> {
        let fail = |what: &str, e: &dyn std::fmt::Display| {
            HelperError::Failed(format!("AT-SPI: {what}: {e}"))
        };
        // On the calling thread: a reply wakes only the thread waiting for
        // it, not a worker that then wakes it.
        let rt = tokio::runtime::Builder::new_current_thread()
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
            events: None,
            event_queue: EVENT_QUEUE,
            steady: HashMap::new(),
            secure: SecureMemory::default(),
        })
    }

    /// Holds at most `n` events between reads (the rig's test of a full
    /// queue).
    pub fn with_event_queue(mut self, n: usize) -> Self {
        self.event_queue = n.max(1);
        self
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
    body!((i32, i32, u32));
    body!((i32, bool));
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
    known: &SecureMemory,
) -> Option<()> {
    // Asked together: one round trip, not four.
    let (description, accessible_id, interfaces, tag) = tokio::join!(
        property_string(conn, n, IFACE_ACCESSIBLE, "Description"),
        property_string(conn, n, IFACE_ACCESSIBLE, "AccessibleId"),
        call(
            conn,
            &n.bus,
            &n.path,
            IFACE_ACCESSIBLE,
            "GetInterfaces",
            &(),
        ),
        tag_of(conn, n),
    );
    raw.description = optional(description)?.unwrap_or_default();
    optional(tag)?.unwrap_or_default().fill(raw);
    raw.accessible_id = optional(accessible_id)?.filter(|s| !s.is_empty());
    let interfaces: Vec<String> = optional(interfaces)?
        .and_then(|m| m.body().deserialize().ok())
        .unwrap_or_default();
    let has = |i: &str| interfaces.iter().any(|x| x == i);
    raw.editable_text = has(IFACE_EDITABLE);
    // A browser's page: its address, for its site (Task 44a). It stays in
    // the helper.
    if is_document_role(&raw.role) && has(IFACE_DOCUMENT) {
        raw.doc_url = optional(doc_attributes(conn, n, CALL_TIMEOUT).await)?.flatten();
    }
    // A field that ever was a password is one still (Task 41).
    known.mark(n, raw);
    let (actions, value) = tokio::join!(
        async {
            if has(IFACE_ACTION) {
                Some(action_names(conn, n).await)
            } else {
                None
            }
        },
        async {
            if has(IFACE_VALUE) {
                Some(property(conn, n, IFACE_VALUE, "CurrentValue").await)
            } else {
                None
            }
        },
    );
    if let Some(actions) = actions {
        raw.actions = optional(actions)?.unwrap_or_default();
    }
    if let Some(value) = value {
        raw.current_value = optional(value)?
            .and_then(|v| f64::try_from(v).ok())
            .filter(|x| x.is_finite());
    }
    // A button's own visible text, to compare with its name (Task 44f,
    // ADR-0044): what a person sees on it.
    if has(IFACE_TEXT)
        && matches!(
            raw.role.as_str(),
            "push button" | "toggle button" | "button" | "push button menu"
        )
    {
        let count = optional(property(conn, n, IFACE_TEXT, "CharacterCount").await)?
            .and_then(|v| i32::try_from(v).ok());
        raw.shown = match count {
            Some(0) => Some(String::new()),
            Some(c) if c > 0 => optional(
                call(
                    conn,
                    &n.bus,
                    &n.path,
                    IFACE_TEXT,
                    "GetText",
                    &(0i32, c.min(MAX_SHOWN_CHARS)),
                )
                .await,
            )?
            .and_then(|m| m.body().deserialize::<String>().ok()),
            _ => None,
        };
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
            known.mark(n, raw);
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
                    known.mark(n, raw);
                    if !may_read_text(&raw.role, &raw.states) {
                        raw.value = None;
                    }
                }
                None => raw.value = None,
            }
        }
    } else if has(IFACE_TEXT) && reads_words(&raw.role, &raw.name, &raw.states) {
        // A paragraph's words (to the end: -1), cut as a field's are.
        raw.value =
            optional(call(conn, &n.bus, &n.path, IFACE_TEXT, "GetText", &(0i32, -1i32)).await)?
                .and_then(|m| m.body().deserialize::<String>().ok())
                .map(|t| t.chars().take(MAX_TEXT_CHARS as usize).collect::<String>())
                .as_deref()
                .and_then(words_of);
    }
    Some(())
}

/// What `Accessible.GetAttributes` says of a page's element.
#[derive(Debug, Default)]
struct Attrs {
    tag: Option<String>,
    text_input: bool,
    input_type: Option<String>,
    placeholder: Option<String>,
    autocomplete: Option<String>,
    page_role: bool,
}

impl Attrs {
    fn fill(self, raw: &mut Raw) {
        raw.tag = self.tag;
        raw.text_input = self.text_input;
        raw.input_type = self.input_type;
        raw.placeholder = self.placeholder;
        raw.autocomplete = self.autocomplete;
        raw.page_role = self.page_role;
    }
}

/// At most this many characters of an attribute are kept.
const MAX_ATTR_CHARS: usize = 512;

/// The object's action names. `Action.GetActions` should give each
/// action's name, but Firefox answers `;;` for every field there (seen with
/// Firefox 153 ESR: one action, `(";;", ";;", ";;")`, while `GetName(0)` is
/// `press`), so a Firefox button would seem to offer nothing to press: a
/// name with no letter in it is asked again by its index with
/// `Action.GetName`. Unknown names map to no verb.
async fn action_names(conn: &Connection, n: &NodeRef) -> Result<Vec<String>, Miss> {
    let all: Vec<(String, String, String)> =
        call(conn, &n.bus, &n.path, IFACE_ACTION, "GetActions", &())
            .await?
            .body()
            .deserialize()
            .unwrap_or_default();
    let mut out = Vec::with_capacity(all.len());
    for (i, (name, _, _)) in all.into_iter().enumerate() {
        if name.chars().any(char::is_alphabetic) {
            out.push(name);
            continue;
        }
        let index = i32::try_from(i).unwrap_or(i32::MAX);
        let plain = match call(conn, &n.bus, &n.path, IFACE_ACTION, "GetName", &(index,)).await {
            Ok(m) => m.body().deserialize::<String>().unwrap_or_default(),
            Err(Miss::Timeout) => return Err(Miss::Timeout),
            Err(Miss::Error) => String::new(),
        };
        out.push(plain);
    }
    Ok(out)
}

/// An element's tag from `Accessible.GetAttributes` (`tag`), as a browser
/// gives it for a page's elements (None when there is none), what its
/// field says it is for, and whether the page gave it a role.
async fn tag_of(conn: &Connection, n: &NodeRef) -> Result<Attrs, Miss> {
    let m = call(
        conn,
        &n.bus,
        &n.path,
        IFACE_ACCESSIBLE,
        "GetAttributes",
        &(),
    )
    .await?;
    let attrs: HashMap<String, String> = m.body().deserialize().map_err(|_| Miss::Error)?;
    let tag = attrs
        .get("tag")
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty());
    let kept = |k: &str| {
        attrs
            .get(k)
            .map(|v| v.chars().take(MAX_ATTR_CHARS).collect::<String>())
            .filter(|v| !v.trim().is_empty())
    };
    // Firefox's own word that an `<input>` takes text (its type: text,
    // email, search…), which no ARIA role sets.
    let input_type = kept("text-input-type");
    Ok(Attrs {
        tag,
        text_input: input_type.is_some(),
        input_type,
        placeholder: kept("placeholder-text").or_else(|| kept("placeholder")),
        autocomplete: kept("autocomplete"),
        // The page's own `role` attribute (Firefox and Chromium both give it).
        page_role: attrs.get("xml-roles").is_some_and(|t| !t.trim().is_empty()),
    })
}

/// An object's words as they are drawn (`AtspiRead::words_drawn`): its own
/// text, cut at its child objects into at most `MAX_TEXT_RUNS` pieces, each
/// cut again where its text attributes change (`Text.GetAttributeRun`),
/// hidden where they say so ([`hidden_by_attrs`]), and each word with its
/// own box in the window (`Text.GetRangeExtents`): at most
/// `MAX_DRAWN_WORDS` words; the rest aren't read.
async fn words_drawn(conn: &Connection, n: &NodeRef) -> Result<Vec<Drawn>, Miss> {
    let count = i32::try_from(property(conn, n, IFACE_TEXT, "CharacterCount").await?)
        .map_err(|_| Miss::Error)?;
    if count <= 0 {
        return Ok(Vec::new());
    }
    let text: String = call(
        conn,
        &n.bus,
        &n.path,
        IFACE_TEXT,
        "GetText",
        &(0i32, count.min(MAX_OWN_TEXT_CHARS)),
    )
    .await?
    .body()
    .deserialize()
    .map_err(|_| Miss::Error)?;
    let chars: Vec<char> = text.chars().collect();
    // (start, end, piece, hidden): each piece cut at its attribute runs.
    let mut runs: Vec<(i32, i32, usize, bool)> = Vec::new();
    for (piece, (start, end, _)) in own_text_pieces(&text).into_iter().enumerate() {
        let mut at = start;
        while at < end && runs.len() < MAX_DRAWN_WORDS {
            let (attrs, _, run_end): (HashMap<String, String>, i32, i32) = call(
                conn,
                &n.bus,
                &n.path,
                IFACE_TEXT,
                "GetAttributeRun",
                &(at, true),
            )
            .await?
            .body()
            .deserialize()
            .map_err(|_| Miss::Error)?;
            let stop = run_end.clamp(at + 1, end);
            runs.push((at, stop, piece, hidden_by_attrs(&attrs)));
            at = stop;
        }
    }
    // Each run's words: (start, end, piece, hidden).
    let mut words: Vec<(i32, i32, usize, bool)> = Vec::new();
    for (start, end, piece, hidden) in runs {
        let mut word: Option<i32> = None;
        for at in start..=end {
            let blank = at == end
                || usize::try_from(at)
                    .ok()
                    .and_then(|i| chars.get(i))
                    .is_none_or(|c| c.is_whitespace());
            match (word, blank) {
                (None, false) => word = Some(at),
                (Some(w), true) => {
                    words.push((w, at, piece, hidden));
                    word = None;
                }
                _ => {}
            }
        }
    }
    words.truncate(MAX_DRAWN_WORDS);
    let boxes = join_all(
        words
            .iter()
            .map(|(start, end, _, _)| async move {
                let m = call(
                    conn,
                    &n.bus,
                    &n.path,
                    IFACE_TEXT,
                    "GetRangeExtents",
                    &(*start, *end, COORD_WINDOW),
                )
                .await
                .ok()?;
                let (x, y, w, h) = m.body().deserialize::<(i32, i32, i32, i32)>().ok()?;
                Some(Rect {
                    x: f64::from(x),
                    y: f64::from(y),
                    width: f64::from(w),
                    height: f64::from(h),
                })
            })
            .collect(),
    )
    .await;
    Ok(words
        .into_iter()
        .zip(boxes)
        .map(|((start, end, piece, hidden), rect)| Drawn {
            text: chars[start as usize..end as usize].iter().collect(),
            rect,
            hidden,
            piece,
        })
        .collect())
}

/// A document's address from `Document.GetAttributes`: Firefox names it
/// `DocURL`, Chromium and WebKit `URI`. None when it gives neither.
async fn doc_attributes(
    conn: &Connection,
    n: &NodeRef,
    wait: Duration,
) -> Result<Option<String>, Miss> {
    let m = call_within(
        conn,
        (n.bus.as_str(), n.path.as_str()),
        IFACE_DOCUMENT,
        "GetAttributes",
        &(),
        wait,
    )
    .await?;
    let attrs: HashMap<String, String> = m.body().deserialize().map_err(|_| Miss::Error)?;
    Ok(["DocURL", "URI"]
        .iter()
        .find_map(|k| attrs.get(*k).filter(|v| !v.is_empty()).cloned()))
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
    known: &SecureMemory,
) -> Option<Raw> {
    // The five calls go out together: one round trip, not five.
    let window_coords = (COORD_WINDOW,);
    let (name, role, bits, kids, extents) = tokio::join!(
        property_string(conn, n, IFACE_ACCESSIBLE, "Name"),
        read_role(conn, n),
        read_state_bits(conn, n),
        call(conn, &n.bus, &n.path, IFACE_ACCESSIBLE, "GetChildren", &()),
        call(
            conn,
            &n.bus,
            &n.path,
            IFACE_COMPONENT,
            "GetExtents",
            &window_coords,
        ),
    );
    let name = name.ok()?;
    let role = role?;
    let bits = bits?;
    let kids: Vec<(String, OwnedObjectPath)> = kids.ok()?.body().deserialize().ok()?;
    // No Component interface is normal (a label may not have one); a timeout
    // is a miss of the whole object.
    let rel_extents = match extents {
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
        read_detail(conn, n, &mut raw, known).await?;
    } else {
        known.mark(n, &mut raw);
    }
    Some(raw)
}

/// An object's role, states and extents now (`AtspiRead::refresh_many`):
/// three calls, together. None if it didn't answer in time.
async fn read_fresh(conn: &Connection, n: &NodeRef) -> Option<Fresh> {
    let window_coords = (COORD_WINDOW,);
    let (role, bits, extents) = tokio::join!(
        read_role(conn, n),
        read_state_bits(conn, n),
        call(
            conn,
            &n.bus,
            &n.path,
            IFACE_COMPONENT,
            "GetExtents",
            &window_coords,
        ),
    );
    let (role, bits) = (role?, bits?);
    let rel_extents = match extents {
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
    Some(Fresh {
        role,
        states: state_names(&bits),
        rel_extents,
    })
}

/// Whether the app at `root` is GTK 4 (`Application.ToolkitName` "GTK",
/// `Version` 4.x). None if it didn't say.
async fn gtk4(conn: &Connection, root: &NodeRef) -> Option<bool> {
    let (name, version) = tokio::join!(
        property_string(conn, root, IFACE_APPLICATION, "ToolkitName"),
        property_string(conn, root, IFACE_APPLICATION, "Version"),
    );
    Some(name.ok()? == "GTK" && version.ok()?.starts_with("4."))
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
    tag_of(conn, n).await.unwrap_or_default().fill(&mut raw);
    if has(IFACE_ACTION) {
        raw.actions = action_names(conn, n).await?;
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

/// A field's text now (`AtspiRead::text_now`).
async fn text_now(conn: &Connection, n: &NodeRef) -> Result<Option<String>, CallMiss> {
    let count = property(conn, n, IFACE_TEXT, "CharacterCount").await?;
    let count = i32::try_from(count).map_err(|_| CallMiss::Error)?;
    if count <= 0 {
        return Ok(Some(String::new()));
    }
    let m = call(
        conn,
        &n.bus,
        &n.path,
        IFACE_TEXT,
        "GetText",
        &(0i32, count.min(MAX_TEXT_CHARS)),
    )
    .await?;
    Ok(m.body().deserialize::<String>().ok())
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

/// Remembers what a read found secure (`SecureMemory::check`), and drops a
/// text read alongside a field known as a password in the same batch.
fn remember_secure(secure: &mut SecureMemory, n: &NodeRef, raw: &mut Raw) {
    secure.check(n, raw);
    if !(may_read_text(&raw.role, &raw.states) || reads_words(&raw.role, &raw.name, &raw.states)) {
        raw.value = None;
    }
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
        let mut raw = self
            .rt
            .block_on(read_raw(&conn, n, self.detail, &self.secure));
        if let Some(raw) = raw.as_mut() {
            remember_secure(&mut self.secure, n, raw);
        }
        raw
    }

    /// Up to `IN_FLIGHT` objects at once, each one's calls together. The
    /// read's time budget is looked at before each batch.
    fn raw_many(&mut self, ns: &[NodeRef]) -> Vec<Option<Raw>> {
        let mut out: Vec<Option<Raw>> = Vec::with_capacity(ns.len());
        for chunk in ns.chunks(IN_FLIGHT) {
            if self.out_of_time() {
                out.resize(ns.len(), None);
                break;
            }
            let (conn, detail) = (self.conn.clone(), self.detail);
            let known = &self.secure;
            let mut got = self.rt.block_on(join_all(
                chunk
                    .iter()
                    .map(|n| read_raw(&conn, n, detail, known))
                    .collect(),
            ));
            for (n, raw) in chunk.iter().zip(got.iter_mut()) {
                if let Some(raw) = raw.as_mut() {
                    remember_secure(&mut self.secure, n, raw);
                }
            }
            out.extend(got);
        }
        out
    }

    /// The events since the last call, all in by now: `app_roots` asked
    /// every app something, and an app's answer comes after the events it
    /// sent before it. Apps are trusted when they are GTK 4 and have sent at
    /// least one event since we listen.
    fn changes(&mut self) -> Changes {
        let ZbusAtspi {
            rt, events, steady, ..
        } = self;
        let Some(l) = events.as_mut() else {
            return Changes::Unknown;
        };
        rt.block_on(l.drain());
        let objects = std::mem::take(&mut l.seen.objects);
        let lost = std::mem::take(&mut l.seen.lost);
        if l.seen.closed {
            *events = None;
            return Changes::Unknown;
        }
        if lost {
            return Changes::Unknown;
        }
        let steady = steady
            .iter()
            .filter(|(bus, gtk4)| **gtk4 && l.seen.heard.contains(*bus))
            .map(|(bus, _)| bus.clone())
            .collect();
        Changes::Known { objects, steady }
    }

    fn set_listening(&mut self, on: bool) {
        if on && self.events.is_none() {
            let conn = self.conn.clone();
            let queue = self.event_queue;
            self.events = self
                .rt
                .block_on(subscribe(&conn, queue))
                .map(|stream| Listener {
                    stream,
                    seen: Seen {
                        heard: HashSet::new(),
                        objects: HashSet::new(),
                        // Nothing is known of what changed before now.
                        lost: true,
                        closed: false,
                    },
                });
        } else if !on && let Some(l) = self.events.take() {
            drop(l);
            let conn = self.conn.clone();
            let args = ("object:",);
            // The timer is made inside the reader's own runtime.
            let _ = self.rt.block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(1),
                    conn.call_method(
                        Some(REGISTRY_BUS),
                        REGISTRY_PATH,
                        Some(IFACE_REGISTRY),
                        "DeregisterEvent",
                        &args,
                    ),
                )
                .await
            });
        }
    }

    fn refresh_many(&mut self, ns: &[NodeRef]) -> Vec<Option<Fresh>> {
        let mut out: Vec<Option<Fresh>> = Vec::with_capacity(ns.len());
        for chunk in ns.chunks(IN_FLIGHT) {
            if self.out_of_time() {
                out.resize(ns.len(), None);
                break;
            }
            let conn = self.conn.clone();
            let got = self.rt.block_on(join_all(
                chunk.iter().map(|n| read_fresh(&conn, n)).collect(),
            ));
            out.extend(got);
        }
        out
    }

    fn app_roots(&mut self) -> Option<Vec<AtspiApp>> {
        // The events queued while idle are taken as the registry answers,
        // so a full queue never holds back the answers behind it.
        let ZbusAtspi {
            rt, conn, events, ..
        } = self;
        let work = roots(conn.clone());
        let apps = rt.block_on(async {
            let Some(l) = events.as_mut() else {
                return work.await;
            };
            tokio::pin!(work);
            loop {
                if l.seen.closed {
                    break (&mut work).await;
                }
                let (stream, seen) = (&mut l.stream, &mut l.seen);
                tokio::select! {
                    biased;
                    r = &mut work => break r,
                    m = next_event(stream) => {
                        seen.note(m);
                    }
                }
            }
        })?;
        // Each app's toolkit, once: GTK 4's events can be trusted.
        let new: Vec<NodeRef> = apps
            .iter()
            .filter(|a| !self.steady.contains_key(&a.root.bus))
            .map(|a| a.root.clone())
            .collect();
        if self.events.is_some() && !new.is_empty() {
            let conn = self.conn.clone();
            let found = self
                .rt
                .block_on(join_all(new.iter().map(|root| gtk4(&conn, root)).collect()));
            for (root, gtk4) in new.into_iter().zip(found) {
                self.steady.insert(root.bus, gtk4.unwrap_or(false));
            }
        }
        Some(apps)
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

    fn extents(&mut self, n: &NodeRef, wait: Duration) -> Result<Option<Rect>, CallMiss> {
        let conn = self.conn.clone();
        let m = self.rt.block_on(call_within(
            &conn,
            (n.bus.as_str(), n.path.as_str()),
            IFACE_COMPONENT,
            "GetExtents",
            &(COORD_SCREEN,),
            wait,
        ))?;
        Ok(m.body()
            .deserialize::<(i32, i32, i32, i32)>()
            .ok()
            .filter(|(_, _, w, h)| *w > 0 && *h > 0)
            .map(|(x, y, w, h)| Rect {
                x: f64::from(x),
                y: f64::from(y),
                width: f64::from(w),
                height: f64::from(h),
            }))
    }

    fn at_point(
        &mut self,
        n: &NodeRef,
        x: i32,
        y: i32,
        wait: Duration,
    ) -> Result<Option<NodeRef>, CallMiss> {
        let conn = self.conn.clone();
        let m = self.rt.block_on(call_within(
            &conn,
            (n.bus.as_str(), n.path.as_str()),
            IFACE_COMPONENT,
            "GetAccessibleAtPoint",
            &(x, y, COORD_SCREEN),
            wait,
        ))?;
        let (bus, path): (String, OwnedObjectPath) =
            m.body().deserialize().map_err(|_| CallMiss::Error)?;
        // The null object: nothing there.
        if path.as_str() == "/org/a11y/atspi/null" || bus.is_empty() {
            return Ok(None);
        }
        Ok(Some(NodeRef {
            bus,
            path: path.to_string(),
        }))
    }

    fn doc_url(&mut self, n: &NodeRef, wait: Duration) -> Result<Option<String>, CallMiss> {
        let conn = self.conn.clone();
        self.rt
            .block_on(doc_attributes(&conn, n, wait))
            .map_err(CallMiss::from)
    }

    fn remember_secure(&mut self, n: &NodeRef, raw: &Raw) {
        self.secure.remember(n, raw);
    }

    fn words_drawn(&mut self, n: &NodeRef, wait: Duration) -> Result<Vec<Drawn>, CallMiss> {
        let conn = self.conn.clone();
        match self
            .rt
            .block_on(tokio::time::timeout(wait, words_drawn(&conn, n)))
        {
            Ok(r) => r.map_err(CallMiss::from),
            Err(_) => Err(CallMiss::Timeout),
        }
    }

    fn insert_at(
        &mut self,
        n: &NodeRef,
        at: i32,
        text: &str,
        wait: Duration,
    ) -> Result<bool, CallMiss> {
        let conn = self.conn.clone();
        let chars = i32::try_from(text.chars().count()).map_err(|_| CallMiss::Error)?;
        self.rt.block_on(act_call(
            &conn,
            n,
            IFACE_EDITABLE,
            "InsertText",
            &(at, text, chars),
            wait,
        ))
    }

    fn delete_text(
        &mut self,
        n: &NodeRef,
        start: i32,
        end: i32,
        wait: Duration,
    ) -> Result<bool, CallMiss> {
        let conn = self.conn.clone();
        self.rt.block_on(act_call(
            &conn,
            n,
            IFACE_EDITABLE,
            "DeleteText",
            &(start, end),
            wait,
        ))
    }

    fn text_now(&mut self, n: &NodeRef, wait: Duration) -> Result<Option<String>, CallMiss> {
        let conn = self.conn.clone();
        self.rt
            .block_on(tokio::time::timeout(wait, text_now(&conn, n)))
            .unwrap_or(Err(CallMiss::Timeout))
    }
}

/// The apps' object events since we started listening.
struct Listener {
    stream: MessageStream,
    seen: Seen,
}

/// What the events said.
struct Seen {
    /// The apps (bus names) that sent an event since we listen.
    heard: HashSet<String>,
    /// The objects that said they changed since the last `changes`.
    objects: HashSet<NodeRef>,
    /// Events may have been missed (we just started, or the stream broke):
    /// the next `changes` can't tell.
    lost: bool,
    /// The stream ended.
    closed: bool,
}

impl Seen {
    /// Notes one event; false when the stream has ended.
    fn note(&mut self, m: Option<zbus::Result<Message>>) -> bool {
        match m {
            Some(Ok(m)) => {
                let h = m.header();
                if let (Some(bus), Some(path)) = (h.sender(), h.path()) {
                    self.heard.insert(bus.to_string());
                    self.objects.insert(NodeRef {
                        bus: bus.to_string(),
                        path: path.to_string(),
                    });
                }
                true
            }
            Some(Err(_)) => {
                self.lost = true;
                true
            }
            None => {
                self.lost = true;
                self.closed = true;
                false
            }
        }
    }
}

impl Listener {
    /// Notes every event already queued, without waiting for more.
    async fn drain(&mut self) {
        while !self.seen.closed {
            let stream = &mut self.stream;
            let next =
                std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut *stream).poll_next(cx))).await;
            match next {
                Poll::Ready(m) => {
                    self.seen.note(m);
                }
                Poll::Pending => break,
            }
        }
    }
}

/// The next event, when it comes.
async fn next_event(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
    std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
}

/// Subscribes to the apps' object events and tells the registry someone
/// listens: GTK 4 sends them only while a listener is registered. None if
/// either fails.
async fn subscribe(conn: &Connection, queue: usize) -> Option<MessageStream> {
    let stream = MessageStream::for_match_rule(EVENT_RULE, conn, NonZeroUsize::new(queue))
        .await
        .ok()?;
    // Newer registries take the event, its properties and our name; older
    // ones the event alone.
    let newer_args = ("object:", Vec::<String>::new(), "");
    let older_args = ("object:",);
    let newer = tokio::time::timeout(
        Duration::from_secs(1),
        conn.call_method(
            Some(REGISTRY_BUS),
            REGISTRY_PATH,
            Some(IFACE_REGISTRY),
            "RegisterEvent",
            &newer_args,
        ),
    )
    .await;
    let registered = matches!(newer, Ok(Ok(_)))
        || matches!(
            tokio::time::timeout(
                Duration::from_secs(1),
                conn.call_method(
                    Some(REGISTRY_BUS),
                    REGISTRY_PATH,
                    Some(IFACE_REGISTRY),
                    "RegisterEvent",
                    &older_args,
                ),
            )
            .await,
            Ok(Ok(_))
        );
    registered.then_some(stream)
}

/// The apps on the bus (the registry's children), each with its name and
/// process.
async fn roots(conn: Connection) -> Option<Vec<AtspiApp>> {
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
}

/// Runs `reads` together on this thread and gives their answers in order.
async fn join_all<T, F: Future<Output = Option<T>>>(reads: Vec<F>) -> Vec<Option<T>> {
    let mut reads: Vec<Pin<Box<F>>> = reads.into_iter().map(Box::pin).collect();
    let mut got: Vec<Option<Option<T>>> = reads.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut waiting = false;
        for (read, out) in reads.iter_mut().zip(got.iter_mut()) {
            if out.is_none() {
                match read.as_mut().poll(cx) {
                    Poll::Ready(raw) => *out = Some(raw),
                    Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    got.into_iter().map(Option::flatten).collect()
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
