//! When a background tab is put to sleep (design section 5, "Cost on an 8 GB
//! laptop").
//!
//! A tab sleeps:
//! - after 10 minutes in the background;
//! - when memory runs low (under 15% available, or `/proc/pressure/memory`
//!   says the computer is waiting on memory), one at a time, oldest first,
//!   until memory is back above 15%;
//! - beyond 6 awake tabs on an 8 GB laptop (12 on 16 GB, and so on).
//!
//! Never asleep: the front tab, and a tab in use ([`in_use`]): media playing
//! (even muted), a camera, microphone or screen in use, an upload, keys or an
//! assistant's value since the page loaded (typed text is never lost), the
//! assistant's working tab, a page that asks before closing, a pinned tab, a
//! popup and its opener.
//!
//! This is the decision only. Putting a tab to sleep (saving its history,
//! closing its view) is `pikko-browser`'s `sleep.rs`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{TabId, TabState};

/// How much memory the browser may still use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    /// 0 when it could not be read (the low-memory rule then waits).
    pub total_kb: u64,
    pub available_kb: u64,
    /// `some avg10` of the memory pressure: the share of the last 10 s in
    /// which some task waited for memory, in percent.
    pub pressure_some_avg10: f32,
}

/// Memory pressure at or above this (`some avg10`, percent) counts as memory
/// running low, whatever is available.
pub const PRESSURE_LOW: f32 = 10.0;

const GIB_KB: u64 = 1024 * 1024;

/// Reads how much memory is left from `proc_root` (normally `/proc`):
/// `meminfo` and `pressure/memory`, narrowed by the memory limit of the
/// process's control group and its parents (a container or a systemd slice
/// with `MemoryMax=`), which live under `<proc_root>/../sys/fs/cgroup`.
pub fn read_memory(proc_root: &Path) -> Memory {
    let meminfo = fs::read_to_string(proc_root.join("meminfo")).unwrap_or_default();
    let mut total_kb = meminfo_kb(&meminfo, "MemTotal:").unwrap_or(0);
    let mut available_kb = meminfo_kb(&meminfo, "MemAvailable:").unwrap_or(0);
    let mut pressure = fs::read_to_string(proc_root.join("pressure/memory"))
        .ok()
        .and_then(|t| some_avg10(&t))
        .unwrap_or(0.0);

    for dir in cgroup_dirs(proc_root) {
        let read = |name: &str| fs::read_to_string(dir.join(name)).ok();
        if let Some(p) = read("memory.pressure").and_then(|t| some_avg10(&t)) {
            pressure = pressure.max(p);
        }
        let Some(limit) = read("memory.max").and_then(|t| t.trim().parse::<u64>().ok()) else {
            continue; // "max", or no memory controller here
        };
        let limit_kb = limit / 1024;
        let used_kb = read("memory.current")
            .and_then(|t| t.trim().parse::<u64>().ok())
            .unwrap_or(0)
            / 1024;
        // Page cache the kernel drops first does not count as used.
        let cache_kb = read("memory.stat")
            .and_then(|t| stat_field(&t, "inactive_file"))
            .unwrap_or(0)
            / 1024;
        let free_kb = limit_kb.saturating_sub(used_kb.saturating_sub(cache_kb));
        if total_kb == 0 || limit_kb < total_kb {
            total_kb = limit_kb;
        }
        if available_kb == 0 || free_kb < available_kb {
            available_kb = free_kb;
        }
    }
    Memory {
        total_kb,
        available_kb: available_kb.min(total_kb),
        pressure_some_avg10: pressure,
    }
}

fn meminfo_kb(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
}

fn stat_field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(' ')?;
        (k == key).then(|| v.trim().parse().ok())?
    })
}

/// `some avg10=<x>` of a pressure file.
fn some_avg10(text: &str) -> Option<f32> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))
        .and_then(|v| v.parse().ok())
}

/// The process's cgroup v2 folder and its parents, deepest first.
fn cgroup_dirs(proc_root: &Path) -> Vec<PathBuf> {
    let Some(base) = proc_root.parent().map(|r| r.join("sys/fs/cgroup")) else {
        return Vec::new();
    };
    let Some(path) = fs::read_to_string(proc_root.join("self/cgroup"))
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("0::").map(str::to_owned))
        })
    else {
        return Vec::new();
    };
    let parts: Vec<&str> = path
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    (0..=parts.len())
        .rev()
        .map(|n| parts[..n].iter().fold(base.clone(), |d, p| d.join(p)))
        .collect()
}

/// Something on the tab is in use: it never sleeps, and is never stopped.
pub fn in_use(t: &TabState) -> bool {
    t.playing
        || t.assistant
        || t.asks_before_close
        || t.capturing
        || t.uploading
        || t.typed
        || t.pinned
        || t.paired
}

/// What to do about a tab's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryUse {
    Fine,
    /// Over the limit, but the person sees it or uses it: tell them ("This
    /// page is using a lot of memory"), never stop it.
    Notice,
    /// Over the limit in the back, unused: stop its page.
    Stop,
}

/// The memory rule for one tab, from the memory its web process reported
/// (`None`: not known yet). The tab the person sees is never stopped, nor
/// one in use ([`in_use`]); a background tab over the limit is.
pub fn memory_use(t: &TabState, memory_kb: Option<u64>, limit_kb: u64) -> MemoryUse {
    match memory_kb {
        Some(kb) if t.awake && kb > limit_kb => {
            if t.front || in_use(t) {
                MemoryUse::Notice
            } else {
                MemoryUse::Stop
            }
        }
        _ => MemoryUse::Fine,
    }
}

/// Two addresses may share WebKit's processes (a site's service and shared
/// workers run in one of its pages' processes): the same host by number, or
/// the same last two labels of the name. Wider than the real registrable
/// domain (`a.co.uk` and `b.co.uk` count as one), which only errs toward
/// keeping a process.
pub fn same_site(a: &str, b: &str) -> bool {
    match (site_key(a), site_key(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn site_key(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let by_number = host.contains(':') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let labels: Vec<&str> = host.split('.').collect();
    if by_number || labels.len() <= 2 {
        return Some(host);
    }
    Some(labels[labels.len() - 2..].join("."))
}

/// When tabs sleep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepPolicy {
    /// A background tab sleeps after this long unseen: 10 minutes.
    pub idle_ms: u64,
    /// Below this share of memory available, the oldest tab sleeps: 0.15.
    pub low_available: f32,
    /// At most this many tabs awake on an 8 GB laptop: 6. A bigger computer
    /// keeps as many more per 8 GB.
    pub max_awake_8gb: usize,
}

impl Default for SleepPolicy {
    fn default() -> Self {
        SleepPolicy {
            idle_ms: 600_000,
            low_available: 0.15,
            max_awake_8gb: 6,
        }
    }
}

impl SleepPolicy {
    /// How many tabs may be awake with this much memory: `max_awake_8gb` per
    /// 8 GB, counting a computer that shows 6 to 13.9 GB as 8 GB (the
    /// graphics keep some). Unknown memory counts as 8 GB.
    pub fn max_awake(&self, mem: &Memory) -> usize {
        let eights = ((mem.total_kb + 2 * GIB_KB) / (8 * GIB_KB)).max(1);
        self.max_awake_8gb
            .saturating_mul(usize::try_from(eights).unwrap_or(usize::MAX))
    }

    /// Memory is running low: under `low_available` available, or memory
    /// pressure at [`PRESSURE_LOW`] or more.
    pub fn memory_low(&self, mem: &Memory) -> bool {
        let short = mem.total_kb > 0
            && (mem.available_kb as f64) < f64::from(self.low_available) * mem.total_kb as f64;
        short || mem.pressure_some_avg10 >= PRESSURE_LOW
    }

    /// The tabs to put to sleep now, oldest first. Never the front tab, nor
    /// one in use ([`in_use`]: media playing, a call, an upload, typed text,
    /// the assistant's tab, a page that asks before closing, a pinned tab, a
    /// popup and its opener). When memory is low, one more tab each time: the caller asks
    /// again once the tab's process is gone, until memory is back.
    pub fn next(&self, tabs: &[TabState], mem: &Memory, now_ms: u64) -> Vec<TabId> {
        let mut candidates: Vec<&TabState> = tabs
            .iter()
            .filter(|t| t.awake && !t.front && !in_use(t))
            .collect();
        candidates.sort_by_key(|t| (t.last_shown_ms, t.id));

        let mut out: Vec<TabId> = candidates
            .iter()
            .filter(|t| now_ms.saturating_sub(t.last_shown_ms) >= self.idle_ms)
            .map(|t| t.id)
            .collect();

        let awake = tabs.iter().filter(|t| t.awake).count();
        let over = awake
            .saturating_sub(out.len())
            .saturating_sub(self.max_awake(mem));
        let more: Vec<TabId> = candidates
            .iter()
            .map(|t| t.id)
            .filter(|id| !out.contains(id))
            .take(over)
            .collect();
        out.extend(more);

        if out.is_empty()
            && self.memory_low(mem)
            && let Some(t) = candidates.first()
        {
            out.push(t.id);
        }

        // Oldest first, across the three rules.
        out.sort_by_key(|id| {
            candidates
                .iter()
                .position(|t| t.id == *id)
                .unwrap_or(usize::MAX)
        });
        out
    }
}
