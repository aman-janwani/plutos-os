//! When a background tab is put to sleep (design section 5). Stub: Task 45f
//! step 1 (the tests come first).

use std::path::Path;

use crate::TabId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabState {
    pub id: TabId,
    pub awake: bool,
    pub front: bool,
    pub last_shown_ms: u64,
    pub playing: bool,
    pub assistant: bool,
    pub asks_before_close: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    pub total_kb: u64,
    pub available_kb: u64,
    pub pressure_some_avg10: f32,
}

pub fn read_memory(_proc_root: &Path) -> Memory {
    Memory {
        total_kb: 1,
        available_kb: 1,
        pressure_some_avg10: 0.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepPolicy {
    pub idle_ms: u64,
    pub low_available: f32,
    pub max_awake_8gb: usize,
}

impl Default for SleepPolicy {
    fn default() -> Self {
        SleepPolicy {
            idle_ms: 0,
            low_available: 0.0,
            max_awake_8gb: 0,
        }
    }
}

impl SleepPolicy {
    pub fn next(&self, _tabs: &[TabState], _mem: &Memory, _now_ms: u64) -> Vec<TabId> {
        Vec::new()
    }
}
