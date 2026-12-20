//! EasyPrivacy, the tracker list Plutos Browser ships (ADR-0037), is written
//! in Adblock Plus's filter syntax; WebKit reads content-blocker JSON
//! ([`crate::filters`]). [`convert`] turns the one into the other when the
//! package is built (`examples/tracker-list.rs`, run by
//! `desktop/apps/browser/data/easyprivacy/easyprivacy.sh`); the browser never
//! reads Adblock Plus lines itself.
//!
//! The conversion is cautious: a line it can't say exactly in WebKit's terms
//! is left out (and counted), never guessed at. Left out: element hiding
//! (`##`), regular expressions, options that change requests rather than
//! block them (`$redirect`, `$csp`, ...), domains given both ways or with
//! wildcards, and anything not ASCII. Every address pattern stays in the
//! small regular-expression language WebKit reads: no alternation, no
//! counted repeats, no letter escapes.
//!
//! As Adblock Plus does, a rule never blocks a page itself, only what pages
//! load: a rule without a type of its own gets [`ALL_BUT_PAGES`].
//! Exceptions (`@@`) come after every block rule, so in WebKit each undoes
//! the blocks before it (`ignore-previous-rules`).

use serde_json::{Map, Value, json};

/// What a rule with no type of its own applies to: every kind of load but a
/// page or frame document.
pub const ALL_BUT_PAGES: [&str; 11] = [
    "image",
    "style-sheet",
    "script",
    "font",
    "raw",
    "svg-document",
    "media",
    "ping",
    "fetch",
    "websocket",
    "other",
];

/// `||`: the address's host is this name or ends with `.` and this name.
const HOST_START: &str = "^[^:]+://+([^:/]+\\.)?";
/// `^`: one character that can't be in a name or a word of the address (or,
/// ending a pattern with a path, the end of the address).
const SEPARATOR: &str = "[^a-zA-Z0-9_.%-]";

/// A converted list.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    /// WebKit's rules: every block, then every exception.
    pub rules: Vec<Value>,
    /// Lines that were rules but couldn't be said in WebKit's terms.
    pub skipped: usize,
}

impl Converted {
    /// The list as the browser reads it: a JSON array, one rule a line.
    pub fn to_json(&self) -> String {
        let lines: Vec<String> = self.rules.iter().map(Value::to_string).collect();
        format!("[\n{}\n]\n", lines.join(",\n"))
    }
}

/// Converts an Adblock Plus list (EasyPrivacy's text) into WebKit's rules.
pub fn convert(text: &str) -> Converted {
    let mut blocks = Vec::new();
    let mut exceptions = Vec::new();
    let mut skipped = 0;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
            continue;
        }
        match network_rule(line) {
            Some((false, rule)) => blocks.push(rule),
            Some((true, rule)) => exceptions.push(rule),
            None => skipped += 1,
        }
    }
    blocks.extend(exceptions);
    Converted {
        rules: blocks,
        skipped,
    }
}

/// One line as a WebKit rule, and whether it is an exception; `None` for a
/// line that can't be said exactly.
fn network_rule(line: &str) -> Option<(bool, Value)> {
    if !line.is_ascii()
        || ["##", "#@#", "#?#", "#$#", "#%#"]
            .iter()
            .any(|m| line.contains(m))
    {
        return None;
    }
    let (exception, body) = match line.strip_prefix("@@") {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let (pattern, options) = split_options(body);
    let opts = Options::read(options)?;
    let mut trigger = Map::new();
    trigger.insert(
        "url-filter".into(),
        Value::from(url_filter(pattern, !opts.if_domain.is_empty())?),
    );
    if opts.match_case {
        trigger.insert("url-filter-is-case-sensitive".into(), Value::from(true));
    }
    trigger.insert("resource-type".into(), json!(opts.types()?));
    if opts.only_frames() {
        trigger.insert("load-context".into(), json!(["child-frame"]));
    }
    if let Some(load) = opts.load {
        trigger.insert("load-type".into(), json!([load]));
    }
    if !opts.if_domain.is_empty() {
        trigger.insert("if-domain".into(), json!(opts.if_domain));
    }
    if !opts.unless_domain.is_empty() {
        trigger.insert("unless-domain".into(), json!(opts.unless_domain));
    }
    let action = if exception {
        "ignore-previous-rules"
    } else {
        "block"
    };
    Some((
        exception,
        json!({"trigger": trigger, "action": {"type": action}}),
    ))
}

/// The address pattern and the options after its last `$`, when what
/// follows it reads as options (letters first, no `/`).
fn split_options(body: &str) -> (&str, &str) {
    match body.rfind('$') {
        Some(i)
            if body[i + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '~')
                && !body[i + 1..].contains('/') =>
        {
            (&body[..i], &body[i + 1..])
        }
        _ => (body, ""),
    }
}

#[derive(Default)]
struct Options {
    load: Option<&'static str>,
    match_case: bool,
    /// Types named, in the order given (WebKit's names).
    wanted: Vec<&'static str>,
    /// Types named with `~`.
    unwanted: Vec<&'static str>,
    /// `subdocument` was named.
    frames: bool,
    if_domain: Vec<String>,
    unless_domain: Vec<String>,
}

impl Options {
    fn read(text: &str) -> Option<Options> {
        let mut o = Options::default();
        for token in text.split(',').filter(|t| !t.is_empty()) {
            let (negated, token) = match token.strip_prefix('~') {
                Some(t) => (true, t),
                None => (false, token),
            };
            let (name, value) = match token.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (token, None),
            };
            match (name, value) {
                ("third-party" | "3p", None) => {
                    o.load = Some(if negated {
                        "first-party"
                    } else {
                        "third-party"
                    })
                }
                ("first-party" | "1p", None) => {
                    o.load = Some(if negated {
                        "third-party"
                    } else {
                        "first-party"
                    })
                }
                ("match-case", None) if !negated => o.match_case = true,
                // WebKit has no priorities: the rule blocks as any other.
                ("important", None) if !negated => {}
                ("domain", Some(list)) if !negated => o.read_domains(list)?,
                // A page itself: never blocked here; `~document` changes nothing.
                ("document", None) if negated => {}
                ("subdocument" | "frame", None) if negated => {}
                ("subdocument" | "frame", None) => o.frames = true,
                (kind, None) => {
                    let webkit = webkit_type(kind)?;
                    if negated {
                        o.unwanted.push(webkit);
                    } else {
                        o.wanted.push(webkit);
                    }
                }
                _ => return None,
            }
        }
        Some(o)
    }

    fn read_domains(&mut self, list: &str) -> Option<()> {
        for d in list.split('|') {
            let (negated, d) = match d.strip_prefix('~') {
                Some(d) => (true, d),
                None => (false, d),
            };
            let d = d.to_ascii_lowercase();
            let name_like = !d.is_empty()
                && d.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
            if !name_like {
                return None;
            }
            if negated {
                self.unless_domain.push(format!("*{d}"));
            } else {
                self.if_domain.push(format!("*{d}"));
            }
        }
        // WebKit takes one of the two on a rule.
        (self.if_domain.is_empty() || self.unless_domain.is_empty()).then_some(())
    }

    /// Only frames were named: their documents, in frames.
    fn only_frames(&self) -> bool {
        self.frames && self.wanted.is_empty()
    }

    /// The rule's resource types; `None` when nothing would be left.
    fn types(&self) -> Option<Vec<&'static str>> {
        if self.only_frames() {
            return Some(vec!["document"]);
        }
        let base: Vec<&'static str> = if self.wanted.is_empty() {
            ALL_BUT_PAGES.to_vec()
        } else {
            let mut seen = Vec::new();
            for t in &self.wanted {
                if !seen.contains(t) {
                    seen.push(*t);
                }
            }
            seen
        };
        let types: Vec<&'static str> = base
            .into_iter()
            .filter(|t| !self.unwanted.contains(t))
            .collect();
        (!types.is_empty()).then_some(types)
    }
}

/// Adblock Plus's type names in WebKit's terms.
fn webkit_type(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "image" => "image",
        "script" => "script",
        "stylesheet" | "css" => "style-sheet",
        "font" => "font",
        "media" => "media",
        "xmlhttprequest" | "xhr" => "fetch",
        "ping" => "ping",
        "websocket" => "websocket",
        "other" | "object" => "other",
        _ => return None,
    })
}

/// The address pattern as WebKit's `url-filter`; `None` when it would match
/// every address and no site narrows it, or is a regular expression.
fn url_filter(pattern: &str, has_site: bool) -> Option<String> {
    if pattern.len() > 1 && pattern.starts_with('/') && pattern.ends_with('/') {
        return None;
    }
    let mut out = String::new();
    let mut rest = pattern;
    if let Some(r) = rest.strip_prefix("||") {
        out.push_str(HOST_START);
        rest = r;
    } else if let Some(r) = rest.strip_prefix('|') {
        out.push('^');
        rest = r;
    }
    let anchored_end = rest.ends_with('|');
    if anchored_end {
        rest = &rest[..rest.len() - 1];
    }
    rest = rest.trim_start_matches('*');
    if !anchored_end {
        rest = rest.trim_end_matches('*');
    }
    if rest.chars().all(|c| c == '*' || c == '^' || c == '|') {
        // Nothing of an address is left.
        return has_site.then(|| ".*".to_string());
    }
    // A `^` that ends a pattern with a path in it may also be the end of the
    // address (`/fingerprint.js^` names `.../fingerprint.js` too). After a
    // bare host name the address always goes on (`/`), so those keep the
    // plain separator, which is lighter for WebKit to compile.
    let path_end = !anchored_end && rest.ends_with('^') && rest.contains('/');
    let body = if path_end {
        &rest[..rest.len() - 1]
    } else {
        rest
    };
    for c in body.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str(SEPARATOR),
            '.' | '?' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' | '$' | '|' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    if path_end {
        out.push_str(&format!("({SEPARATOR}.*)?$"));
    }
    if anchored_end {
        out.push('$');
    }
    Some(out)
}
