//! Which on-screen actions are fine, which need a yes, and which stop for the user.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use pap_tree::{Action, Mirror, Node, Refs, Risk, Role, States, UndoKind};
use regex::Regex;
use serde::Deserialize;

use super::action::{ComputerAction, Element, Point, Rect, Target};
use crate::tier::{Policy, Tier};

/// Keys the assistant may press.
pub const ALLOWED_KEYS: &[&str] = &[
    "enter",
    "tab",
    "shift+tab",
    "escape",
    "up",
    "down",
    "left",
    "right",
    "space",
    "backspace",
    "delete",
    "cmd+c",
    "cmd+v",
    "cmd+a",
    "cmd+f",
    "cmd+t",
    "cmd+w",
    "cmd+z",
    "home",
    "end",
    "pageup",
    "pagedown",
];

const RISKY_WORDS: &str = "send|post|publish|buy|pay|order|delete|remove|erase|format|uninstall|confirm|submit|accept|agree|transfer";
const SECRET_NAMES: &str =
    r"password|passcode|\bpin\b|card number|cvv|cvc|one-time code|verification code";
const SIGN_IN_TITLES: &str = r"sign in|log in|two-factor|2fa|captcha|verify you are human";
/// Mac windows that ask for a password or Touch ID, matched inside the owner id.
const AUTH_WINDOW_OWNERS: &[&str] = &["securityagent", "coreautha", "usernotificationcenter"];
/// Pikko's own prompts: always the user's, whatever the window is called.
const PIKKO_PROMPT_OWNERS: &[&str] = &["org.pikkoos.shell.prompt", "org.pikkoos.polkit"];

/// What a refusal says when the model aims at one of Pikko's own surfaces.
/// The input helper refuses with the same words (`PIKKO_OWN` there).
pub const PIKKO_OWN_WORDS: &str = "That belongs to Plutos, so I didn't touch it.";
/// Pikko's own surfaces: approval cards, banners and the computer-control bar.
const PIKKO_SURFACE_OWNERS: &[&str] = &[
    "org.pikkoos.shell",
    "org.pikkoos.shell.banner",
    "org.pikkoos.shell.bar",
];

/// Whole words in an app id that name a program which runs what is typed
/// into it: Pikko Terminal (`org.pikkoos.Terminal`), gnome-terminal, console,
/// ptyxis, kitty, foot, alacritty, konsole, xterm, wezterm, tilix, terminator.
const COMMAND_APP_WORDS: &[&str] = &[
    "terminal",
    "console",
    "ptyxis",
    "kitty",
    "foot",
    "footclient",
    "alacritty",
    "konsole",
    "xterm",
    "uxterm",
    "wezterm",
    "tilix",
    "terminator",
    "rxvt",
    "urxvt",
    "st",
    "krunner",
    "rofi",
    "wofi",
    "dmenu",
    "ulauncher",
    "fuzzel",
];
/// Window titles of "Run a command" boxes.
const RUN_DIALOG_TITLE: &str = r"run (?:a )?(?:command|program|application)|^run$|enter a command";

/// True when `e` is in an app that executes what is typed into it, or in a Run dialog.
fn runs_commands(e: &Element) -> bool {
    let id = e.app_bundle.to_lowercase();
    let id = id.strip_suffix(".desktop").unwrap_or(&id);
    id.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| COMMAND_APP_WORDS.contains(&w))
        || RULES.run_dialog.is_match(&e.window_title)
}

fn is_pikko_surface(e: &Element) -> bool {
    PIKKO_SURFACE_OWNERS
        .iter()
        .any(|o| e.app_bundle.eq_ignore_ascii_case(o))
}

/// True when `owner` is a system window that asks the user to prove who they are.
pub fn is_system_prompt_owner(owner: &str) -> bool {
    let o = owner.to_lowercase();
    AUTH_WINDOW_OWNERS.iter().any(|w| o.contains(w)) || PIKKO_PROMPT_OWNERS.iter().any(|w| o == *w)
}

static REGEX_BUILDS: AtomicUsize = AtomicUsize::new(0);

/// The fixed patterns, built once on first use.
struct RuleRegexes {
    risky: Regex,
    secret: Regex,
    sign_in: Regex,
    run_dialog: Regex,
}

static RULES: LazyLock<RuleRegexes> = LazyLock::new(|| {
    REGEX_BUILDS.fetch_add(1, Ordering::SeqCst);
    RuleRegexes {
        risky: word_regex(RISKY_WORDS),
        secret: Regex::new(&format!("(?i){SECRET_NAMES}")).expect("fixed pattern"),
        sign_in: word_regex(SIGN_IN_TITLES),
        run_dialog: Regex::new(&format!("(?i){RUN_DIALOG_TITLE}")).expect("fixed pattern"),
    }
});

/// How many times the rule patterns were built (1 once any rule has run).
pub fn rule_regex_builds() -> usize {
    REGEX_BUILDS.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Allow,
    AskFirst { preview: String },
    HandOver { reason: String },
    Reject { reason: String },
}

/// Apps and windows the assistant never sees and never targets.
#[derive(Debug, Clone, PartialEq)]
pub struct NeverShow {
    pub bundle_ids: Vec<String>,
    /// Display names of the same apps, so opening them by name is refused too.
    pub app_names: Vec<String>,
    /// A window whose title contains any of these (any capitals) is hidden.
    pub title_words: Vec<String>,
}

impl Default for NeverShow {
    fn default() -> Self {
        Self {
            bundle_ids: [
                "com.1password.1password",
                "com.bitwarden.desktop",
                "org.keepassxc.KeePassXC",
                "com.apple.keychainaccess",
                "com.apple.Passwords",
                "org.gnome.seahorse.Application",
                "org.gnome.World.Secrets",
                "org.pikkoos.shell.bar",
            ]
            .map(String::from)
            .to_vec(),
            app_names: [
                "1Password",
                "Bitwarden",
                "KeePassXC",
                "Keychain Access",
                "Passwords",
                "Passwords and Keys",
                "Secrets",
            ]
            .map(String::from)
            .to_vec(),
            title_words: vec!["Private".into(), "Incognito".into()],
        }
    }
}

impl NeverShow {
    /// Reads the editable file (`~/.config/pikko/never-show.toml`). Entries are added
    /// to the built-in list, which always stays.
    pub fn from_toml(text: &str) -> Result<Self, String> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Raw {
            bundle_ids: Vec<String>,
            app_names: Vec<String>,
            title_words: Vec<String>,
        }
        fn merge(base: &mut Vec<String>, extra: Vec<String>) {
            for x in extra {
                if !base.iter().any(|b| b.eq_ignore_ascii_case(&x)) {
                    base.push(x);
                }
            }
        }
        let raw: Raw = toml::from_str(text)
            .map_err(|_| "The never-show list isn't written correctly.".to_string())?;
        let mut me = Self::default();
        merge(&mut me.bundle_ids, raw.bundle_ids);
        merge(&mut me.app_names, raw.app_names);
        merge(&mut me.title_words, raw.title_words);
        Ok(me)
    }

    pub fn hides_app_name(&self, name: &str) -> bool {
        let n = name.trim().trim_end_matches(".app").trim();
        let lower = n.to_lowercase();
        // A name, or a name then a space and more ("1Password 7").
        let by_name = self.app_names.iter().any(|a| {
            let a = a.to_lowercase();
            lower == a
                || lower
                    .strip_prefix(&a)
                    .is_some_and(|rest| rest.starts_with(' '))
        });
        // A desktop id ("org.keepassxc.KeePassXC.desktop") or a bundle id.
        let id = lower.strip_suffix(".desktop").unwrap_or(&lower);
        by_name || self.bundle_ids.iter().any(|b| b.eq_ignore_ascii_case(id))
    }

    pub fn hides(&self, e: &Element) -> bool {
        let title = e.window_title.to_lowercase();
        self.bundle_ids
            .iter()
            .any(|b| b.eq_ignore_ascii_case(&e.app_bundle))
            || self
                .title_words
                .iter()
                .any(|w| !w.is_empty() && title.contains(&w.to_lowercase()))
    }
}

fn word_regex(words: &str) -> Regex {
    Regex::new(&format!(r"(?i)\b(?:{words})\b")).expect("fixed pattern")
}

fn hard_stop(e: &Element) -> Option<String> {
    let owner = e.app_bundle.to_lowercase();
    let title = e.window_title.to_lowercase();
    // The prompt is asked first: the shell lists it as a must-hide (secure)
    // element too, and "prove it's you" is the better words for it.
    let why = if PIKKO_PROMPT_OWNERS.iter().any(|o| owner == *o)
        || (is_system_prompt_owner(&owner) && title.contains("authenticat"))
    {
        "Your computer is asking you to prove it's you."
    } else if e.role == "AXSecureTextField" || e.secure {
        "This is a password box."
    } else if RULES.secret.is_match(&e.name) {
        "This asks for a secret code or card detail."
    } else if RULES.sign_in.is_match(&e.window_title) {
        "This page is asking you to sign in or prove you're human."
    } else {
        return None;
    };
    Some(format!("This needs you: {why}"))
}

fn on_screen(p: Point, screens: &[Rect]) -> bool {
    screens.iter().any(|s| s.contains(p))
}

fn reject(reason: &str) -> Verdict {
    Verdict::Reject {
        reason: reason.into(),
    }
}

/// Judges one action of today's screenshot loop: clicks and typing in a
/// Settings window are judged as anywhere else, as before PAP.
pub fn judge(
    action: &ComputerAction,
    target: Option<&Element>,
    focused: Option<&Element>,
    screens: &[Rect],
    never_show: &NeverShow,
) -> Verdict {
    judge_in(action, target, focused, screens, never_show, false)
}

/// [`judge`] for the text loop, where Settings is look-only: no click, drag
/// or typing lands in a Settings window.
pub fn judge_text(
    action: &ComputerAction,
    target: Option<&Element>,
    focused: Option<&Element>,
    screens: &[Rect],
    never_show: &NeverShow,
) -> Verdict {
    judge_in(action, target, focused, screens, never_show, true)
}

fn judge_in(
    action: &ComputerAction,
    target: Option<&Element>,
    focused: Option<&Element>,
    screens: &[Rect],
    never_show: &NeverShow,
    text_loop: bool,
) -> Verdict {
    // Points off every screen are refused, never moved onto one.
    let points: Vec<Point> = match action {
        ComputerAction::Click {
            target: Target::Point(p),
            ..
        } => vec![*p],
        ComputerAction::Drag { from, to } => vec![*from, *to],
        _ => vec![],
    };
    if points.iter().any(|p| !on_screen(*p, screens)) {
        return reject("That spot isn't on any screen.");
    }

    match action {
        ComputerAction::Press { combo }
            if !ALLOWED_KEYS.contains(&combo.trim().to_lowercase().as_str()) =>
        {
            return reject("I can't press that key.");
        }
        ComputerAction::Click {
            target: Target::Element(_),
            ..
        } if target.is_none() => {
            return reject("I can't find that on screen.");
        }
        ComputerAction::Click {
            target: Target::Element(_),
            ..
        } if target.is_some_and(|t| !t.enabled) => {
            return reject("That isn't available to click right now.");
        }
        ComputerAction::OpenApp { name } if never_show.hides_app_name(name) => {
            return reject("I'm not allowed to use that app or window.");
        }
        _ => {}
    }

    let acts = matches!(
        action,
        ComputerAction::Click { .. }
            | ComputerAction::Drag { .. }
            | ComputerAction::Scroll { .. }
            | ComputerAction::Type { .. }
            | ComputerAction::Press { .. }
    );
    if !acts {
        return Verdict::Allow;
    }
    let types = matches!(
        action,
        ComputerAction::Type { .. } | ComputerAction::Press { .. }
    );
    let involved: Vec<&Element> = target
        .into_iter()
        .chain(types.then_some(focused).flatten())
        .collect();

    // Pikko's own cards, banners and bar are never clicked or typed into: the
    // person is told, because a model reaching for them is not behaving.
    if involved.iter().any(|e| is_pikko_surface(e)) {
        return Verdict::HandOver {
            reason: PIKKO_OWN_WORDS.into(),
        };
    }
    if involved.iter().any(|e| never_show.hides(e)) {
        return reject("I'm not allowed to use that app or window.");
    }
    // In the text loop no click, drag or typing lands in Plutos's Settings
    // window. In any loop none lands on what Plutos may see and use
    // (Task 25): only the person changes the apps' rights.
    if !matches!(action, ComputerAction::Scroll { .. }) {
        if involved.iter().any(|e| in_rights_section(e)) {
            return reject(RIGHTS_WORDS);
        }
        if text_loop && involved.iter().any(|e| e.app_bundle == SETTINGS_APP) {
            return reject(SETTINGS_WORDS);
        }
    }
    if let Some(reason) = involved.iter().find_map(|e| hard_stop(e)) {
        return Verdict::HandOver { reason };
    }
    // Typing or pressing a key into a terminal or Run box is running a
    // command. Every such step waits for the person's yes.
    if types && let Some(e) = involved.iter().find(|e| runs_commands(e)) {
        let what = match action {
            ComputerAction::Type { .. } => "Type into".to_string(),
            ComputerAction::Press { combo } => format!("Press {}", combo.trim().to_lowercase()),
            _ => String::new(),
        };
        let place = if e.window_title.is_empty() {
            e.app_bundle.as_str()
        } else {
            e.window_title.as_str()
        };
        return Verdict::AskFirst {
            preview: format!(
                "{what} a place that runs commands (\"{place}\"). Anything typed there can run."
            ),
        };
    }
    if matches!(
        action,
        ComputerAction::Click { .. } | ComputerAction::Drag { .. }
    ) && let Some(e) = target
        && RULES.risky.is_match(&e.name)
    {
        return Verdict::AskFirst {
            preview: format!("Click \"{}\"", e.name),
        };
    }
    // Enter or space on a focused button is the same as clicking it.
    if let ComputerAction::Press { combo } = action
        && let combo = combo.trim().to_lowercase()
        && (combo == "enter" || combo == "space")
        && let Some(f) = focused
        && (RULES.risky.is_match(&f.name)
            || (combo == "enter" && RULES.risky.is_match(&f.window_title)))
    {
        return Verdict::AskFirst {
            preview: format!("Press {combo} on \"{}\"", f.name),
        };
    }
    if let ComputerAction::Click {
        target: Target::Point(p),
        ..
    } = action
        && target.is_none()
    {
        return Verdict::AskFirst {
            preview: format!(
                "I can't tell what is under the pointer at ({:.0}, {:.0}).",
                p.x, p.y
            ),
        };
    }
    Verdict::Allow
}

// ---- named actions (Task 17) -------------------------------------------------

/// Plutos's own Settings app: in the text loop no click or typing lands in
/// its window (a hard rule by app id); its named actions are the app's to
/// allow. Today's screenshot loop uses it as any other window.
pub const SETTINGS_APP: &str = "org.pikkoos.Settings";
/// What a refusal says for a click or typing in a Settings window.
pub const SETTINGS_WORDS: &str = "Settings is yours to change, so I didn't touch it.";

/// The switches of Settings' "Apps Plutos can see and use" (Task 25), by
/// their names (each switch's label toggles it too, and has its name).
pub const RIGHTS_SWITCHES: [&str; 5] = ["See", "Read text", "Use", "Pixels", "Teach"];
/// The section's heading (its area runs from it to its last switch).
pub const RIGHTS_SECTION: &str = "Apps Plutos can see and use";
/// Why nothing lands there, in any loop.
pub const RIGHTS_WORDS: &str =
    "Only you can change what Plutos may see and use, so I didn't touch it.";

/// Whether `e` is one of the switches (or their labels) of Settings'
/// "Apps Plutos can see and use": never clicked, dragged or typed into by
/// the assistant, whatever the loop. No other part of Settings is named so.
pub fn in_rights_section(e: &Element) -> bool {
    e.app_bundle == SETTINGS_APP && RIGHTS_SWITCHES.contains(&e.name.trim())
}
/// What a refusal says for anything but scrolling in a see-only part.
pub const SEE_ONLY_WORDS: &str = "I can only look at that, so I didn't touch it.";
/// An app the person lets Plutos read but not use (its `act` right is off).
pub const NO_ACT_WORDS: &str = "You haven't let me use that app, so I didn't touch it.";
/// A window whose app gives itself another app id than its unit's (Task 24).
pub const UNPROVEN_WORDS: &str =
    "I can't tell which app that window belongs to, so I didn't touch it.";
/// What a named action no node or window offers says.
pub const CANT_DO_THAT: &str = "I can't do that on screen.";
const NOT_ON_SCREEN: &str = "I can't find that on screen.";
const NOT_ALLOWED: &str = "I'm not allowed to use that app or window.";
const NOT_NOW: &str = "That isn't available right now.";
const MORE_THAN_ONE: &str = "More than one window can do that, so I didn't guess which.";
const BAD_PARAMS: &str = "The action's details aren't written correctly.";
const SWITCHED_OFF: &str = "That's switched off in your settings.";
const ONLY_YOU: &str = "This needs you: only you can do this.";
/// Added to a question about something that can't be taken back.
pub const CANT_UNDO: &str = "This can't be undone.";

/// The standard verbs, in index order (1-9): every node's own.
pub const STANDARD_VERBS: [&str; 9] = [
    "press",
    "focus",
    "set_value",
    "select",
    "expand",
    "collapse",
    "scroll_into_view",
    "scroll_by",
    "context_menu",
];

/// The index of standard verb `name` (1-9).
pub fn standard_verb(name: &str) -> Option<u32> {
    STANDARD_VERBS
        .iter()
        .position(|v| *v == name)
        .map(|i| i as u32 + 1)
}

/// Verbs that change nothing on screen: the only ones a see-only part takes.
pub fn only_scrolls(verb: &str) -> bool {
    matches!(verb, "scroll_into_view" | "scroll_by")
}

/// Plutos's own reading of an action's risk from its words; the helper
/// checks with the same function just before it asks the app.
pub use pap_tree::{plutos_risk, risk_name};

/// The tier name for actions of risk `r` (`screen.read` … `screen.spend`).
pub fn screen_tier(r: Risk) -> &'static str {
    match r {
        Risk::Read => "screen.read",
        Risk::Change => "screen.change",
        Risk::Send => "screen.send",
        Risk::Delete => "screen.delete",
        Risk::Spend => "screen.spend",
    }
}

/// The nodes from the root to `id`, root first; empty when `id` isn't in
/// the tree (or isn't under the root).
pub fn path_to(m: &Mirror, id: u64) -> Vec<&Node> {
    let mut parent: HashMap<u64, u64> = HashMap::with_capacity(m.len());
    for n in m.iter() {
        for c in &n.children {
            parent.insert(*c, n.id);
        }
    }
    let mut path = Vec::new();
    let mut at = Some(id);
    while let Some(i) = at {
        let Some(n) = m.node(i) else {
            return Vec::new();
        };
        if path.len() > m.len() {
            return Vec::new(); // a cycle: no path
        }
        path.push(n);
        at = parent.get(&i).copied();
    }
    if path.last().map(|n| n.id) != Some(m.root_id()) {
        return Vec::new();
    }
    path.reverse();
    path
}

/// The deepest node at `p` (screen points): the front window there first
/// (the root's children are front to back), then inside it the last child
/// that holds the point (drawn on top). Its path, root first; empty when
/// no window is there.
pub fn path_at(m: &Mirror, p: Point) -> Vec<&Node> {
    let holds = |n: &Node| {
        n.bounds.is_some_and(|b| {
            p.x >= f64::from(b.x)
                && p.x < f64::from(b.x) + f64::from(b.w)
                && p.y >= f64::from(b.y)
                && p.y < f64::from(b.y) + f64::from(b.h)
        })
    };
    let Some(root) = m.root() else {
        return Vec::new();
    };
    let Some(top) = root
        .children
        .iter()
        .filter_map(|c| m.node(*c))
        .find(|n| holds(n))
    else {
        return Vec::new();
    };
    let mut path = vec![root, top];
    let mut at = top;
    while path.len() <= m.len() {
        let Some(next) = at
            .children
            .iter()
            .filter_map(|c| m.node(*c))
            .filter(|n| !n.states.contains(States::OFFSCREEN))
            .rfind(|n| holds(n))
        else {
            break;
        };
        path.push(next);
        at = next;
    }
    path
}

/// The app id of the window on `path` (from its `window.<app id>` key).
/// The app id of the window on `path` (its `window.<app id>` key).
pub fn window_app<'a>(path: &[&'a Node]) -> Option<&'a str> {
    path.iter()
        .filter(|n| n.role == Role::Window)
        .find_map(|n| n.key.as_deref()?.strip_prefix("window."))
}

/// The key (`tab.<n>`) of the tab `path` goes through: a `Tab` node right
/// under its window, as the app host hangs each Office editor's page.
pub fn tab_key<'a>(path: &[&'a Node]) -> Option<&'a str> {
    path.get(2)
        .filter(|n| n.role == Role::Tab)?
        .key
        .as_deref()
        .filter(|k| k.starts_with("tab."))
}

/// The verb that takes back what `namespace`'s verbs did (F23).
pub fn undo_verb(namespace: &str) -> String {
    format!("{namespace}.undo")
}

/// The namespace of app verb `verb` (`sheet` of `sheet.insert_row`).
pub fn namespace(verb: &str) -> &str {
    verb.split('.').next().unwrap_or_default()
}

/// True when a token from `verb`, done at the end of `path`, has somewhere to
/// go back to: an app's window, and its `<namespace>.undo` there.
fn takes_back(m: &Mirror, path: &[&Node], verb: &str) -> bool {
    let undo = undo_verb(namespace(verb));
    window_app(path).is_some()
        && path
            .iter()
            .flat_map(|n| &n.actions)
            .filter_map(|i| m.action(*i))
            .any(|a| a.id == undo)
}

fn window_title<'a>(path: &[&'a Node]) -> &'a str {
    path.iter()
        .find(|n| n.role == Role::Window)
        .map_or("", |n| n.name.as_str())
}

/// Why no input may land at the end of `path`: one of the shell's own
/// surfaces (they are see-only, and the home under the windows may be
/// covered), a Settings window, or a see-only part.
pub fn input_refused(path: &[&Node]) -> Option<&'static str> {
    if shell_surface(path) {
        return Some(PIKKO_OWN_WORDS);
    }
    if window_app(path) == Some(SETTINGS_APP) {
        return Some(SETTINGS_WORDS);
    }
    path.iter()
        .any(|n| n.states.contains(States::SEE_ONLY))
        .then_some(SEE_ONLY_WORDS)
}

/// One of the shell's surfaces (the dock, the menu bar, the app grid, the
/// home): a node right under the root keyed `shell.<name>`.
fn shell_surface(path: &[&Node]) -> bool {
    path.get(1)
        .is_some_and(|n| n.key.as_deref().is_some_and(|k| k.starts_with("shell.")))
}

/// The end of a point question's preview: the point isn't on a canvas.
pub const OFF_CANVAS: &str = "outside a drawing area.";

/// True when `path` (from `path_at`) ends inside a canvas node that nothing
/// above hides: the one place a point target is for (Task 34).
pub fn on_canvas(path: &[&Node]) -> bool {
    path.iter().any(|n| n.role == Role::Canvas)
        && !path
            .iter()
            .any(|n| n.is_secure() || n.states.intersects(States::SECURE | States::HIDDEN))
}

/// The innermost canvas node on `path`, by id.
fn canvas_of(path: &[&Node]) -> Option<u64> {
    path.iter()
        .rev()
        .find(|n| n.role == Role::Canvas)
        .map(|n| n.id)
}

/// A Plutos surface the shell protects: a pane right under the root that
/// isn't a shell surface (`shell.<name>`).
fn protected(path: &[&Node]) -> bool {
    path.get(1).is_some_and(|n| {
        n.role == Role::Pane && !n.key.as_deref().is_some_and(|k| k.starts_with("shell."))
    })
}

/// A node as today's rules see an element, so the hard stops (password
/// boxes, secret codes, sign-in pages, system prompts) are the same ones.
fn as_element(path: &[&Node]) -> Option<Element> {
    let n = path.last()?;
    Some(Element {
        id: super::action::ElementId(format!("#{}", n.id)),
        role: if n.is_secure() {
            "AXSecureTextField".into()
        } else {
            String::new()
        },
        name: n.name.clone(),
        frame: Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        },
        secure: n.is_secure(),
        enabled: n.states.contains(States::ENABLED),
        app_bundle: window_app(path).unwrap_or_default().to_string(),
        window_title: window_title(path).to_string(),
        default_button: false,
        default_button_unknown: false,
    })
}

/// A named action, resolved against the tree the model saw.
#[derive(Debug, Clone, PartialEq)]
pub struct PapPlan {
    /// The node the helper gets (a window for an app verb).
    pub node: Option<u64>,
    /// A standard verb or an app verb's id.
    pub verb: String,
    pub params: serde_json::Value,
    /// The higher of the app's risk and Plutos's own.
    pub risk: Risk,
    /// The question, if it asks.
    pub preview: String,
    /// What the log says once it is done.
    pub done: String,
    /// How it is undone: as the app's descriptor says, but `Files` where it
    /// says `App` and nothing there offers `<namespace>.undo`. `None` for a
    /// standard verb, which has no descriptor (F3).
    pub undo: Option<UndoKind>,
    /// The app's own words for it, for the history: the descriptor's
    /// label, or what the log says for a standard verb.
    pub label: String,
    /// The window it is in (its node id), and that window's key
    /// (`window.<app id>`) when it has one.
    pub window: Option<(u64, Option<String>)>,
    /// The key of the tab it is in (`tab.<n>`), in a window of tabs.
    pub tab: Option<String>,
    /// The file tokens among its params, in order.
    pub file_tokens: Vec<String>,
    /// Its question says "This can't be undone.": it is never put back.
    pub cant_undo: bool,
}

impl PapPlan {
    /// The app id from the window's key (`window.<app id>`).
    pub fn app(&self) -> Option<&str> {
        self.window
            .as_ref()
            .and_then(|(_, k)| k.as_deref())
            .and_then(|k| k.strip_prefix("window."))
            .filter(|a| !a.is_empty())
    }

    /// True when a descriptor says it has no undo at change or higher: the
    /// tier then rises to asks first (Task 17a). A standard verb has no
    /// descriptor and is never raised (F3).
    pub fn raises_for_no_undo(&self) -> bool {
        self.risk >= Risk::Change && self.undo == Some(UndoKind::None)
    }
}

/// What a question adds when a change keeps only part of its undo.
pub const LIMITED_UNDO: &str = "I can only partly undo this:";

/// What `verb` on a node named `what` says in a question.
fn standard_preview(verb: &str, what: &str, params: &serde_json::Value) -> String {
    match verb {
        "press" => format!("Press {what}"),
        "focus" => format!("Go to {what}"),
        "set_value" => match params.get("value") {
            Some(serde_json::Value::String(v)) => {
                format!("Set {what} to \"{}\"", cap_words(v, 60))
            }
            Some(v) => format!("Set {what} to {v}"),
            None => format!("Change {what}"),
        },
        "select" => format!("Select {what}"),
        "expand" => format!("Open {what}"),
        "collapse" => format!("Close {what}"),
        "scroll_into_view" => format!("Scroll to {what}"),
        "scroll_by" => format!("Scroll {what}"),
        _ => format!("Open the menu of {what}"),
    }
}

/// What the log says once `verb` was done on a node named `what` (never a
/// value typed in).
fn standard_done(verb: &str, what: &str) -> String {
    match verb {
        "press" => format!("Pressed {what}"),
        "focus" => format!("Went to {what}"),
        "set_value" => format!("Filled in {what}"),
        "select" => format!("Selected {what}"),
        "expand" => format!("Opened {what}"),
        "collapse" => format!("Closed {what}"),
        "scroll_into_view" => format!("Scrolled to {what}"),
        "scroll_by" => format!("Scrolled {what}"),
        _ => format!("Opened the menu of {what}"),
    }
}

/// Screen text for a question or the log: one line, at most `max` characters.
fn cap_words(s: &str, max: usize) -> String {
    let line: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if line.chars().count() <= max {
        return line;
    }
    let cut: String = line.chars().take(max - 1).collect();
    format!("{cut}…")
}

/// `"name"`, or the node's ref when it has no name.
fn quoted(n: &Node, refs: &Refs) -> String {
    if n.name.trim().is_empty() {
        refs.name(n.id)
    } else {
        format!("\"{}\"", cap_words(&n.name, 60))
    }
}

/// Resolves a named action (`Act` or `Verb`) against the tree the model
/// saw, and checks everything but the tier. `Err` is the verdict when it
/// can't go ahead at all.
pub fn plan_pap(
    action: &ComputerAction,
    m: &Mirror,
    refs: &Refs,
    never_show: &NeverShow,
) -> Result<PapPlan, Verdict> {
    let (node_ref, verb, params, on_node) = match action {
        ComputerAction::Act {
            node,
            action,
            params,
            ..
        } => (Some(node.as_str()), action.as_str(), params, true),
        ComputerAction::Verb {
            window,
            verb,
            params,
            ..
        } => (window.as_deref(), verb.as_str(), params, false),
        _ => return Err(reject(CANT_DO_THAT)),
    };
    let params = match params {
        serde_json::Value::Null => serde_json::json!({}),
        serde_json::Value::Object(_) => params.clone(),
        _ => return Err(reject(BAD_PARAMS)),
    };
    let named = match node_ref {
        Some(r) => Some(refs.resolve(r).ok_or_else(|| reject(NOT_ON_SCREEN))?),
        None => None,
    };
    // Nothing but scrolling in a see-only part, whatever it offers.
    if let Some(id) = named
        && !only_scrolls(verb)
        && path_to(m, id)
            .iter()
            .any(|n| n.states.contains(States::SEE_ONLY))
    {
        return Err(reject(SEE_ONLY_WORDS));
    }
    // The descriptor, and the node the helper gets.
    let (node, desc) = match (standard_verb(verb), named) {
        (Some(index), Some(id)) if on_node => {
            let n = m.node(id).ok_or_else(|| reject(NOT_ON_SCREEN))?;
            if !n.actions.contains(&index) {
                return Err(reject(CANT_DO_THAT));
            }
            (id, None)
        }
        // A standard verb needs a node; `Verb` is for app verbs.
        (Some(_), _) => return Err(reject(CANT_DO_THAT)),
        (None, Some(id)) => {
            let n = m.node(id).ok_or_else(|| reject(NOT_ON_SCREEN))?;
            let d = n
                .actions
                .iter()
                .filter_map(|i| m.action(*i))
                .find(|a| a.id == verb)
                .ok_or_else(|| reject(CANT_DO_THAT))?;
            (id, Some(d))
        }
        (None, None) => {
            let found: Vec<&Action> = m.actions().iter().filter(|a| a.id == verb).collect();
            let d = match found.as_slice() {
                [] => return Err(reject(CANT_DO_THAT)),
                [d] => *d,
                _ => return Err(reject(MORE_THAN_ONE)),
            };
            let holder = m
                .iter()
                .find(|n| n.actions.contains(&d.index))
                .ok_or_else(|| reject(CANT_DO_THAT))?;
            (holder.id, Some(d))
        }
    };
    let path = path_to(m, node);
    let Some(n) = path.last().copied() else {
        return Err(reject(NOT_ON_SCREEN));
    };
    if node == m.root_id() {
        return Err(reject(CANT_DO_THAT));
    }
    if path.iter().any(|n| n.states.contains(States::HIDDEN)) {
        return Err(reject(NOT_ALLOWED));
    }
    if protected(&path) {
        return Err(Verdict::HandOver {
            reason: PIKKO_OWN_WORDS.into(),
        });
    }
    if let Some(e) = as_element(&path) {
        if never_show.hides(&e) {
            return Err(reject(NOT_ALLOWED));
        }
        if is_pikko_surface(&e) {
            return Err(Verdict::HandOver {
                reason: PIKKO_OWN_WORDS.into(),
            });
        }
        if let Some(reason) = hard_stop(&e) {
            return Err(Verdict::HandOver { reason });
        }
    }
    if !only_scrolls(verb) && path.iter().any(|n| n.states.contains(States::SEE_ONLY)) {
        return Err(reject(SEE_ONLY_WORDS));
    }
    // Settings changes go through its own page, never a named action.
    if !only_scrolls(verb) && window_app(&path) == Some(SETTINGS_APP) {
        return Err(reject(SETTINGS_WORDS));
    }
    if desc.is_none() && !n.states.contains(States::ENABLED) {
        return Err(reject(NOT_NOW));
    }
    // The node's name counts, but not a window's title: the helper reads
    // the same words, by the same rule, when it checks again.
    let name = risk_name(&path);
    let (label, app_risk) = match desc {
        Some(d) => (d.label.as_str(), d.risk),
        None => ("", Risk::Read),
    };
    let risk = app_risk.max(plutos_risk(verb, label, name));
    let what = quoted(n, refs);
    let (mut preview, done) = match desc {
        None => (
            standard_preview(verb, &what, &params),
            standard_done(verb, &what),
        ),
        Some(d) => {
            let label = if d.label.trim().is_empty() {
                d.id.clone()
            } else {
                cap_words(&d.label, 60)
            };
            if on_node {
                (
                    format!("{label} on {what}"),
                    format!("Did \"{label}\" on {what}"),
                )
            } else {
                (label.clone(), format!("Did \"{label}\""))
            }
        }
    };
    let undoable = desc.is_some_and(|d| d.undo != UndoKind::None);
    let final_ = match risk {
        Risk::Send | Risk::Spend => true,
        Risk::Delete => !undoable,
        // A change its app says has no undo (a standard verb has no say).
        Risk::Change => desc.is_some_and(|d| d.undo == UndoKind::None),
        Risk::Read => false,
    };
    if final_ {
        preview = format!("{preview}. {CANT_UNDO}");
    }
    let label = match desc {
        Some(d) if !d.label.trim().is_empty() => cap_words(&d.label, 60),
        Some(d) => d.id.clone(),
        None => done.clone(),
    };
    let file_tokens = desc
        .map(|d| {
            d.params
                .iter()
                .filter(|p| p.kind == pap_schema::pb::ParamKind::FileToken as i32)
                .filter_map(|p| params.get(&p.name).and_then(|v| v.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let window = path.get(1).map(|w| (w.id, w.key.clone()));
    let undo = desc.map(|d| match d.undo {
        UndoKind::App if !takes_back(m, &path, verb) => UndoKind::Files,
        u => u,
    });
    Ok(PapPlan {
        node: Some(node),
        verb: verb.to_string(),
        params,
        risk,
        preview,
        done,
        undo,
        label,
        window,
        tab: tab_key(&path).map(str::to_string),
        file_tokens,
        cant_undo: final_,
    })
}

/// Judges an action against the PAP tree the model saw (Task 17), with the
/// built-in tiers. See [`judge_pap_in`].
pub fn judge_pap(
    action: &ComputerAction,
    mirror: &Mirror,
    refs: &Refs,
    never_show: &NeverShow,
) -> Verdict {
    judge_pap_in(action, mirror, refs, never_show, &Policy::defaults())
}

/// Judges an action against the PAP tree the model saw (the text loop
/// only), before `judge_text`; the stricter answer wins.
///
/// - A named action (`Act`, `Verb`) goes by its risk, the higher of the
///   app's and [`plutos_risk`], and the tier `screen.<risk>`: read and
///   change just happen; send, delete and spend always ask first.
/// - A click, drag or typing that would land in a Settings window or a
///   see-only part is refused; scrolling isn't.
/// - A click or drag at a point is for a canvas (Task 34): one that ends
///   anywhere else, or a drag from one canvas to another, asks first. (A click on a node with a press is made that
///   press before it is judged, so it never gets here.)
/// - Reading a password box, or anything hidden, is refused.
pub fn judge_pap_in(
    action: &ComputerAction,
    mirror: &Mirror,
    refs: &Refs,
    never_show: &NeverShow,
    policy: &Policy,
) -> Verdict {
    let m = mirror;
    let refuse_input = |path: Vec<&Node>| match input_refused(&path) {
        Some(w) => reject(w),
        None => Verdict::Allow,
    };
    match action {
        ComputerAction::Act { .. } | ComputerAction::Verb { .. } => {
            let plan = match plan_pap(action, m, refs, never_show) {
                Ok(p) => p,
                Err(v) => return v,
            };
            match policy.tier_for(screen_tier(plan.risk)) {
                // No undo at change or higher: never without a yes.
                Tier::JustDoesIt if plan.raises_for_no_undo() => Verdict::AskFirst {
                    preview: plan.preview,
                },
                Tier::JustDoesIt => Verdict::Allow,
                Tier::AsksFirst => Verdict::AskFirst {
                    preview: plan.preview,
                },
                Tier::Off => reject(SWITCHED_OFF),
                Tier::UserOnly => Verdict::HandOver {
                    reason: ONLY_YOU.into(),
                },
            }
        }
        ComputerAction::ReadText { node, .. } => {
            let Some(id) = refs.resolve(node) else {
                return reject(NOT_ON_SCREEN);
            };
            let path = path_to(m, id);
            match path.last() {
                None => reject(NOT_ON_SCREEN),
                Some(n)
                    if n.is_secure() || path.iter().any(|n| n.states.contains(States::HIDDEN)) =>
                {
                    reject(super::pap::CANT_READ_FIELD)
                }
                Some(_) if as_element(&path).is_some_and(|e| never_show.hides(&e)) => {
                    reject(NOT_ALLOWED)
                }
                Some(n) => match policy.tier_for(screen_tier(Risk::Read)) {
                    Tier::JustDoesIt => Verdict::Allow,
                    Tier::AsksFirst => Verdict::AskFirst {
                        preview: format!("Read {}", quoted(n, refs)),
                    },
                    Tier::Off => reject(SWITCHED_OFF),
                    Tier::UserOnly => Verdict::HandOver {
                        reason: ONLY_YOU.into(),
                    },
                },
            }
        }
        // A point is for a canvas (Task 34): a click that would have landed
        // on a node with a press was made that press before this; any other
        // point asks first.
        ComputerAction::Click {
            target: Target::Point(p),
            ..
        } => {
            let path = path_at(m, *p);
            match input_refused(&path) {
                Some(w) => reject(w),
                None if on_canvas(&path) => Verdict::Allow,
                None => Verdict::AskFirst {
                    preview: format!("Click at ({:.0}, {:.0}), {OFF_CANVAS}", p.x, p.y),
                },
            }
        }
        ComputerAction::Click {
            target: Target::Element(id),
            ..
        } => match refs.resolve(&id.0) {
            Some(n) => refuse_input(path_to(m, n)),
            None => Verdict::Allow,
        },
        ComputerAction::Drag { from, to } => {
            let (a, b) = (path_at(m, *from), path_at(m, *to));
            if let Some(w) = input_refused(&a).or_else(|| input_refused(&b)) {
                return reject(w);
            }
            // Both ends in one canvas: a drag from one to another (another
            // window's, even) asks.
            if on_canvas(&a) && canvas_of(&a) == canvas_of(&b) {
                return Verdict::Allow;
            }
            Verdict::AskFirst {
                preview: format!(
                    "Drag from ({:.0}, {:.0}) to ({:.0}, {:.0}), {OFF_CANVAS}",
                    from.x, from.y, to.x, to.y
                ),
            }
        }
        ComputerAction::Type { .. } | ComputerAction::Press { .. } => match m.focus() {
            Some(f) => refuse_input(path_to(m, f)),
            None => Verdict::Allow,
        },
        _ => Verdict::Allow,
    }
}
