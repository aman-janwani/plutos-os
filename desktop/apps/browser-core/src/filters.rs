//! The tracker list's checks (Task 45e). The list is WebKit's content-blocker
//! JSON (the format `UserContentFilterStore` compiles): an array of rules,
//! each `{"trigger": {...}, "action": {...}}`.
//!
//! The check is stricter than WebKit's own parser, and all or nothing:
//! - every key must be one WebKit knows, with the right kind of value, and
//!   every pattern and domain must be ASCII (WebKit reads nothing else);
//! - a tracker list only blocks: an action may block a load, block its
//!   cookies, hide an element, upgrade to https, or undo earlier rules.
//!   Rules that redirect, change headers or notify are refused;
//! - one bad rule refuses the whole list, so a list is never half applied;
//! - the list may hold at most [`MAX_RULES`] rules in [`MAX_FILTER_BYTES`].
//!
//! A list that passes is compiled under [`filter_id`], an id made from its
//! bytes, so a changed list is compiled again and never mixed with the old.

use serde_json::{Map, Value};

/// Most rules in one list (Safari's limit for one content blocker).
pub const MAX_RULES: usize = 150_000;
/// Largest list file read.
pub const MAX_FILTER_BYTES: usize = 32 * 1024 * 1024;

/// Why a list was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterError {
    NotJson,
    NotAList,
    Empty,
    TooMany(usize),
    TooBig,
    /// The rule at `index` (from 0) is not one this browser takes.
    Rule {
        index: usize,
        problem: &'static str,
    },
}

impl std::fmt::Display for FilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FilterError::NotJson => f.write_str("The tracker list isn't JSON."),
            FilterError::NotAList => f.write_str("The tracker list isn't a list of rules."),
            FilterError::Empty => f.write_str("The tracker list has no rules."),
            FilterError::TooMany(n) => {
                write!(
                    f,
                    "The tracker list has {n} rules; at most {MAX_RULES} are read."
                )
            }
            FilterError::TooBig => f.write_str("The tracker list is too big to read."),
            FilterError::Rule { index, problem } => write!(f, "Rule {} {problem}.", index + 1),
        }
    }
}

impl std::error::Error for FilterError {}

const TRIGGER_KEYS: [&str; 13] = [
    "url-filter",
    "url-filter-is-case-sensitive",
    "if-domain",
    "unless-domain",
    "resource-type",
    "load-type",
    "if-top-url",
    "unless-top-url",
    "load-context",
    "if-frame-url",
    "unless-frame-url",
    "request-method",
    "top-url-filter-is-case-sensitive",
];
const RESOURCE_TYPES: [&str; 13] = [
    "document",
    "image",
    "style-sheet",
    "script",
    "font",
    "raw",
    "svg-document",
    "media",
    "popup",
    "ping",
    "fetch",
    "websocket",
    "other",
];
const LOAD_TYPES: [&str; 2] = ["first-party", "third-party"];
const LOAD_CONTEXTS: [&str; 2] = ["top-frame", "child-frame"];
const METHODS: [&str; 7] = ["get", "head", "options", "trace", "put", "delete", "post"];
/// The actions a tracker list may use. `redirect`, `modify-headers` and
/// `notify` are left out on purpose: they change what is sent.
const ACTIONS: [&str; 5] = [
    "block",
    "block-cookies",
    "css-display-none",
    "ignore-previous-rules",
    "make-https",
];

/// Checks `json` as a whole tracker list: the number of rules, or why the
/// whole list is refused.
pub fn validate_filter(json: &str) -> Result<usize, FilterError> {
    if json.len() > MAX_FILTER_BYTES {
        return Err(FilterError::TooBig);
    }
    let value: Value = serde_json::from_str(json).map_err(|_| FilterError::NotJson)?;
    let rules = value.as_array().ok_or(FilterError::NotAList)?;
    if rules.is_empty() {
        return Err(FilterError::Empty);
    }
    if rules.len() > MAX_RULES {
        return Err(FilterError::TooMany(rules.len()));
    }
    for (index, rule) in rules.iter().enumerate() {
        check_rule(rule).map_err(|problem| FilterError::Rule { index, problem })?;
    }
    Ok(rules.len())
}

fn check_rule(rule: &Value) -> Result<(), &'static str> {
    let rule = rule.as_object().ok_or("is not a rule")?;
    if rule.keys().any(|k| k != "trigger" && k != "action") {
        return Err("has a part other than its trigger and action");
    }
    let trigger = rule
        .get("trigger")
        .and_then(Value::as_object)
        .ok_or("has no trigger")?;
    let action = rule
        .get("action")
        .and_then(Value::as_object)
        .ok_or("has no action")?;
    check_trigger(trigger)?;
    check_action(action)
}

fn check_trigger(t: &Map<String, Value>) -> Result<(), &'static str> {
    if t.keys().any(|k| !TRIGGER_KEYS.contains(&k.as_str())) {
        return Err("has a trigger key WebKit doesn't know");
    }
    match t.get("url-filter") {
        Some(Value::String(s)) if !s.is_empty() && s.is_ascii() => {}
        Some(Value::String(s)) if s.is_empty() => return Err("has an empty url-filter"),
        Some(Value::String(_)) => return Err("has a url-filter that isn't ASCII"),
        Some(_) => return Err("has a url-filter that isn't text"),
        None => return Err("has no url-filter"),
    }
    for key in [
        "url-filter-is-case-sensitive",
        "top-url-filter-is-case-sensitive",
    ] {
        if t.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err("has a case setting that isn't true or false");
        }
    }
    // WebKit takes at most one of these four on a trigger.
    let scoped = ["if-domain", "unless-domain", "if-top-url", "unless-top-url"];
    if scoped.iter().filter(|k| t.contains_key(**k)).count() > 1 {
        return Err("has more than one domain or top-url condition");
    }
    for (a, b) in [
        ("if-domain", "unless-domain"),
        ("if-top-url", "unless-top-url"),
        ("if-frame-url", "unless-frame-url"),
    ] {
        if t.contains_key(a) && t.contains_key(b) {
            return Err("has both an if- and an unless- condition of one kind");
        }
        for key in [a, b] {
            if let Some(v) = t.get(key) {
                ascii_list(v, None)?;
            }
        }
    }
    if let Some(v) = t.get("resource-type") {
        ascii_list(v, Some(&RESOURCE_TYPES))?;
    }
    if let Some(v) = t.get("load-type") {
        ascii_list(v, Some(&LOAD_TYPES))?;
    }
    if let Some(v) = t.get("load-context") {
        ascii_list(v, Some(&LOAD_CONTEXTS))?;
    }
    if let Some(v) = t.get("request-method") {
        match v.as_str() {
            Some(m) if METHODS.contains(&m.to_ascii_lowercase().as_str()) => {}
            _ => return Err("has a request-method WebKit doesn't know"),
        }
    }
    Ok(())
}

/// A non-empty list of non-empty ASCII strings, each in `allowed` when given.
fn ascii_list(v: &Value, allowed: Option<&[&str]>) -> Result<(), &'static str> {
    let items = v.as_array().ok_or("has a condition that isn't a list")?;
    if items.is_empty() {
        return Err("has an empty condition list");
    }
    for item in items {
        let s = item
            .as_str()
            .ok_or("has a condition entry that isn't text")?;
        if s.is_empty() || !s.is_ascii() {
            return Err("has a condition entry that is empty or isn't ASCII");
        }
        if let Some(allowed) = allowed
            && !allowed.contains(&s)
        {
            return Err("has a condition value WebKit doesn't know");
        }
    }
    Ok(())
}

fn check_action(a: &Map<String, Value>) -> Result<(), &'static str> {
    let kind = a
        .get("type")
        .and_then(Value::as_str)
        .ok_or("has an action with no type")?;
    if !ACTIONS.contains(&kind) {
        return Err("has an action a tracker list may not use");
    }
    let wants_selector = kind == "css-display-none";
    for key in a.keys() {
        match key.as_str() {
            "type" => {}
            "selector" if wants_selector => {}
            _ => return Err("has an action key that doesn't belong to its type"),
        }
    }
    if wants_selector {
        match a.get("selector").and_then(Value::as_str) {
            Some(s) if !s.trim().is_empty() => {}
            _ => return Err("hides elements but names none"),
        }
    }
    Ok(())
}

/// The id a list is compiled under: `trackers-` and a hash of its bytes
/// (64-bit FNV-1a), so the same list keeps its id and a changed one gets a
/// new one.
pub fn filter_id(json: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in json.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("trackers-{h:016x}")
}
