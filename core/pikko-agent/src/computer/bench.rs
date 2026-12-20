//! The benchmark's step timings (Task 7), and how an action was done when it
//! wasn't done by name ([`Fallback`], which Task 17 also sends on the
//! helper wire).
//!
//! Both loops time each step's parts and hand one [`StepTiming`] to
//! `SessionDeps::bench`. With `[pap] bench_log` set, that is a
//! [`JsonlSink`]: one JSON line per step, appended. Step 0 is the
//! calibration call (one per session: the path's own prompt and tools, the
//! goal, an empty outline, no picture, no history), whose tokens are the
//! fixed part of every call. A step the person said yes to finishes on a
//! line of its own with the same step number and no model call.
//!
//! The log never holds screen text, names or values: a line is numbers,
//! two enums and the harness's own task label (a short plain word, see
//! `PapSettings::bench_task`).

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::pap::PapSettings;

/// The input an action fell back to, when its app didn't do it by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    /// A click at the centre of the node.
    Point,
    /// The verb's own keyboard shortcut.
    Shortcut,
    /// A click on what the picture showed (stage 4).
    Picture,
    /// A click at a point the model guessed (stage 4).
    GuessedPoint,
}

/// Which loop a step ran on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchPath {
    /// Today's loop: a picture and the element list every step.
    Screenshot,
    /// The text-first loop on PAP outlines and diffs (Task 5).
    Pap,
}

/// One step's timings. Times are wall-clock milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepTiming {
    pub path: BenchPath,
    /// The harness's task id (`[pap] bench_task`), or empty.
    pub task: String,
    /// The harness's run number (`[pap] bench_run`).
    pub run: u32,
    /// The model call this step made (1 is the first); 0 is calibration.
    pub step: u32,
    /// Reading the screen: the picture and element list, or the PAP read
    /// (and a picture when one goes too).
    pub read_ms: f64,
    /// Redacting the picture and building the outline or diff.
    pub redact_ms: f64,
    /// The model call.
    pub model_ms: f64,
    /// Checking and doing the action (the helper's part included).
    pub act_ms: f64,
    /// Waiting for the screen to settle after it (the PAP loop's settle).
    pub settle_ms: f64,
    /// The settle's reads of the screen (part of `settle_ms`): how many,
    /// and their time. Counts only.
    #[serde(default)]
    pub settle_reads: u32,
    #[serde(default)]
    pub settle_read_ms: f64,
    /// How many times a settle read found the screen changed: 0 since a
    /// settle is a wait in the helper (Task 29).
    #[serde(default)]
    pub settle_changes: u32,
    /// Wait-for latency (stage 4, Task 30): from the app's idle frame to
    /// agentd waking from its wait, when an app said idle after this step's
    /// action began. Only test builds of apps stamp their idle frames
    /// (`Settle.test_sent_unix_us`), and only test builds of agentd and the
    /// helper use the stamp (ADR-0038), so this is null anywhere else. When
    /// a step waits more than once, its last wait with a stamp counts.
    #[serde(default)]
    pub idle_wake_ms: Option<f64>,
    /// From that idle frame to the screen's last change before it settled,
    /// when the frame came during the wait (null when it came before).
    #[serde(default)]
    pub idle_stable_ms: Option<f64>,
    /// The model's input tokens, when it said.
    pub prompt_tokens: Option<u64>,
    /// What the step sent the model about the screen: the picture and the
    /// element list, or the outline or diff text (and any picture).
    pub screen_bytes: u64,
    /// A picture went to the model.
    pub picture: bool,
    /// The action was not done by name (PAP path only).
    pub fallback: Option<Fallback>,
}

/// Where step timings go. Never fails a session.
pub trait BenchSink: Send + Sync {
    fn step(&self, t: &StepTiming);

    /// False for a sink that keeps nothing: the session then makes no
    /// calibration call.
    fn on(&self) -> bool {
        true
    }
}

/// Keeps nothing (the default).
pub struct NoBench;

impl BenchSink for NoBench {
    fn step(&self, _t: &StepTiming) {}
    fn on(&self) -> bool {
        false
    }
}

/// Appends one JSON line per step to this file (created private to the
/// user). A write that fails is dropped.
pub struct JsonlSink(pub PathBuf);

impl BenchSink for JsonlSink {
    fn step(&self, t: &StepTiming) {
        let Ok(mut line) = serde_json::to_string(t) else {
            return;
        };
        line.push('\n');
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Ok(mut f) = opts.open(&self.0) {
            // One write, so lines from two sessions never interleave.
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// The sink `[pap] bench_log` asks for: a [`JsonlSink`], else [`NoBench`].
pub fn sink_for(settings: &PapSettings) -> Arc<dyn BenchSink> {
    match &settings.bench_log {
        Some(path) => Arc::new(JsonlSink(path.clone())),
        None => Arc::new(NoBench),
    }
}
