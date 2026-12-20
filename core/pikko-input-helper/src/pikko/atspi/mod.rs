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
use std::time::Duration;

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
    /// The object has `EditableText`: its text can be set (Task 41).
    pub editable_text: bool,
    /// A document's address as its browser publishes it on the
    /// `Document` interface: `DocURL` (Firefox) or `URI` (Chromium, WebKit).
    /// Read only in a detailed read, only of a document (Task 44a). It
    /// never leaves the helper: only its site does.
    pub doc_url: Option<String>,
    /// The element's own tag (`Accessible.GetAttributes`' `tag`, which
    /// Firefox and Chromium give a page's elements: `button`, `input`, `a`),
    /// read in a detailed read and just before an action: what the page's
    /// own ARIA role can't change (Task 44f).
    pub tag: Option<String>,
    /// Firefox's `text-input-type` attribute was there: an `<input>` that
    /// takes text, by the browser's word, not the page's (Task 44f).
    pub text_input: bool,
    /// What a field says it is for, from `Accessible.GetAttributes`, read
    /// with `tag`: Firefox's `text-input-type` ("password", "email"), the
    /// page's placeholder (`placeholder-text`) and `autocomplete`. Only
    /// for finding a secret field on an outside page; never sent.
    pub input_type: Option<String>,
    pub placeholder: Option<String>,
    pub autocomplete: Option<String>,
    /// The page gave the element a role of its own (`xml-roles`, which
    /// Firefox and Chromium give whenever a page sets `role`): its role is
    /// the page's word, not the browser's.
    pub page_role: bool,
    /// A button's own visible text (`Text.GetText` of a push button), read
    /// in a detailed read: what a person sees on it, to compare with its
    /// name (Task 44f, ADR-0044). None when it has no Text interface.
    pub shown: Option<String>,
}

/// A word of a page's part as it is drawn (`AtspiRead::words_drawn`, Task
/// 44g): its text, its box in the window (as `rel_extents`; None when the
/// app didn't say), whether its text attributes hide it
/// ([`hidden_by_attrs`]), and which piece of the part's text (between its
/// child objects) it is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawn {
    pub text: String,
    pub rect: Option<Rect>,
    pub hidden: bool,
    pub piece: usize,
}

/// At most this many words of one part are read as drawn.
pub const MAX_DRAWN_WORDS: usize = 256;
/// Text drawn smaller than this (in points) is never read.
pub const MIN_FONT_POINTS: f64 = 5.0;
/// Text whose colour stands out from its ground by less than this is
/// never read. (The attributes give no opacity Firefox applies to a part;
/// the picture's check catches that.)
pub const MIN_ATTR_CONTRAST: f64 = 1.5;

/// Whether a run of text is hidden by its text attributes
/// (`Text.GetAttributeRun`, defaults included): `invisible`, a font smaller
/// than [`MIN_FONT_POINTS`], a colour with no opacity, or one too close to
/// its ground (`fg-color` against `bg-color`).
pub fn hidden_by_attrs(attrs: &HashMap<String, String>) -> bool {
    if attrs.get("invisible").is_some_and(|v| v.trim() == "true") {
        return true;
    }
    if let Some(size) = attrs.get("font-size").and_then(|v| font_points(v))
        && size < MIN_FONT_POINTS
    {
        return true;
    }
    let fg = attrs.get("fg-color").and_then(|v| colour(v));
    if fg.is_some_and(|(_, a)| a <= 0.05) {
        return true;
    }
    let bg = attrs.get("bg-color").and_then(|v| colour(v));
    match (fg, bg) {
        (Some((f, _)), Some((b, _))) => contrast(f, b) < MIN_ATTR_CONTRAST,
        _ => false,
    }
}

/// A font size as AT-SPI gives it ("12", "12pt", "16px"), in points.
fn font_points(v: &str) -> Option<f64> {
    let v = v.trim();
    let num: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let n: f64 = num.parse().ok()?;
    let n = if v.ends_with("px") { n * 0.75 } else { n };
    n.is_finite().then_some(n)
}

/// A colour as AT-SPI gives it ("r,g,b", "rgb(r, g, b)", "rgba(r, g, b,
/// a)"), with its opacity (1 unless said).
fn colour(v: &str) -> Option<([u8; 3], f64)> {
    let inner = v
        .trim()
        .trim_start_matches("rgba")
        .trim_start_matches("rgb")
        .trim_matches(|c| c == '(' || c == ')' || c == ' ');
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    let c = |s: &str| s.parse::<f64>().ok().map(|x| x.clamp(0.0, 255.0) as u8);
    let alpha = match parts.get(3) {
        Some(a) => a.parse::<f64>().ok()?,
        None => 1.0,
    };
    Some(([c(parts[0])?, c(parts[1])?, c(parts[2])?], alpha))
}

/// The contrast of two colours (WCAG 2).
fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let lum = |rgb: [u8; 3]| {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
    };
    let (x, y) = (lum(a), lum(b));
    let (hi, lo) = if x > y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

/// At most this many pieces of an object's own text are read.
pub const MAX_TEXT_RUNS: usize = 16;
/// At most this many characters of an object's own text are read.
pub const MAX_OWN_TEXT_CHARS: i32 = 4_000;

/// `text` cut into its pieces between child objects (U+FFFC): each piece's
/// start and end in characters (code points, as AT-SPI counts), without
/// the white space around it, and its text. Empty pieces are left out; at
/// most [`MAX_TEXT_RUNS`].
pub fn own_text_pieces(text: &str) -> Vec<(i32, i32, String)> {
    fn flush(piece: &mut Vec<(i32, char)>, out: &mut Vec<(i32, i32, String)>) {
        let first = piece.iter().position(|(_, c)| !c.is_whitespace());
        let last = piece.iter().rposition(|(_, c)| !c.is_whitespace());
        if let (Some(a), Some(b)) = (first, last) {
            let text: String = piece[a..=b].iter().map(|(_, c)| *c).collect();
            out.push((piece[a].0, piece[b].0 + 1, text));
        }
        piece.clear();
    }
    let mut out = Vec::new();
    let mut piece: Vec<(i32, char)> = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let Ok(at) = i32::try_from(i) else { break };
        if c == '\u{fffc}' {
            flush(&mut piece, &mut out);
        } else {
            piece.push((at, c));
        }
    }
    flush(&mut piece, &mut out);
    out.truncate(MAX_TEXT_RUNS);
    out
}

/// AT-SPI roles of a document whose address is read (Task 44a).
pub fn is_document_role(role: &str) -> bool {
    matches!(role, "document web" | "document frame")
}

/// Why an AT-SPI call gave no answer (Task 41).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallMiss {
    /// It didn't answer in time: what it asked for may still happen.
    Timeout,
    /// It answered with an error (no such object, interface or method):
    /// nothing happened.
    Error,
}

/// The password fields seen this session, so a field stays secure after
/// "show password" turns it into a plain text field, and after it is
/// taken out and put back (Task 41). A field is known by its object, by its
/// app's own id for it, and by its name among its app's text fields; one
/// that was secure once is secure for the reader's life. Being too careful
/// only hides a value; forgetting would read a password.
#[derive(Debug, Default, Clone)]
pub struct SecureMemory {
    refs: HashSet<NodeRef>,
    keys: HashSet<(String, String)>,
}

/// Roles that hold typed text: only those are matched by name.
fn holds_text(role: &str) -> bool {
    matches!(
        role,
        "text" | "entry" | "password text" | "editbar" | "autocomplete" | "spin button"
    )
}

impl SecureMemory {
    fn keys_of(n: &NodeRef, raw: &Raw) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(id) = raw.accessible_id.as_deref().filter(|s| !s.is_empty()) {
            out.push((n.bus.clone(), format!("id:{id}")));
        }
        if holds_text(&raw.role) && !raw.name.trim().is_empty() {
            out.push((n.bus.clone(), format!("name:{}", raw.name)));
        }
        out
    }

    /// Remembers `n` if `raw` is secure; adds the `secure` state to `raw`
    /// if `n` (or a field known by the same id or name) ever was.
    pub fn check(&mut self, n: &NodeRef, raw: &mut Raw) {
        let keys = SecureMemory::keys_of(n, raw);
        if is_secure(&raw.role, &raw.states) {
            self.refs.insert(n.clone());
            self.keys.extend(keys);
        } else if self.refs.contains(n) || keys.iter().any(|k| self.keys.contains(k)) {
            raw.states.push("secure".into());
        }
    }

    /// Remembers `n` (as `raw` was read) as secure, whatever its role and
    /// states say: the bridge found it secure by its words on an outside
    /// page (Task 44g).
    pub fn remember(&mut self, n: &NodeRef, raw: &Raw) {
        self.refs.insert(n.clone());
        self.keys.extend(SecureMemory::keys_of(n, raw));
    }

    /// Adds the `secure` state to `raw` if `n` (or a field known by the
    /// same id or name) ever was, remembering nothing: the real reader reads
    /// many objects at once and remembers after (`check`).
    pub fn mark(&self, n: &NodeRef, raw: &mut Raw) {
        if is_secure(&raw.role, &raw.states) {
            return;
        }
        let keys = SecureMemory::keys_of(n, raw);
        if self.refs.contains(n) || keys.iter().any(|k| self.keys.contains(k)) {
            raw.states.push("secure".into());
        }
    }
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

/// Whether a detailed read takes the object's words from its text: a part
/// of a page whose words are its text, not its name (Firefox names a
/// paragraph nothing; its words are only in its `Text`), that is no field
/// and isn't secure. They are its value, so the text right and the card
/// rule cover them as they cover a field's.
pub fn reads_words(role: &str, name: &str, states: &[String]) -> bool {
    matches!(
        role,
        "paragraph"
            | "section"
            | "heading"
            | "static"
            | "label"
            | "caption"
            | "block quote"
            | "list item"
    ) && name.trim().is_empty()
        && !is_secure(role, states)
        && !states.iter().any(|s| s == "editable")
}

/// Roles whose words are their own text, not their name: on a page, such
/// a part's name on the bus is never sent (Task 44g).
pub fn word_role(role: &str) -> bool {
    matches!(
        role,
        "paragraph"
            | "section"
            | "heading"
            | "static"
            | "label"
            | "caption"
            | "block quote"
            | "list item"
            | "table cell"
            | "table column header"
            | "table row header"
            | "column header"
            | "row header"
            | "description term"
            | "description value"
            | "definition"
    )
}

/// A part's words from its text: without the marks where its children sit
/// (U+FFFC), trimmed; None when nothing is left.
pub fn words_of(text: &str) -> Option<String> {
    let t: String = text.chars().filter(|c| *c != '\u{FFFC}').collect();
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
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

    // Named actions on the bridge (Task 41). A reader that can't do them
    // answers `Error`: nothing happened, and the action falls back as
    // before.

    /// The object as it is now, for the check just before an action: role,
    /// name, states (with `secure` added as a detailed read adds it, and
    /// for a field that ever was a password), action names and
    /// `editable_text`. No text, value or children are read. All of it
    /// within `wait`, or `Timeout`.
    fn now(&mut self, _n: &NodeRef, _wait: Duration) -> Result<Raw, CallMiss> {
        Err(CallMiss::Error)
    }
    /// The object's parents, nearest first, up to its app's root (at most
    /// 64), within `wait`.
    fn ancestors(&mut self, _n: &NodeRef, _wait: Duration) -> Result<Vec<NodeRef>, CallMiss> {
        Err(CallMiss::Error)
    }
    /// `Action.DoAction(index)`, waiting at most `wait`.
    fn do_action(&mut self, _n: &NodeRef, _index: i32, _wait: Duration) -> Result<bool, CallMiss> {
        Err(CallMiss::Error)
    }
    /// `EditableText.SetTextContents(text)`, waiting at most `wait`.
    fn set_text(&mut self, _n: &NodeRef, _text: &str, _wait: Duration) -> Result<bool, CallMiss> {
        Err(CallMiss::Error)
    }
    /// Sets `Value.CurrentValue`, waiting at most `wait`.
    fn set_number(&mut self, _n: &NodeRef, _v: f64, _wait: Duration) -> Result<bool, CallMiss> {
        Err(CallMiss::Error)
    }
    /// `Component.GrabFocus`, waiting at most `wait`.
    fn grab_focus(&mut self, _n: &NodeRef, _wait: Duration) -> Result<bool, CallMiss> {
        Err(CallMiss::Error)
    }
    /// The object's extents now, in window coordinates
    /// (`Component.GetExtents`), within `wait`; None when it has none.
    fn extents(&mut self, _n: &NodeRef, _wait: Duration) -> Result<Option<Rect>, CallMiss> {
        Err(CallMiss::Error)
    }
    /// The object inside `n` at (`x`, `y`) in window coordinates
    /// (`Component.GetAccessibleAtPoint`), within `wait`: what is on top
    /// there. None when nothing is.
    fn at_point(
        &mut self,
        _n: &NodeRef,
        _x: i32,
        _y: i32,
        _wait: Duration,
    ) -> Result<Option<NodeRef>, CallMiss> {
        Err(CallMiss::Error)
    }
    /// A field's text now (`Text.GetText`), within `wait`. Asked only of an
    /// object `may_read_text` allows, as the caller has just seen it.
    fn text_now(&mut self, _n: &NodeRef, _wait: Duration) -> Result<Option<String>, CallMiss> {
        Err(CallMiss::Error)
    }
    /// `EditableText.InsertText(at, text)`, within `wait` (`at` in
    /// characters).
    fn insert_at(
        &mut self,
        _n: &NodeRef,
        _at: i32,
        _text: &str,
        _wait: Duration,
    ) -> Result<bool, CallMiss> {
        Err(CallMiss::Error)
    }
    /// `EditableText.DeleteText(start, end)`, within `wait` (in characters).
    fn delete_text(
        &mut self,
        _n: &NodeRef,
        _start: i32,
        _end: i32,
        _wait: Duration,
    ) -> Result<bool, CallMiss> {
        Err(CallMiss::Error)
    }
    /// A document's address now (`Document.GetAttributes`: `DocURL` or
    /// `URI`), within `wait`; None when it gives none (Task 44a: the check
    /// before an action on a page).
    fn doc_url(&mut self, _n: &NodeRef, _wait: Duration) -> Result<Option<String>, CallMiss> {
        Err(CallMiss::Error)
    }
    /// The bridge found `n` (read as `raw`) secure by its words (Task
    /// 44g): from now on the reader treats it as a field that was a
    /// password (`SecureMemory`), and never reads its text.
    fn remember_secure(&mut self, _n: &NodeRef, _raw: &Raw) {}
    /// A page part's words as they are drawn (Task 44g): its own text cut
    /// at its children and where its text attributes change, each word
    /// with its box, hidden where the attributes say so. Asked only of an
    /// outside page's part that isn't secure, within `wait`.
    fn words_drawn(&mut self, _n: &NodeRef, _wait: Duration) -> Result<Vec<Drawn>, CallMiss> {
        Err(CallMiss::Error)
    }
}

/// How a made-up object answers an action (`FixtureAtspi::answer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureAnswer {
    Yes,
    No,
    Miss(CallMiss),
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
/// current value), `"accessible_id"`, `"actions":[name..]`, on a
/// document, `"doc_url"` (its address, Task 44a), and on a page's element
/// `"tag"`, `"text_input"`, `"input_type"`, `"placeholder"`,
/// `"autocomplete"` and `"drawn":[{"text","extents","attrs","piece"}..]`
/// (its words as drawn, `words_drawn`, Task 44g). Nodes get bus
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
    /// Every action asked for, in order: the call, the object and its
    /// argument ("DoAction" and the index, "SetTextContents" and the text,
    /// "SetCurrentValue" and the number, "GrabFocus").
    pub acted: Vec<(&'static str, NodeRef, String)>,
    answers: HashMap<NodeRef, FixtureAnswer>,
    /// Each node's words as drawn (`"drawn"`), for `words_drawn`.
    drawn: HashMap<NodeRef, Vec<Drawn>>,
    /// Objects that say yes to `SetTextContents` and keep their text.
    keeps_text: HashSet<NodeRef>,
    secure: SecureMemory,
    /// Some events were lost (`miss_events`): the next `changes` can't tell.
    missed: bool,
    /// `at_point` answers with an error (`fail_hit_test`).
    hit_fails: bool,
    /// So many `at_point` calls answer with the node asked of
    /// (`blind_hit_test`).
    hit_blind: u32,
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
        let editable_text = v
            .get("editable_text")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| states.iter().any(|s| s == "editable"));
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
            editable_text,
            doc_url: v.get("doc_url").and_then(Value::as_str).map(str::to_string),
            tag: v.get("tag").and_then(Value::as_str).map(str::to_string),
            text_input: v
                .get("text_input")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            input_type: v
                .get("input_type")
                .and_then(Value::as_str)
                .map(str::to_string),
            placeholder: v
                .get("placeholder")
                .and_then(Value::as_str)
                .map(str::to_string),
            autocomplete: v
                .get("autocomplete")
                .and_then(Value::as_str)
                .map(str::to_string),
            page_role: v.get("page_role").and_then(Value::as_bool).unwrap_or(false),
            shown: v.get("shown").and_then(Value::as_str).map(str::to_string),
        };
        let unanswered = v
            .get("unanswered")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(words) = v.get("drawn").and_then(Value::as_array) {
            let drawn = words
                .iter()
                .map(|w| {
                    let attrs: HashMap<String, String> = w
                        .get("attrs")
                        .and_then(Value::as_object)
                        .map(|o| {
                            o.iter()
                                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                                .collect()
                        })
                        .unwrap_or_default();
                    Drawn {
                        text: w
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        rect: w.get("extents").and_then(rect_of),
                        hidden: hidden_by_attrs(&attrs),
                        piece: w
                            .get("piece")
                            .and_then(Value::as_u64)
                            .and_then(|p| usize::try_from(p).ok())
                            .unwrap_or(0),
                    }
                })
                .collect();
            self.drawn.insert(at.clone(), drawn);
        }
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

    /// Every hit test (`at_point`) answers with an error from now on.
    pub fn fail_hit_test(&mut self) {
        self.hit_fails = true;
    }

    /// The next `calls` hit tests answer with the object asked of, as
    /// Firefox does before it has a page's boxes.
    pub fn blind_hit_test(&mut self, calls: u32) {
        self.hit_blind = calls;
    }

    /// Makes a node stop answering.
    pub fn hang(&mut self, n: &NodeRef) {
        if let Some(f) = self.nodes.get_mut(n) {
            f.unanswered = true;
        }
    }

    /// Adds (or replaces) object `at` as `raw`, a child of nothing until a
    /// parent lists it.
    pub fn put(&mut self, at: &NodeRef, raw: Raw) {
        if !self.nodes.contains_key(at) {
            self.order.push(at.clone());
        }
        self.nodes.insert(
            at.clone(),
            FixtureNode {
                raw,
                unanswered: false,
            },
        );
    }

    /// What node `n` is now, as made up (no detail rules applied).
    pub fn get(&self, n: &NodeRef) -> Option<&Raw> {
        self.nodes.get(n).map(|f| &f.raw)
    }

    /// Some events were lost (a full queue, a dropped connection): the
    /// next `changes` can't tell what changed.
    pub fn miss_events(&mut self) {
        self.missed = true;
    }

    /// How node `n` answers actions from now on (`Yes` unless told).
    pub fn answer(&mut self, n: &NodeRef, a: FixtureAnswer) {
        self.answers.insert(n.clone(), a);
    }

    /// `n` says yes to `SetTextContents` and keeps its text as it was (as
    /// Firefox may with a page's field).
    pub fn keeps_text(&mut self, n: &NodeRef) {
        self.keeps_text.insert(n.clone());
    }

    fn act(&mut self, call: &'static str, n: &NodeRef, arg: String) -> Result<bool, CallMiss> {
        let f = self.nodes.get(n).ok_or(CallMiss::Error)?;
        if f.unanswered {
            return Err(CallMiss::Timeout);
        }
        let answer = self.answers.get(n).copied().unwrap_or(FixtureAnswer::Yes);
        if answer == FixtureAnswer::Miss(CallMiss::Error) {
            return Err(CallMiss::Error);
        }
        // A call that times out may still have been done.
        self.acted.push((call, n.clone(), arg));
        match answer {
            FixtureAnswer::Yes => Ok(true),
            FixtureAnswer::No => Ok(false),
            FixtureAnswer::Miss(m) => Err(m),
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
            raw.editable_text = false;
            raw.doc_url = None;
            raw.tag = None;
            raw.text_input = false;
            raw.input_type = None;
            raw.placeholder = None;
            raw.autocomplete = None;
            raw.shown = None;
            raw.page_role = false;
            self.secure.check(n, &mut raw);
            return Some(raw);
        }
        // A document's address, as the real reader asks a document that
        // has the interface (here: one the fixture gives an address).
        if !is_document_role(&raw.role) {
            raw.doc_url = None;
        } else if raw.doc_url.is_some() {
            self.detail_calls
                .push(("Document.GetAttributes", n.clone()));
        }
        // A field that ever was a password is one still.
        self.secure.check(n, &mut raw);
        // As the real reader does: the text only when it may be read, the
        // other interfaces only when the object has them.
        // As the real reader: a text field around a password field is
        // secure, and its text is never asked for.
        let wraps = may_read_text(&raw.role, &raw.states) && self.wraps_password(n, &raw);
        if wraps {
            raw.states.push("secure".into());
            note_wrapped_password();
            self.secure.check(n, &mut raw);
        }
        if may_read_text(&raw.role, &raw.states) {
            self.detail_calls.push(("Text.GetText", n.clone()));
        } else if reads_words(&raw.role, &raw.name, &raw.states) && raw.value.is_some() {
            self.detail_calls.push(("Text.GetText", n.clone()));
            raw.value = raw.value.as_deref().and_then(words_of);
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
        if !self.listening || std::mem::take(&mut self.missed) {
            self.changed.clear();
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

    fn now(&mut self, n: &NodeRef, _wait: Duration) -> Result<Raw, CallMiss> {
        let f = self.nodes.get(n).ok_or(CallMiss::Error)?;
        if f.unanswered {
            return Err(CallMiss::Timeout);
        }
        let mut raw = f.raw.clone();
        raw.value = None;
        raw.description.clear();
        self.secure.check(n, &mut raw);
        if may_read_text(&raw.role, &raw.states) && self.wraps_password(n, &raw) {
            raw.states.push("secure".into());
            self.secure.check(n, &mut raw);
        }
        self.detail_calls.push(("now", n.clone()));
        Ok(raw)
    }

    fn ancestors(&mut self, n: &NodeRef, _wait: Duration) -> Result<Vec<NodeRef>, CallMiss> {
        if !self.nodes.contains_key(n) {
            return Err(CallMiss::Error);
        }
        let mut out = Vec::new();
        let mut at = n.clone();
        while out.len() < 64 {
            let Some(parent) = self.order.iter().find(|p| {
                self.nodes
                    .get(*p)
                    .is_some_and(|f| f.raw.children.contains(&at))
            }) else {
                break;
            };
            if self.nodes.get(parent).is_some_and(|f| f.unanswered) {
                return Err(CallMiss::Timeout);
            }
            out.push(parent.clone());
            at = parent.clone();
        }
        Ok(out)
    }

    fn do_action(&mut self, n: &NodeRef, index: i32, _wait: Duration) -> Result<bool, CallMiss> {
        let known = self
            .nodes
            .get(n)
            .is_some_and(|f| usize::try_from(index).is_ok_and(|i| i < f.raw.actions.len()));
        if !known {
            return Err(CallMiss::Error);
        }
        self.act("DoAction", n, index.to_string())
    }

    fn set_text(&mut self, n: &NodeRef, text: &str, _wait: Duration) -> Result<bool, CallMiss> {
        if self.nodes.get(n).is_none_or(|f| !f.raw.editable_text) {
            return Err(CallMiss::Error);
        }
        let said = self.act("SetTextContents", n, text.to_string());
        // As a real app: a yes holds the text, unless the fixture says the
        // app keeps it to itself (`keeps_text`).
        if said == Ok(true)
            && !self.keeps_text.contains(n)
            && let Some(f) = self.nodes.get_mut(n)
        {
            f.raw.value = Some(text.to_string());
        }
        said
    }

    fn set_number(&mut self, n: &NodeRef, v: f64, _wait: Duration) -> Result<bool, CallMiss> {
        if self
            .nodes
            .get(n)
            .is_none_or(|f| f.raw.current_value.is_none())
        {
            return Err(CallMiss::Error);
        }
        self.act("SetCurrentValue", n, v.to_string())
    }

    fn grab_focus(&mut self, n: &NodeRef, _wait: Duration) -> Result<bool, CallMiss> {
        self.act("GrabFocus", n, String::new())
    }
    fn extents(&mut self, n: &NodeRef, _wait: Duration) -> Result<Option<Rect>, CallMiss> {
        let f = self.nodes.get(n).ok_or(CallMiss::Error)?;
        if f.unanswered {
            return Err(CallMiss::Timeout);
        }
        Ok(f.raw.rel_extents)
    }
    /// The deepest object under `n` whose extents hold the point, the last
    /// of siblings (drawn on top) first; `n` itself when none of its own
    /// does.
    fn at_point(
        &mut self,
        n: &NodeRef,
        x: i32,
        y: i32,
        _wait: Duration,
    ) -> Result<Option<NodeRef>, CallMiss> {
        if self.hit_fails {
            return Err(CallMiss::Error);
        }
        if self.hit_blind > 0 {
            self.hit_blind -= 1;
            return Ok(Some(n.clone()));
        }
        let (px, py) = (f64::from(x), f64::from(y));
        let holds = |r: &Rect| px >= r.x && px < r.x + r.width && py >= r.y && py < r.y + r.height;
        let mut at = n.clone();
        for _ in 0..64 {
            let Some(f) = self.nodes.get(&at) else { break };
            let next = f.raw.children.iter().rev().find(|c| {
                self.nodes
                    .get(*c)
                    .and_then(|k| k.raw.rel_extents)
                    .is_some_and(|r| holds(&r))
            });
            match next {
                Some(c) => at = c.clone(),
                None => break,
            }
        }
        Ok(Some(at))
    }
    fn insert_at(
        &mut self,
        n: &NodeRef,
        at: i32,
        text: &str,
        _wait: Duration,
    ) -> Result<bool, CallMiss> {
        if self.nodes.get(n).is_none_or(|f| !f.raw.editable_text) {
            return Err(CallMiss::Error);
        }
        let said = self.act("InsertText", n, text.to_string());
        if said == Ok(true)
            && let Some(f) = self.nodes.get_mut(n)
        {
            let old: Vec<char> = f.raw.value.as_deref().unwrap_or("").chars().collect();
            let at = usize::try_from(at).unwrap_or(0).min(old.len());
            let mut new: String = old[..at].iter().collect();
            new.push_str(text);
            new.extend(&old[at..]);
            f.raw.value = Some(new);
        }
        said
    }
    fn delete_text(
        &mut self,
        n: &NodeRef,
        start: i32,
        end: i32,
        _wait: Duration,
    ) -> Result<bool, CallMiss> {
        if self.nodes.get(n).is_none_or(|f| !f.raw.editable_text) {
            return Err(CallMiss::Error);
        }
        let said = self.act("DeleteText", n, format!("{start}..{end}"));
        if said == Ok(true)
            && let Some(f) = self.nodes.get_mut(n)
        {
            let old: Vec<char> = f.raw.value.as_deref().unwrap_or("").chars().collect();
            let a = usize::try_from(start).unwrap_or(0).min(old.len());
            let b = usize::try_from(end).unwrap_or(0).clamp(a, old.len());
            f.raw.value = Some(old[..a].iter().chain(&old[b..]).collect());
        }
        said
    }
    fn text_now(&mut self, n: &NodeRef, _wait: Duration) -> Result<Option<String>, CallMiss> {
        let f = self.nodes.get(n).ok_or(CallMiss::Error)?;
        if f.unanswered {
            return Err(CallMiss::Timeout);
        }
        if !may_read_text(&f.raw.role, &f.raw.states) {
            return Err(CallMiss::Error);
        }
        self.detail_calls.push(("Text.GetText", n.clone()));
        Ok(f.raw.value.clone())
    }
    fn doc_url(&mut self, n: &NodeRef, _wait: Duration) -> Result<Option<String>, CallMiss> {
        let f = self.nodes.get(n).ok_or(CallMiss::Error)?;
        if f.unanswered {
            return Err(CallMiss::Timeout);
        }
        self.detail_calls
            .push(("Document.GetAttributes", n.clone()));
        Ok(f.raw.doc_url.clone())
    }

    fn remember_secure(&mut self, n: &NodeRef, raw: &Raw) {
        self.secure.remember(n, raw);
    }

    fn words_drawn(&mut self, n: &NodeRef, _wait: Duration) -> Result<Vec<Drawn>, CallMiss> {
        let f = self.nodes.get(n).ok_or(CallMiss::Error)?;
        if f.unanswered {
            return Err(CallMiss::Timeout);
        }
        if is_secure(&f.raw.role, &f.raw.states) || self.secure.refs.contains(n) {
            return Err(CallMiss::Error);
        }
        self.detail_calls.push(("Text.GetAttributeRun", n.clone()));
        Ok(self.drawn.get(n).cloned().unwrap_or_default())
    }
}
