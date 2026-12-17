//! `org.pikkoos.Shell.ComputerControl1`, the pure parts: who may call it,
//! what the computer-control bar shows and holds, the events the helper
//! takes, whether the screen is being shared, and how an app name is
//! resolved. The service itself (D-Bus, logind, `pw-dump`) is in
//! `pikko-shell`.
//!
//! Known limit (R27): the caller check cannot stop a same-user program
//! that copies a binary under the helper's and agentd's names.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use pikko_bridge::Event;

pub const BUS_NAME: &str = "org.pikkoos.Shell";
pub const PATH: &str = "/org/pikkoos/Shell/ComputerControl1";
pub const INTERFACE: &str = "org.pikkoos.Shell.ComputerControl1";
/// The error every refusal of a well-formed call carries.
pub const ERROR_FAILED: &str = "org.pikkoos.Shell.Error.Failed";
pub const ERROR_DENIED: &str = "org.freedesktop.DBus.Error.AccessDenied";

/// The interface, as the shell registers it.
pub const XML: &str = r#"<node>
  <interface name="org.pikkoos.Shell.ComputerControl1">
    <method name="Bar">
      <arg name="state" type="s" direction="in"/>
      <arg name="text" type="s" direction="in"/>
    </method>
    <method name="TakeEvents">
      <arg name="events" type="as" direction="out"/>
    </method>
    <method name="Guard">
      <arg name="locked" type="b" direction="out"/>
      <arg name="shared" type="b" direction="out"/>
      <arg name="system_prompt" type="b" direction="out"/>
      <arg name="protected_focus" type="b" direction="out"/>
      <arg name="protected" type="a(dddds)" direction="out"/>
    </method>
    <method name="OpenApp">
      <arg name="name" type="s" direction="in"/>
    </method>
    <method name="TeachMarks">
      <arg name="json" type="s" direction="in"/>
    </method>
    <method name="TeachHide">
      <arg name="teach_hidden_until" type="t" direction="out"/>
    </method>
    <method name="TeachShow">
      <arg name="teach_hidden_until" type="t" direction="in"/>
    </method>
  </interface>
</node>"#;

/// The only program that may call: this executable file name, started by
/// a process with this `comm`.
pub const HELPER_EXE: &str = "pikko-input-helper";
pub const PARENT_COMM: &str = "agentd";

/// The caller is the input helper, started by agentd. pikko-labwc lets only
/// the same program bind plutos_agent_consumer_v1 (`bind_rule` in
/// os/pikko-labwc/patches/0012-plutos-agent.patch): keep the two in step.
pub fn caller_ok(exe_name: &str, parent_comm: &str) -> bool {
    exe_name == HELPER_EXE && parent_comm == PARENT_COMM
}

/// A bar with no call from the helper for this long is hidden: agentd or the
/// helper has died (the watchdog).
pub const SILENCE_LIMIT: Duration = Duration::from_secs(2);

/// Longest bar text shown, in characters.
pub const TEXT_MAX: usize = 200;
/// Most events kept for the helper to take.
pub const EVENTS_MAX: usize = 64;

/// What the bar is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BarState {
    #[default]
    Hidden,
    /// Only the dot in the menu bar.
    Looking,
    Working,
    Paused,
    NeedsYou,
}

impl BarState {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "hidden" => Self::Hidden,
            "looking" => Self::Looking,
            "working" => Self::Working,
            "paused" => Self::Paused,
            "needs_you" => Self::NeedsYou,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Looking => "looking",
            Self::Working => "working",
            Self::Paused => "paused",
            Self::NeedsYou => "needs_you",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CcError {
    UnknownState,
}

impl CcError {
    /// Plain words for the caller.
    pub fn words(&self) -> &'static str {
        match self {
            CcError::UnknownState => "That isn't a state the bar knows.",
        }
    }
}

/// What the shell shows for the current state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarView {
    pub state: BarState,
    /// Plain, short text for the bar ("" when hidden or only looking).
    pub text: String,
    /// The menu bar's dot, "Pikko is looking at your screen".
    pub looking: bool,
    /// The bar is on screen.
    pub bar: bool,
    /// Banners are held back (`HoldReason::ComputerControl`).
    pub hold: bool,
}

/// A button on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarPress {
    Stop,
    Pause,
    Resume,
}

impl BarPress {
    fn word(self) -> &'static str {
        match self {
            BarPress::Stop => "stop",
            BarPress::Pause => "pause",
            BarPress::Resume => "resume",
        }
    }
}

#[derive(Debug, Default)]
pub struct CcState {
    view: BarView,
    events: VecDeque<String>,
    /// When the helper last called `Bar`, `TakeEvents` or `Guard`.
    heard: Option<Instant>,
    /// When the helper's bus name went away (cleared by its next call).
    vanished: Option<Instant>,
}

impl CcState {
    pub fn view(&self) -> &BarView {
        &self.view
    }

    /// Follows `Bar(state, text)`. `looking` shows only the dot;
    /// `working`, `paused` and `needs_you` show the bar and turn the hold
    /// on; `hidden` frees both.
    pub fn apply_bar(&mut self, state: &str, text: &str, now: Instant) -> Result<BarView, CcError> {
        let state = BarState::parse(state).ok_or(CcError::UnknownState)?;
        let bar = matches!(
            state,
            BarState::Working | BarState::Paused | BarState::NeedsYou
        );
        self.heard = Some(now);
        self.vanished = None;
        self.view = BarView {
            state,
            text: if bar { plain(text) } else { String::new() },
            looking: state == BarState::Looking,
            bar,
            hold: bar,
        };
        Ok(self.view.clone())
    }

    /// The helper called (any method): it is alive.
    pub fn heard(&mut self, now: Instant) {
        self.heard = Some(now);
        self.vanished = None;
    }

    /// The helper's bus name has no owner any more.
    pub fn helper_vanished(&mut self, now: Instant) {
        self.vanished.get_or_insert(now);
    }

    /// Whether agentd or the helper is gone: a bar (`working`, `paused`,
    /// `needs_you`) with no call from the helper for [`SILENCE_LIMIT`], or
    /// anything but `hidden` (the looking dot too) whose helper's bus name
    /// has been gone that long. A look is not judged by silence (it waits on
    /// the model without calling).
    pub fn helper_overdue(&self, now: Instant) -> bool {
        let long = |at: Instant| now.saturating_duration_since(at) > SILENCE_LIMIT;
        let shown = self.view.bar || self.view.looking;
        (self.view.bar && self.heard.is_some_and(long))
            || (shown && self.vanished.is_some_and(long))
    }

    /// The events since the last call: `stop`, `pause`, `resume`.
    pub fn take_events(&mut self) -> Vec<String> {
        self.events.drain(..).collect()
    }

    /// A button was pressed on the bar. A press the helper hasn't taken yet
    /// is not queued twice (a double-click is one press).
    pub fn on_bar_press(&mut self, what: BarPress) {
        if self.events.back().is_some_and(|last| last == what.word()) {
            return;
        }
        if self.events.len() >= EVENTS_MAX {
            self.events.pop_front();
        }
        self.events.push_back(what.word().to_owned());
    }
}

/// What the bar says about itself in `working` and `paused`.
pub const HEADLINE: &str = "Plutos is using your computer";

/// The `cc_bar` event for the bar's page, or `None` when no bar shows
/// (`hidden`, `looking`: the page is freed). In `needs_you` the helper's
/// own text is the line and there is no step.
pub fn bar_event(view: &BarView) -> Option<Event> {
    if !view.bar {
        return None;
    }
    let (text, step) = if view.state == BarState::NeedsYou {
        (view.text.clone(), String::new())
    } else {
        (HEADLINE.to_owned(), view.text.clone())
    };
    Some(Event::CcBar {
        kind: view.state.name().to_owned(),
        text,
        step,
    })
}

/// While paused the bar holds the keyboard exclusively (Esc stops the
/// session); otherwise it takes none.
pub fn keyboard_exclusive(view: &BarView) -> bool {
    view.state == BarState::Paused
}

/// Text from outside, made plain and short.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(TEXT_MAX)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Whether anything other than Pikko is capturing the screen or a camera:
/// any `Video/Source`-class node that is running and not owned by
/// `own_pid`. Best effort (R12): unreadable output says false, and says so
/// on stderr.
pub fn share_probe(pw_dump_json: &str, own_pid: u32) -> bool {
    crate::sharing::probe(pw_dump_json, Some(own_pid))
}

/// The desktop id of the app called `name` (exact, case-insensitive,
/// among `(desktop id, display name)`), or plain words for why not.
pub fn resolve_app(name: &str, apps: &[(String, String)]) -> Result<String, String> {
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return Err("No app was named.".to_owned());
    }
    let mut hits = apps.iter().filter(|(_, n)| n.to_lowercase() == want);
    match (hits.next(), hits.next()) {
        (Some((id, _)), None) => Ok(id.clone()),
        (None, _) => Err("That app isn't installed.".to_owned()),
        _ => Err("More than one app has that name.".to_owned()),
    }
}
