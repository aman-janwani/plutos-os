//! agentd's `[pap]` table in `~/.config/pikko/config.toml` (the file that
//! has `[models]`). Each key is read on its own: a value that is missing,
//! of the wrong kind or out of range leaves that key at its default, and a
//! file that can't be read or parsed gives the defaults. `text_loop` is the
//! one switch: a value that isn't true or false turns it off.
//!
//! ```toml
//! [pap]
//! text_loop = false         # the text-first loop (on by default)
//! fresh_outline_every = 5   # a whole outline every 5th step
//! thin_min_nodes = 5        # fewer named nodes, and a control without a name: add a picture
//! settle_ms = 150           # quiet this long after an action
//! settle_max_ms = 1000      # but wait no longer than this
//! press_wait_ms = 60000     # a wait for the student's own press, at most
//! show_me_step_ms = 300000  # show-me: how long a step waits for the student
//! invoke_timeout_ms = 2000  # how long an app has to answer
//! canvas_fps = 5            # the pixel cap (helper)
//! tile_px = 64              # damage tiles (helper)
//! max_lines = 400           # outline lines; 0 is no cap
//! max_children = 40         # children of one parent; 0 is no cap
//! bench_log = "/path/to/bench.jsonl"
//! bench_task = "mail-send"  # the bench's labels for its lines (Task 7)
//! bench_run = 3
//! browser_addon = true      # the Firefox add-on's route for web pages (off by default)
//! ```
//!
//! `browser_addon` (ADR-0043) is read twice, from this one file: by agentd,
//! which tells the helper (`PapConfig`), so the helper opens the browser's
//! socket only with it on; and by the add-on's native host
//! (`pikko-browser-host`, [`browser_addon_on`]), which connects to that
//! socket only with it on. Off, web pages are read through the
//! accessibility bridge, under the same site rights and web rules. Only
//! `true` turns it on.

use std::path::{Path, PathBuf};

use pap_tree::{DEFAULT_MAX_CHILDREN, DEFAULT_MAX_LINES, Shape};

use super::wire::{MAX_INVOKE_TIMEOUT_MS, MAX_PRESS_WAIT_MS, MAX_WAIT_MS, PapConfig};

/// The `[pap]` values. Tune values are config, never constants in logic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PapSettings {
    /// `[pap] text_loop`: the model reads the desktop's outline instead of
    /// a screenshot, when the helper can read app trees. On by default on
    /// the PAP branch (the founder, 2026-12-17; it reaches releases with
    /// stage 3 and the apps' rights); `text_loop = false` in a person's
    /// config turns it off. A helper that can't read trees (the Mac's)
    /// keeps today's loop either way.
    pub text_loop: bool,
    /// A whole outline (not a diff) every this many steps. 1 to 40.
    pub fresh_outline_every: u32,
    /// The focused window is thin, and a picture goes too, with fewer nodes
    /// with a name or an action than this, unless its controls are all
    /// named (`is_thin`: a small page that reads fully as text is not thin).
    pub thin_min_nodes: u16,
    /// After an action, the screen is settled once two reads this far apart
    /// are the same. 0 to 5000.
    pub settle_ms: u32,
    /// The longest a settle waits. 0 to `MAX_WAIT_MS` (10000).
    pub settle_max_ms: u32,
    /// The longest a wait for the student's own press lasts (the model's
    /// `pressed …`): it waits for a person. 1000 to `MAX_PRESS_WAIT_MS`
    /// (300000); 60000 by default.
    pub press_wait_ms: u32,
    /// Do-it-yourself mode (Task 33): how long one step waits for the
    /// student to do it before the lesson pauses. 1000 to
    /// `MAX_PRESS_WAIT_MS` (300000); 300000 (5 minutes) by default.
    pub show_me_step_ms: u32,
    /// `[pap] invoke_timeout_ms`: how long an app has to answer a named
    /// action (Task 17). 2000 by default; 100 to 10000 (the helper answers
    /// within its 15 s).
    pub invoke_timeout_ms: u32,
    /// The pixel cap, frames a second (the helper's). 1 to 60.
    pub canvas_fps: u8,
    /// Damage tiles, pixels a side (the helper's). 8 to 1024.
    pub tile_px: u16,
    /// Where the benchmark writes its step timings (Task 7); none by default.
    pub bench_log: Option<PathBuf>,
    /// `[pap] bench_task`: the benchmark's task id on each line it logs.
    /// Only a short plain label (ASCII letters, digits, `.`, `_`, `-`; at
    /// most 64) is taken, so no screen text can ride in it; else empty.
    pub bench_task: String,
    /// `[pap] bench_run`: the benchmark's run number on each line.
    pub bench_run: u32,
    /// `[pap] browser_addon`: the Firefox add-on's route for web pages
    /// (Task 44d). Off by default (ADR-0043: Task 44h measured it short of
    /// its bar); pages are then read through the accessibility bridge.
    pub browser_addon: bool,
    /// The outline's line budget; `None` is no cap (`max_lines = 0`).
    pub max_lines: Option<u32>,
    /// How many children of one parent the outline shows; `None` is no cap
    /// (`max_children = 0`).
    pub max_children: Option<u32>,
}

impl Default for PapSettings {
    fn default() -> Self {
        PapSettings {
            text_loop: true,
            fresh_outline_every: 5,
            thin_min_nodes: 5,
            settle_ms: 150,
            settle_max_ms: 1000,
            press_wait_ms: 60_000,
            show_me_step_ms: 300_000,
            invoke_timeout_ms: 2000,
            canvas_fps: 5,
            tile_px: 64,
            bench_log: None,
            bench_task: String::new(),
            bench_run: 0,
            browser_addon: false,
            max_lines: Some(DEFAULT_MAX_LINES),
            max_children: Some(DEFAULT_MAX_CHILDREN),
        }
    }
}

/// The settings in a config file's text (see [`PapSettings::from_toml`]).
pub fn load_pap_settings(config_toml: &str) -> PapSettings {
    PapSettings::from_toml(config_toml)
}

/// `key`'s integer, if it is one in `range`.
fn int<T: TryFrom<i64>>(
    pap: &toml::Table,
    key: &str,
    range: std::ops::RangeInclusive<i64>,
) -> Option<T> {
    pap.get(key)
        .and_then(toml::Value::as_integer)
        .filter(|v| range.contains(v))
        .and_then(|v| T::try_from(v).ok())
}

/// A bench label: 1 to 64 ASCII letters, digits, `.`, `_` or `-`.
fn is_plain_label(t: &str) -> bool {
    (1..=64).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// An outline cap: a positive number, or 0 for none.
fn cap(pap: &toml::Table, key: &str) -> Option<Option<u32>> {
    int::<u32>(pap, key, 0..=i64::from(u32::MAX)).map(|v| (v > 0).then_some(v))
}

impl PapSettings {
    /// The settings in a config file's text.
    pub fn from_toml(text: &str) -> PapSettings {
        let mut s = PapSettings::default();
        let Ok(table) = text.parse::<toml::Table>() else {
            return s;
        };
        let Some(pap) = table.get("pap").and_then(toml::Value::as_table) else {
            return s;
        };
        let flag = |key: &str| pap.get(key).and_then(toml::Value::as_bool);
        match (pap.get("text_loop"), flag("text_loop")) {
            (_, Some(v)) => s.text_loop = v,
            // An unclear switch fails closed: off, and said in the log.
            (Some(_), None) => {
                s.text_loop = false;
                eprintln!(
                    "The [pap] text_loop setting isn't true or false, so the text loop is off."
                );
            }
            (None, None) => {}
        }
        // Only a plain `true` turns the add-on's route on.
        s.browser_addon = flag("browser_addon") == Some(true);
        if let Some(v) = int(pap, "fresh_outline_every", 1..=40) {
            s.fresh_outline_every = v;
        }
        if let Some(v) = int(pap, "thin_min_nodes", 0..=i64::from(u16::MAX)) {
            s.thin_min_nodes = v;
        }
        if let Some(v) = int(pap, "settle_ms", 0..=5000) {
            s.settle_ms = v;
        }
        if let Some(v) = int(pap, "settle_max_ms", 0..=i64::from(MAX_WAIT_MS)) {
            s.settle_max_ms = v;
        }
        if let Some(v) = int(pap, "press_wait_ms", 1000..=i64::from(MAX_PRESS_WAIT_MS)) {
            s.press_wait_ms = v;
        }
        if let Some(v) = int(pap, "show_me_step_ms", 1000..=i64::from(MAX_PRESS_WAIT_MS)) {
            s.show_me_step_ms = v;
        }
        if let Some(v) = int(
            pap,
            "invoke_timeout_ms",
            100..=i64::from(MAX_INVOKE_TIMEOUT_MS),
        ) {
            s.invoke_timeout_ms = v;
        }
        if let Some(v) = int(pap, "canvas_fps", 1..=60) {
            s.canvas_fps = v;
        }
        if let Some(v) = int(pap, "tile_px", 8..=1024) {
            s.tile_px = v;
        }
        if let Some(v) = pap
            .get("bench_log")
            .and_then(toml::Value::as_str)
            .filter(|p| !p.trim().is_empty())
        {
            s.bench_log = Some(PathBuf::from(v));
        }
        if let Some(v) = pap
            .get("bench_task")
            .and_then(toml::Value::as_str)
            .filter(|t| is_plain_label(t))
        {
            s.bench_task = v.to_string();
        }
        if let Some(v) = int(pap, "bench_run", 0..=i64::from(u32::MAX)) {
            s.bench_run = v;
        }
        if let Some(v) = cap(pap, "max_lines") {
            s.max_lines = v;
        }
        if let Some(v) = cap(pap, "max_children") {
            s.max_children = v;
        }
        s
    }

    /// The settings in agentd's config file; the defaults if it is absent
    /// or unreadable.
    pub fn load(path: &Path) -> PapSettings {
        std::fs::read_to_string(path)
            .map(|t| PapSettings::from_toml(&t))
            .unwrap_or_default()
    }

    /// What the helper is told at session start (F28).
    pub fn helper_config(&self) -> PapConfig {
        PapConfig {
            invoke_timeout_ms: self.invoke_timeout_ms,
            settle_ms: self.settle_ms,
            canvas_fps: self.canvas_fps,
            thin_min_nodes: self.thin_min_nodes,
            tile_px: self.tile_px,
            lesson: false,
            browser_addon: self.browser_addon,
        }
    }

    /// The shape of every read and outline: the outline caps from here (the
    /// same for the whole outline and for each diff).
    pub fn shape(&self) -> Shape {
        Shape {
            max_lines: self.max_lines,
            max_children: self.max_children,
            ..Shape::default()
        }
    }
}

/// agentd's config file, as agentd finds it: `$XDG_CONFIG_HOME/pikko/config.toml`,
/// else `~/.config/pikko/config.toml`. None without either variable.
pub fn config_file() -> Option<PathBuf> {
    let non_empty = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base =
        non_empty("XDG_CONFIG_HOME").or_else(|| non_empty("HOME").map(|h| h.join(".config")))?;
    Some(base.join("pikko").join("config.toml"))
}

/// Whether the Firefox add-on's route for web pages is on now (`[pap]
/// browser_addon` in agentd's config file, read afresh). Off when the file
/// is missing or unreadable.
pub fn browser_addon_on() -> bool {
    config_file().is_some_and(|p| PapSettings::load(&p).browser_addon)
}
