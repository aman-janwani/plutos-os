//! The AI indicator: where the assistant is working, as agentd reports it.
//!
//! Honesty rules (Global Constraints):
//! - only agentd's reports set the colour: its event stream ([`AgentSignal`])
//!   and the `Working` lines of the shell's own asks;
//! - neutral ("Thinking…") until agentd names the route;
//! - "Assistant off" while agentd is down or too old, and nothing but a fresh
//!   `Up` leaves it, so a late line from a request that died with agentd
//!   never paints the indicator;
//! - "Using the cloud" is held 3 s after the cloud stops being used, and no
//!   longer: when agentd says the cloud stopped, an ask of ours that was
//!   working in the cloud goes back to neutral (agentd may still run tools
//!   on this device before it replies, and names no new route for that).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use pikko_ipc::{Response, StatusInfo, Where};

use crate::agent::{AgentSignal, AskActivity, AskEvent, AskId};

/// The six states and their exact labels. Defined in the bridge, so the UI
/// switches on the very same set; `kind.view()` is the bridge event's value.
pub use pikko_bridge::{IndicatorKind, IndicatorView};

/// How long "Using the cloud" stays after the cloud stops being used.
pub const CLOUD_HOLD: Duration = Duration::from_secs(3);

/// The indicator's state machine. Feed it every [`AgentSignal`] and every
/// [`AskActivity`] (or the same through `on_working`/`on_reply`); read
/// [`state`] and redraw at [`next_change`] (the end of the cloud hold).
///
/// [`state`]: IndicatorModel::state
/// [`next_change`]: IndicatorModel::next_change
#[derive(Debug, Clone, Default)]
pub struct IndicatorModel {
    /// What agentd last said about itself; `None` while it is down, too old,
    /// or not heard from yet.
    up: Option<Base>,
    /// The shell's own asks in flight, each with its route: `None` before
    /// agentd names one.
    asks: BTreeMap<AskId, Option<Where>>,
    /// agentd reported the cloud in use (from any client).
    cloud_active: bool,
    /// When the cloud was last seen to stop being used.
    cloud_ended: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
struct Base {
    device_only: bool,
    cloud_configured: bool,
}

impl IndicatorModel {
    /// Starts at "Assistant off": nothing is shown before agentd reports.
    pub fn new() -> Self {
        IndicatorModel::default()
    }

    pub fn on_signal(&mut self, s: &AgentSignal, now: Instant) {
        match s {
            AgentSignal::Up(info) => self.on_up(info, now),
            AgentSignal::Down | AgentSignal::TooOld => {
                // Everything agentd said before is void: the requests died
                // with it. Hollow, never stuck on red.
                *self = IndicatorModel::new();
            }
            AgentSignal::Event(r) => {
                let Some(base) = self.up.as_mut() else { return };
                match r {
                    Response::CloudUse { active: true } => self.cloud_active = true,
                    Response::CloudUse { active: false } => self.cloud_stopped(now),
                    Response::DeviceOnly { on } => base.device_only = *on,
                    // Working lines come only on the shell's own ask
                    // connection (see `on_working`), never as broadcasts.
                    _ => {}
                }
            }
        }
    }

    fn on_up(&mut self, info: &StatusInfo, now: Instant) {
        self.up = Some(Base {
            device_only: info.device_only,
            cloud_configured: info.cloud_configured,
        });
        // A client that (re)connects mid-request shows the cloud from the
        // start; a fresh Status saying the cloud is idle ends it.
        if info.cloud_in_use {
            self.cloud_active = true;
        } else {
            self.cloud_stopped(now);
        }
    }

    /// agentd says no cloud request is out: the cloud use ends now, for
    /// every client and for our own asks, and the 3 s hold starts if
    /// anything was showing the cloud.
    fn cloud_stopped(&mut self, now: Instant) {
        let mut was_cloud = std::mem::take(&mut self.cloud_active);
        for route in self.asks.values_mut() {
            if *route == Some(Where::Cloud) {
                *route = None;
                was_cloud = true;
            }
        }
        if was_cloud {
            self.hold_from(now);
        }
    }

    fn hold_from(&mut self, now: Instant) {
        self.cloud_ended = Some(self.cloud_ended.map_or(now, |e| e.max(now)));
    }

    /// What an ask's exchange reported (see `AgentClient::with_activity`).
    pub fn on_ask(&mut self, a: &AskActivity, now: Instant) {
        match a.event {
            AskEvent::Working(w) => self.on_working(a.ask, w, now),
            AskEvent::Ended => self.on_reply(a.ask, now),
        }
    }

    /// A `Working` line on one of the shell's own asks: `None` while agentd
    /// decides, then the place of each model request. Ignored while agentd
    /// is down.
    pub fn on_working(&mut self, ask: AskId, w: Option<Where>, _now: Instant) {
        if self.up.is_some() {
            self.asks.insert(ask, w);
        }
    }

    /// One of the shell's own asks ended (a reply, or `AgentDown`). If it was
    /// still in the cloud (agentd's end-of-cloud broadcast wasn't seen), the
    /// hold starts now.
    pub fn on_reply(&mut self, ask: AskId, now: Instant) {
        if self.asks.remove(&ask) == Some(Some(Where::Cloud)) && self.up.is_some() {
            self.hold_from(now);
        }
    }

    fn any_ask(&self, route: Option<Where>) -> bool {
        self.asks.values().any(|r| *r == route)
    }

    pub fn state(&self, now: Instant) -> IndicatorKind {
        let Some(base) = self.up else {
            return IndicatorKind::Off;
        };
        // The strongest state wins: the cloud, then work on this device,
        // then deciding.
        if self.cloud_active || self.any_ask(Some(Where::Cloud)) || self.holding(now).is_some() {
            IndicatorKind::UsingCloud
        } else if self.any_ask(Some(Where::Device)) {
            IndicatorKind::WorkingDevice
        } else if self.any_ask(None) {
            IndicatorKind::Thinking
        } else if !base.device_only && base.cloud_configured {
            IndicatorKind::DeviceAndCloud
        } else {
            IndicatorKind::Device
        }
    }

    /// When [`state`](IndicatorModel::state) changes by itself (the end of the
    /// cloud hold); `None` when it only changes on the next report.
    pub fn next_change(&self, now: Instant) -> Option<Instant> {
        if self.up.is_none() || self.cloud_active || self.any_ask(Some(Where::Cloud)) {
            return None;
        }
        self.holding(now)
    }

    /// The end of the cloud hold, if it is still running at `now`.
    fn holding(&self, now: Instant) -> Option<Instant> {
        self.cloud_ended
            .map(|e| e + CLOUD_HOLD)
            .filter(|end| now < *end)
    }
}
