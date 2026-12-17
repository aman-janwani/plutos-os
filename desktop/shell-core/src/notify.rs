//! Notifications: the store behind the shell's `org.freedesktop.Notifications`
//! server (design 9.2.7). Pure and GTK-free; the server
//! (`pikko-shell`'s `services::notifications`) feeds it and sends the
//! signals it reports.
//!
//! - **Banners:** at most [`MAX_BANNERS`] on screen, oldest first; more wait
//!   in a queue and show as banners leave.
//! - **History:** every notification still open, on screen or not, kept in
//!   memory only (never saved), at most [`HISTORY_CAP`] (the oldest goes,
//!   and its app is told). Grouped by app, newest first.
//! - **Holds** ([`HoldReason`]: Focus, the lock screen, presenting, computer
//!   control): while any is on, new notifications go to history only, and
//!   turning one on takes the banners off the screen (into history).
//! - **Quiet hours** are a hold too ([`HoldReason::QuietHours`]), but urgency
//!   `critical` notifications are never held by them, and never by a
//!   per-app rule: they still show. **Per-app rules**
//!   ([`NotificationStore::set_rules`]): an app whose rule has banners off
//!   goes to history only. A banner that shows for an app whose rule has
//!   sound on is counted for the alert sound
//!   ([`NotificationStore::take_sounds`]), once per banner shown.
//! - **Timeouts:** a banner leaves the screen after [`DEFAULT_TIMEOUT`] when
//!   the app leaves it to the server (`expire_timeout` −1, or any negative
//!   value) and stays in history: Pikko advertises `persistence`, so it is
//!   not closed. `0` never expires (the banner stays until dismissed). A
//!   positive timeout is the app's own: the notification *closes* then
//!   ([`CloseReason::Expired`]), counted from when its banner showed (from
//!   its arrival when it was held).
//! - **Outside text:** stored as plain text: no markup is interpreted (a
//!   `<b>` or `<img>` stays those characters), control, bidi-override and
//!   invisible characters are removed (a body keeps its line breaks, at
//!   most [`BODY_LINES`] of them, runs of blank lines made one), the
//!   summary is cut to [`SUMMARY_MAX`] characters and the body to
//!   [`BODY_MAX`], with "…". Nothing here loads anything. The banners and
//!   the history panel get it as [`banners_event`] and [`history_event`].
//!
//! Closings ([`NotificationStore::close`], [`NotificationStore::clear_all`],
//! timeouts, the history cap) are reported by the next
//! [`NotificationStore::tick`], which the server calls after every change
//! and at [`NotificationStore::next_deadline`]. A banner let in from the
//! queue by a close starts its timeout at that tick.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use pikko_bridge::{AppGroup, Event, NotificationAction, NotificationView};
use pikko_syscore::notify_rules::Rules;
use unicode_segmentation::UnicodeSegmentation;

use crate::menubar::{is_bidi_control, is_invisible};

/// Banners on screen at once.
pub const MAX_BANNERS: usize = 3;
/// Notifications kept in memory.
pub const HISTORY_CAP: usize = 200;
/// A summary's length, in characters ("…" included).
pub const SUMMARY_MAX: usize = 200;
/// A body's length, in characters ("…" included).
pub const BODY_MAX: usize = 1000;
/// A body's lines (runs of blank lines count as one).
pub const BODY_LINES: usize = 8;
/// An app's name, in characters.
pub const APP_MAX: usize = 40;
/// An action button's label, in characters.
pub const LABEL_MAX: usize = 40;
/// Action buttons kept per notification (besides `default`).
pub const MAX_ACTIONS: usize = 3;
/// An action key's length, in bytes: longer ones are left out (keys go back
/// to the app exactly as sent, so they are never cut).
pub const KEY_MAX: usize = 128;
/// How long a banner stays when the app leaves it to the server.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// The group name for a notification whose app gave no name.
pub const UNKNOWN_APP: &str = "Unknown app";
/// The action invoked by clicking the notification itself (freedesktop).
pub const DEFAULT_ACTION: &str = "default";

/// A notification as an app sent it (`Notify`), before it is made plain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Incoming {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    /// `(key, label)` pairs, in the app's order.
    pub actions: Vec<(String, String)>,
    /// Milliseconds; −1 (any negative value): the server's default; 0: never.
    pub expire_timeout: i32,
    /// The id of the notification this one replaces, or 0.
    pub replaces_id: u32,
    /// The `desktop-entry` hint (the app's desktop id without `.desktop`).
    pub desktop_entry: Option<String>,
    /// The `urgency` hint was critical (2): quiet hours and per-app rules
    /// never hold it.
    pub critical: bool,
}

/// Why a notification closed (`NotificationClosed`'s reason).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CloseReason {
    /// Its own timeout ran out.
    Expired,
    /// The user dismissed it (or cleared all, or chose one of its actions).
    Dismissed,
    /// The app closed it (`CloseNotification`).
    ClosedByCall,
    /// Anything else (pushed out of a full history).
    Undefined,
}

impl CloseReason {
    /// The freedesktop reason code: 1 expired, 2 dismissed, 3 closed by a
    /// call, 4 undefined.
    pub fn code(self) -> u32 {
        match self {
            CloseReason::Expired => 1,
            CloseReason::Dismissed => 2,
            CloseReason::ClosedByCall => 3,
            CloseReason::Undefined => 4,
        }
    }
}

/// What holds banners back (new notifications go to history only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoldReason {
    /// The Focus setting (GSettings `focus`).
    Focus,
    /// The session is locked (logind's `LockedHint`).
    Locked,
    /// Presenting on another screen.
    Presenting,
    /// The assistant is controlling the computer.
    ComputerControl,
    /// The Slides app is showing a slideshow (`Shell1.SetPresenting`). A
    /// reason of its own, so it never clears, or is cleared by,
    /// [`HoldReason::Presenting`] (the "Present on {monitor}" toggle).
    SlideShow,
    /// Quiet hours (Settings, Notifications & Focus): critical
    /// notifications are not held by it.
    QuietHours,
}

impl HoldReason {
    fn bit(self) -> u8 {
        match self {
            HoldReason::Focus => 1,
            HoldReason::Locked => 2,
            HoldReason::Presenting => 4,
            HoldReason::ComputerControl => 8,
            HoldReason::SlideShow => 16,
            HoldReason::QuietHours => 32,
        }
    }
}

/// A notification as Pikko shows it: plain text only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub id: u32,
    /// The app's name, or [`UNKNOWN_APP`].
    pub app: String,
    pub summary: String,
    /// Line breaks kept (`\n`), nothing else that isn't text.
    pub body: String,
    /// `(key, label)`: the key exactly as the app sent it, the label plain.
    pub actions: Vec<(String, String)>,
    /// A plain desktop id (letters, digits, `.`, `-`, `_`), if the app gave one.
    pub desktop_entry: Option<String>,
}

/// One notification in memory.
#[derive(Debug, Clone)]
struct Item {
    shown: Shown,
    /// Arrival order (kept when replaced in place).
    seq: u64,
    expire_timeout: i32,
    /// It arrived while a hold was on (or its app has banners off).
    held: bool,
    /// Urgency critical.
    critical: bool,
    /// When it closes (a positive timeout) or its banner leaves.
    deadline: Option<Instant>,
}

/// Every notification in memory, the banners on screen and the holds.
#[derive(Debug, Default)]
pub struct NotificationStore {
    /// Oldest first.
    items: Vec<Item>,
    /// Ids on screen, oldest first.
    banners: Vec<u32>,
    /// Ids whose time starts at the next tick: banners let in from the
    /// queue by a close, and queued ones a hold took off.
    unstarted: Vec<u32>,
    /// Ids waiting for a banner, oldest first.
    queue: VecDeque<u32>,
    /// Closings not yet reported by `tick`.
    closed: Vec<(u32, CloseReason)>,
    holds: u8,
    last_id: u32,
    seq: u64,
    /// Per-app rules.
    rules: Rules,
    /// Banners shown since the last [`take_sounds`](NotificationStore::take_sounds)
    /// whose app's rule has sound on.
    sounds: usize,
}

impl NotificationStore {
    /// Adds `n` (made plain) and returns its id. With a `replaces_id` that
    /// is still open, that notification is updated in place and keeps its
    /// id and its place in history: on screen its banner time starts
    /// again, in the queue it waits on, in history only it stays there
    /// quietly unless its summary or body changed (ruling P18), when it
    /// shows again as a new one would. Otherwise it is new: a banner, or
    /// queued, or, while a hold is on, history only.
    pub fn notify(&mut self, n: Incoming, now: Instant) -> u32 {
        let critical = n.critical;
        if n.replaces_id != 0
            && let Some(pos) = self.position(n.replaces_id)
        {
            let id = n.replaces_id;
            let on_screen = self.banners.contains(&id);
            let queued = self.queue.contains(&id);
            let shown = plain(
                id,
                n.app_name,
                n.summary,
                n.body,
                n.actions,
                n.desktop_entry,
            );
            let held = self.suppressed(shown.desktop_entry.as_deref(), critical);
            let wants_sound = self.rules.rule_for(shown.desktop_entry.as_deref()).sound;
            let item = &mut self.items[pos];
            let changed = item.shown.summary != shown.summary || item.shown.body != shown.body;
            item.shown = shown;
            item.critical = critical;
            item.expire_timeout = n.expire_timeout;
            self.unstarted.retain(|&u| u != id);
            if on_screen {
                item.deadline = banner_deadline(n.expire_timeout, now);
            } else if queued {
                item.deadline = None;
            } else if changed {
                // Ruling P18: it says something new, so it alerts again,
                // as a new one would.
                if held {
                    item.held = true;
                    item.deadline = own_deadline(n.expire_timeout, now);
                } else if self.banners.len() < MAX_BANNERS {
                    item.deadline = banner_deadline(n.expire_timeout, now);
                    self.banners.push(id);
                    self.sounds += usize::from(wants_sound);
                } else {
                    item.deadline = None;
                    self.queue.push_back(id);
                }
            } else {
                item.deadline = own_deadline(n.expire_timeout, now);
            }
            return id;
        }
        let id = self.next_id();
        self.seq += 1;
        let shown = plain(
            id,
            n.app_name,
            n.summary,
            n.body,
            n.actions,
            n.desktop_entry,
        );
        let held = self.suppressed(shown.desktop_entry.as_deref(), critical);
        let wants_sound = self.rules.rule_for(shown.desktop_entry.as_deref()).sound;
        let mut item = Item {
            shown,
            seq: self.seq,
            expire_timeout: n.expire_timeout,
            held,
            critical,
            deadline: None,
        };
        if held {
            item.deadline = own_deadline(n.expire_timeout, now);
        } else if self.banners.len() < MAX_BANNERS {
            item.deadline = banner_deadline(n.expire_timeout, now);
            self.banners.push(id);
            self.sounds += usize::from(wants_sound);
        } else {
            self.queue.push_back(id);
        }
        self.items.push(item);
        while self.items.len() > HISTORY_CAP {
            let oldest = self.items[0].shown.id;
            self.remove(oldest, CloseReason::Undefined);
        }
        id
    }

    /// Closes `id` for `reason`: off the screen, out of the queue and out
    /// of history. Reported by the next [`tick`](Self::tick); an id that
    /// isn't open is ignored.
    pub fn close(&mut self, id: u32, reason: CloseReason) {
        self.remove(id, reason);
    }

    /// The banners on screen, oldest first (at most [`MAX_BANNERS`]).
    pub fn banners(&self) -> Vec<Shown> {
        self.banners
            .iter()
            .filter_map(|&id| self.position(id).map(|p| self.items[p].shown.clone()))
            .collect()
    }

    /// How many wait for a banner.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Every open notification, grouped by app: the app with the newest
    /// one first, and in each group newest first.
    pub fn history(&self) -> Vec<(String, Vec<Shown>)> {
        let mut groups: Vec<(String, Vec<Shown>)> = Vec::new();
        let mut newest: Vec<&Item> = self.items.iter().collect();
        newest.sort_by_key(|i| std::cmp::Reverse(i.seq));
        for item in newest {
            match groups.iter_mut().find(|(app, _)| *app == item.shown.app) {
                Some((_, list)) => list.push(item.shown.clone()),
                None => groups.push((item.shown.app.clone(), vec![item.shown.clone()])),
            }
        }
        groups
    }

    /// How many open notifications arrived while a hold was on (they never
    /// showed as banners).
    pub fn held(&self) -> u32 {
        u32::try_from(self.items.iter().filter(|i| i.held).count()).unwrap_or(u32::MAX)
    }

    /// Whether `id` is open and has the action `key` (the only actions the
    /// server sends back).
    pub fn has_action(&self, id: u32, key: &str) -> bool {
        self.position(id)
            .is_some_and(|p| self.items[p].shown.actions.iter().any(|(k, _)| k == key))
    }

    /// Whether the hold `reason` is on.
    pub fn holding(&self, reason: HoldReason) -> bool {
        self.holds & reason.bit() != 0
    }

    /// Turns one hold on or off. Turning one on takes the banners and the
    /// queue off the screen (they stay in history); turning the last one
    /// off shows nothing that was held.
    pub fn set_hold(&mut self, reason: HoldReason, on: bool) {
        if on {
            self.holds |= reason.bit();
            // Quiet hours leave critical notifications on the screen (and
            // in the queue); every other hold takes them off too.
            let spare = reason == HoldReason::QuietHours;
            let (kept, off): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.banners)
                .into_iter()
                .partition(|&id| spare && self.is_critical(id));
            self.banners = kept;
            let (kept_queue, off_queue): (VecDeque<u32>, VecDeque<u32>) =
                std::mem::take(&mut self.queue)
                    .into_iter()
                    .partition(|&id| spare && self.is_critical(id));
            self.queue = kept_queue;
            // Off the screen: a banner keeps only its own timeout (as it
            // was set when it showed); a queued one's starts at the next
            // tick.
            for id in off {
                if let Some(p) = self.items.iter().position(|i| i.shown.id == id)
                    && !self.unstarted.contains(&id)
                {
                    let item = &mut self.items[p];
                    if item.expire_timeout <= 0 {
                        item.deadline = None;
                    }
                }
            }
            self.unstarted.extend(off_queue);
        } else {
            self.holds &= !reason.bit();
        }
    }

    /// Replaces the per-app rules. Notifications already shown stay as they
    /// are; the rules apply to the ones that arrive from now on.
    pub fn set_rules(&mut self, rules: Rules) {
        self.rules = rules;
    }

    /// How many banners were shown (for an app whose rule has sound on)
    /// since the last call: the shell plays the alert that many times.
    pub fn take_sounds(&mut self) -> usize {
        std::mem::take(&mut self.sounds)
    }

    fn is_critical(&self, id: u32) -> bool {
        self.position(id).is_some_and(|p| self.items[p].critical)
    }

    /// Whether a holding hold applies to a notification: quiet hours do not
    /// apply to a critical one.
    fn blocked(&self, critical: bool) -> bool {
        let holds = if critical {
            self.holds & !HoldReason::QuietHours.bit()
        } else {
            self.holds
        };
        holds != 0
    }

    /// Whether a new notification from `desktop_entry` goes to history only:
    /// a hold applies, or (not critical) its app has banners off.
    fn suppressed(&self, desktop_entry: Option<&str>, critical: bool) -> bool {
        self.blocked(critical) || (!critical && !self.rules.rule_for(desktop_entry).banners)
    }

    /// Moves time to `now`: banners whose time is up leave the screen (into
    /// history), notifications whose own timeout ran out close, banners let
    /// in from the queue start their time. Returns every closing since the
    /// last tick, in order, for `NotificationClosed`.
    pub fn tick(&mut self, now: Instant) -> Vec<(u32, CloseReason)> {
        for id in std::mem::take(&mut self.unstarted) {
            if let Some(p) = self.position(id) {
                let on_screen = self.banners.contains(&id);
                let item = &mut self.items[p];
                item.deadline = if on_screen {
                    banner_deadline(item.expire_timeout, now)
                } else {
                    own_deadline(item.expire_timeout, now)
                };
            }
        }
        let due: Vec<u32> = self
            .items
            .iter()
            .filter(|i| i.deadline.is_some_and(|d| d <= now))
            .map(|i| i.shown.id)
            .collect();
        for id in due {
            let Some(p) = self.position(id) else { continue };
            if self.items[p].expire_timeout > 0 {
                self.remove(id, CloseReason::Expired);
            } else {
                self.items[p].deadline = None;
                self.banners.retain(|&b| b != id);
            }
        }
        self.fill(Some(now));
        std::mem::take(&mut self.closed)
    }

    /// When [`tick`](Self::tick) next has something to do, if ever.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.items.iter().filter_map(|i| i.deadline).min()
    }

    /// Closes every notification (dismissed), reported by the next tick.
    pub fn clear_all(&mut self) {
        let ids: Vec<u32> = self.items.iter().map(|i| i.shown.id).collect();
        for id in ids {
            self.remove(id, CloseReason::Dismissed);
        }
    }

    fn position(&self, id: u32) -> Option<usize> {
        self.items.iter().position(|i| i.shown.id == id)
    }

    /// A new id: never 0, never one that is open.
    fn next_id(&mut self) -> u32 {
        loop {
            self.last_id = self.last_id.wrapping_add(1);
            if self.last_id != 0 && self.position(self.last_id).is_none() {
                return self.last_id;
            }
        }
    }

    fn remove(&mut self, id: u32, reason: CloseReason) {
        let Some(p) = self.position(id) else { return };
        self.items.remove(p);
        self.banners.retain(|&b| b != id);
        self.unstarted.retain(|&b| b != id);
        self.queue.retain(|&q| q != id);
        self.closed.push((id, reason));
        self.fill(None);
    }

    /// Lets queued notifications in while there is room (none while held, but
    /// a critical one is not held by quiet hours).
    /// With `now` their time starts; without, at the next tick.
    fn fill(&mut self, now: Option<Instant>) {
        while self.banners.len() < MAX_BANNERS {
            let Some(&front) = self.queue.front() else {
                break;
            };
            if self.blocked(self.is_critical(front)) {
                break;
            }
            self.queue.pop_front();
            let id = front;
            let Some(p) = self.position(id) else { continue };
            self.banners.push(id);
            let sound = self
                .rules
                .rule_for(self.items[p].shown.desktop_entry.as_deref())
                .sound;
            self.sounds += usize::from(sound);
            match now {
                Some(now) => {
                    let item = &mut self.items[p];
                    item.deadline = banner_deadline(item.expire_timeout, now);
                }
                None => self.unstarted.push(id),
            }
        }
    }
}

/// When a banner shown at `now` leaves (or, with a positive timeout, closes).
fn banner_deadline(expire_timeout: i32, now: Instant) -> Option<Instant> {
    match expire_timeout {
        0 => None,
        t if t < 0 => Some(now + DEFAULT_TIMEOUT),
        t => Some(now + Duration::from_millis(u64::from(t.unsigned_abs()))),
    }
}

/// When a notification not on screen closes: only by its own timeout.
fn own_deadline(expire_timeout: i32, now: Instant) -> Option<Instant> {
    (expire_timeout > 0)
        .then(|| now + Duration::from_millis(u64::from(expire_timeout.unsigned_abs())))
}

fn plain(
    id: u32,
    app: String,
    summary: String,
    body: String,
    actions: Vec<(String, String)>,
    desktop_entry: Option<String>,
) -> Shown {
    let app = plain_line(&app, APP_MAX);
    let mut kept: Vec<(String, String)> = Vec::new();
    for (key, label) in actions {
        if key.is_empty() || key.len() > KEY_MAX || kept.iter().any(|(k, _)| *k == key) {
            continue;
        }
        let buttons = kept.iter().filter(|(k, _)| k != DEFAULT_ACTION).count();
        if key != DEFAULT_ACTION && buttons >= MAX_ACTIONS {
            continue;
        }
        let label = plain_line(&label, LABEL_MAX);
        kept.push((key, label));
    }
    Shown {
        id,
        app: if app.is_empty() {
            UNKNOWN_APP.to_owned()
        } else {
            app
        },
        summary: plain_line(&summary, SUMMARY_MAX),
        body: plain_text(&body, BODY_MAX, true),
        actions: kept,
        desktop_entry: desktop_entry.filter(|d| {
            !d.is_empty()
                && d.len() <= 255
                && !d.starts_with('.')
                && d.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        }),
    }
}

/// One line of plain text: line breaks and tabs become spaces.
fn plain_line(s: &str, max: usize) -> String {
    plain_text(s, max, false)
}

/// `s` as plain text of at most `max` characters: `\r\n` and `\r` are
/// line breaks; line breaks are kept with `lines` (else they and tabs
/// become a space); every other control character, bidi control and
/// invisible separator is removed; white space around is trimmed. With
/// `lines`, white space at the end of each line goes, runs of blank lines
/// become one and at most [`BODY_LINES`] lines are kept. A longer text is
/// cut at a grapheme boundary and ends with "…" (white space alone past
/// the limit doesn't make it longer). It stops reading `s` a little past
/// `max` characters that aren't white space, so white space alone may be
/// read to its end (the server bounds every string first).
fn plain_text(s: &str, max: usize, lines: bool) -> String {
    let mut clean = String::new();
    // Characters other than white space.
    let mut count = 0usize;
    let mut longer = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                '\n'
            }
            c => c,
        };
        let c = match c {
            '\n' if lines => '\n',
            '\n' | '\t' => ' ',
            c if c.is_control() || is_bidi_control(c) || is_invisible(c) => continue,
            c => c,
        };
        if c.is_whitespace() {
            if !clean.is_empty() {
                clean.push(c);
            }
            continue;
        }
        // A few more than `max`: enough to know it is longer once trimmed.
        if count > max + 64 {
            longer = true;
            break;
        }
        clean.push(c);
        count += 1;
    }
    let mut text = clean.trim_end().to_owned();
    if lines {
        let (kept, cut) = clamp_lines(&text, BODY_LINES);
        text = kept;
        longer |= cut;
    }
    if !longer && text.chars().count() <= max {
        return text;
    }
    let mut out = String::new();
    let mut used = 0usize;
    for g in text.graphemes(true) {
        let n = g.chars().count();
        if used + n > max.saturating_sub(1) {
            break;
        }
        out.push_str(g);
        used += n;
    }
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// `text`'s lines with white space at their ends removed and runs of blank
/// lines made one, at most `max` of them; true when lines were left out.
fn clamp_lines(text: &str, max: usize) -> (String, bool) {
    let mut kept: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end();
        if line.is_empty() && kept.last().is_some_and(|l| l.is_empty()) {
            continue;
        }
        if kept.len() == max {
            return (kept.join("\n"), true);
        }
        kept.push(line);
    }
    (kept.join("\n"), false)
}

/// A notification as banners and the history panel show it: the actions
/// with a label are buttons; `default` makes the notification clickable.
pub fn view(shown: &Shown) -> NotificationView {
    NotificationView {
        id: shown.id,
        app: shown.app.clone(),
        summary: shown.summary.clone(),
        body: shown.body.clone(),
        actions: shown
            .actions
            .iter()
            .filter(|(key, label)| key != DEFAULT_ACTION && !label.is_empty())
            .map(|(key, label)| NotificationAction {
                action: key.clone(),
                label: label.clone(),
            })
            .collect(),
        clickable: shown.actions.iter().any(|(key, _)| key == DEFAULT_ACTION),
    }
}

/// The `banners` event: the banners on screen, oldest first.
pub fn banners_event(store: &NotificationStore) -> Event {
    Event::Banners(store.banners().iter().map(view).collect())
}

/// The `history` event: every notification in memory, grouped by app (the
/// app with the newest one first, each group newest first).
pub fn history_event(store: &NotificationStore) -> Event {
    Event::History(
        store
            .history()
            .into_iter()
            .map(|(app, items)| AppGroup {
                app,
                notifications: items.iter().map(view).collect(),
            })
            .collect(),
    )
}
