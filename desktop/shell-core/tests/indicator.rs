//! The AI indicator only ever shows what agentd reported.

use std::time::{Duration, Instant};

use pikko_ipc::{Response, StatusInfo, Where};
use pikko_shell_core::agent::{AgentSignal, AskActivity, AskEvent, AskId};
use pikko_shell_core::indicator::{IndicatorKind, IndicatorModel};

fn status(device_only: bool, cloud_configured: bool) -> StatusInfo {
    StatusInfo {
        protocol: 2,
        version: "0.4.0".into(),
        device_only,
        cloud_configured,
        safe_mode: None,
        locked: false,
        cloud_in_use: false,
        features: vec![],
        cap_usd_per_month: None,
        screen_session: false,
    }
}

fn up(device_only: bool, cloud_configured: bool) -> AgentSignal {
    AgentSignal::Up(status(device_only, cloud_configured))
}

fn cloud(active: bool) -> AgentSignal {
    AgentSignal::Event(Response::CloudUse { active })
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A model that agentd has reported on: cloud key set, not device-only.
fn connected(t0: Instant) -> IndicatorModel {
    let mut m = IndicatorModel::new();
    m.on_signal(&up(false, true), t0);
    m
}

#[test]
fn labels_are_exactly_the_global_constraints() {
    use IndicatorKind::*;
    let want = [
        (Device, "AI on device"),
        (DeviceAndCloud, "AI: device + cloud"),
        (WorkingDevice, "Working on this device"),
        (UsingCloud, "Using the cloud"),
        (Thinking, "Thinking…"),
        (Off, "Assistant off"),
    ];
    for (kind, label) in want {
        assert_eq!(kind.label(), label);
    }
}

#[test]
fn nothing_reported_yet_is_assistant_off() {
    let t0 = Instant::now();
    let m = IndicatorModel::new();
    assert_eq!(m.state(t0), IndicatorKind::Off);
    assert_eq!(m.next_change(t0), None);
}

#[test]
fn working_without_route_is_thinking() {
    let a = AskId::next();
    let t0 = Instant::now();
    let mut m = connected(t0);
    assert_eq!(m.state(t0), IndicatorKind::DeviceAndCloud);
    m.on_working(a, None, t0);
    // Neutral until agentd names the route: never sky, never coral.
    assert_eq!(m.state(t0), IndicatorKind::Thinking);
    assert_eq!(
        m.state(t0 + Duration::from_secs(60)),
        IndicatorKind::Thinking
    );
}

#[test]
fn working_device_then_reply_returns_to_base() {
    let a = AskId::next();
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_working(a, None, t0);
    m.on_working(a, Some(Where::Device), t0 + ms(100));
    assert_eq!(m.state(t0 + ms(100)), IndicatorKind::WorkingDevice);
    m.on_reply(a, t0 + ms(500));
    assert_eq!(m.state(t0 + ms(500)), IndicatorKind::DeviceAndCloud);
    assert_eq!(m.next_change(t0 + ms(500)), None);
}

#[test]
fn cloud_use_holds_coral_for_3s_after_end() {
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_signal(&cloud(true), t0);
    assert_eq!(m.state(t0), IndicatorKind::UsingCloud);
    assert_eq!(
        m.next_change(t0),
        None,
        "no timer while the cloud is in use"
    );
    let end = t0 + ms(1500);
    m.on_signal(&cloud(false), end);
    assert_eq!(m.state(end + ms(2900)), IndicatorKind::UsingCloud);
    assert_eq!(m.state(end + ms(3100)), IndicatorKind::DeviceAndCloud);
    assert_eq!(m.next_change(end), Some(end + ms(3000)));
    assert_eq!(m.next_change(end + ms(2900)), Some(end + ms(3000)));
    assert_eq!(m.next_change(end + ms(3100)), None);
}

#[test]
fn cloud_event_from_another_client_turns_coral() {
    let a = AskId::next();
    // The shell asked nothing (no on_working); the `pikko` command did.
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_signal(&cloud(true), t0);
    assert_eq!(m.state(t0), IndicatorKind::UsingCloud);
    // And even while our own ask is still deciding, the cloud shows.
    m.on_working(a, None, t0 + ms(10));
    assert_eq!(m.state(t0 + ms(10)), IndicatorKind::UsingCloud);
}

#[test]
fn agent_down_is_assistant_off_and_ignores_stale_working() {
    let a = AskId::next();
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_working(a, Some(Where::Cloud), t0);
    m.on_signal(&cloud(true), t0);
    assert_eq!(m.state(t0), IndicatorKind::UsingCloud);

    m.on_signal(&AgentSignal::Down, t0 + ms(100));
    assert_eq!(
        m.state(t0 + ms(100)),
        IndicatorKind::Off,
        "never stuck on coral"
    );
    assert_eq!(m.next_change(t0 + ms(100)), None);

    // A late line from the dead ask, a reply, a cloud event: still off.
    m.on_working(a, Some(Where::Cloud), t0 + ms(200));
    m.on_working(a, None, t0 + ms(200));
    m.on_signal(&cloud(true), t0 + ms(200));
    m.on_signal(
        &AgentSignal::Event(Response::DeviceOnly { on: false }),
        t0 + ms(200),
    );
    m.on_reply(a, t0 + ms(300));
    assert_eq!(m.state(t0 + ms(300)), IndicatorKind::Off);

    // Only an Up leaves Off, and it brings back the base state, not the old work.
    m.on_signal(&up(false, true), t0 + ms(400));
    assert_eq!(m.state(t0 + ms(400)), IndicatorKind::DeviceAndCloud);
    assert_eq!(m.next_change(t0 + ms(400)), None);
}

#[test]
fn too_old_is_assistant_off_like_down() {
    let a = AskId::next();
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_signal(&AgentSignal::TooOld, t0);
    assert_eq!(m.state(t0), IndicatorKind::Off);
    m.on_working(a, Some(Where::Device), t0);
    assert_eq!(m.state(t0), IndicatorKind::Off);
}

#[test]
fn no_key_means_device_label_even_if_not_device_only() {
    let t0 = Instant::now();
    let mut m = IndicatorModel::new();
    m.on_signal(&up(false, false), t0);
    assert_eq!(m.state(t0), IndicatorKind::Device);
    // Device-only with a key is also plain "on device".
    m.on_signal(&up(true, true), t0);
    assert_eq!(m.state(t0), IndicatorKind::Device);
    m.on_signal(&up(false, true), t0);
    assert_eq!(m.state(t0), IndicatorKind::DeviceAndCloud);
}

#[test]
fn device_only_event_changes_the_base() {
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_signal(&AgentSignal::Event(Response::DeviceOnly { on: true }), t0);
    assert_eq!(m.state(t0), IndicatorKind::Device);
    m.on_signal(&AgentSignal::Event(Response::DeviceOnly { on: false }), t0);
    assert_eq!(m.state(t0), IndicatorKind::DeviceAndCloud);
}

#[test]
fn connecting_mid_cloud_request_shows_the_cloud() {
    // StatusInfo.cloud_in_use on (re)connect counts as CloudUse{active:true}.
    let t0 = Instant::now();
    let mut m = IndicatorModel::new();
    m.on_signal(
        &AgentSignal::Up(StatusInfo {
            cloud_in_use: true,
            features: vec![],
            cap_usd_per_month: None,
            screen_session: false,
            ..status(false, true)
        }),
        t0,
    );
    assert_eq!(m.state(t0), IndicatorKind::UsingCloud);
    m.on_signal(&cloud(false), t0 + ms(1000));
    assert_eq!(m.state(t0 + ms(3900)), IndicatorKind::UsingCloud);
    assert_eq!(m.state(t0 + ms(4100)), IndicatorKind::DeviceAndCloud);
}

#[test]
fn reconnect_after_down_never_holds_coral() {
    // The cloud was in use when agentd died; it comes back idle. The 3 s hold
    // is for a request seen ending, not for one that died with agentd.
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_signal(&cloud(true), t0);
    m.on_signal(&AgentSignal::Down, t0 + ms(10));
    m.on_signal(&up(false, true), t0 + ms(600));
    assert_eq!(m.state(t0 + ms(600)), IndicatorKind::DeviceAndCloud);
}

#[test]
fn fresh_status_ends_a_cloud_use_whose_end_was_missed() {
    // After a lag the client resubscribes: a fresh Status saying the cloud is
    // idle ends the coral (with the usual hold), it never keeps it on.
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_signal(&cloud(true), t0);
    m.on_signal(&up(false, true), t0 + ms(100));
    assert_eq!(m.state(t0 + ms(100) + ms(2900)), IndicatorKind::UsingCloud);
    assert_eq!(
        m.state(t0 + ms(100) + ms(3100)),
        IndicatorKind::DeviceAndCloud
    );
}

#[test]
fn working_in_the_cloud_is_coral_and_held_after_the_reply() {
    let a = AskId::next();
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_working(a, None, t0);
    m.on_working(a, Some(Where::Cloud), t0 + ms(50));
    assert_eq!(m.state(t0 + ms(50)), IndicatorKind::UsingCloud);
    m.on_reply(a, t0 + ms(1000));
    assert_eq!(m.state(t0 + ms(3900)), IndicatorKind::UsingCloud);
    assert_eq!(m.next_change(t0 + ms(1000)), Some(t0 + ms(4000)));
    assert_eq!(m.state(t0 + ms(4100)), IndicatorKind::DeviceAndCloud);
}

#[test]
fn other_events_leave_the_indicator_alone() {
    let a = AskId::next();
    let t0 = Instant::now();
    let mut m = connected(t0);
    m.on_working(a, Some(Where::Device), t0);
    m.on_signal(
        &AgentSignal::Event(Response::Changed {
            change_id: None,
            summary: "x".into(),
        }),
        t0,
    );
    // A Working line is never broadcast; if one were, it is not ours.
    m.on_signal(
        &AgentSignal::Event(Response::Working {
            place: Some(Where::Cloud),
        }),
        t0,
    );
    assert_eq!(m.state(t0), IndicatorKind::WorkingDevice);
}

#[test]
fn every_kind_has_its_bridge_view() {
    use IndicatorKind::*;
    for kind in [
        Device,
        DeviceAndCloud,
        WorkingDevice,
        UsingCloud,
        Thinking,
        Off,
    ] {
        let view = kind.view();
        assert_eq!(view.kind(), kind);
        assert_eq!(view.label(), kind.label());
    }
}

#[test]
fn own_cloud_ask_ends_coral_when_agentd_says_cloud_stopped() {
    // agentd ends the cloud use when the model request returns, then runs
    // tools on this device before it replies: coral must not wait for that.
    let t0 = Instant::now();
    let a = AskId::next();
    let mut m = connected(t0);
    m.on_working(a, Some(Where::Cloud), t0);
    m.on_signal(&cloud(true), t0);
    let t = t0 + ms(800);
    m.on_signal(&cloud(false), t);
    assert_eq!(
        m.state(t + ms(2900)),
        IndicatorKind::UsingCloud,
        "the usual 3 s hold"
    );
    assert_eq!(m.next_change(t), Some(t + ms(3000)));
    // No reply yet: agentd names no new route, so neutral.
    assert_eq!(m.state(t + ms(3100)), IndicatorKind::Thinking);
    // The reply after that adds no second hold.
    m.on_reply(a, t + ms(5000));
    assert_eq!(m.state(t + ms(5000)), IndicatorKind::DeviceAndCloud);
    // A new model request in the cloud turns it coral again.
    let b = AskId::next();
    m.on_working(b, Some(Where::Cloud), t + ms(6000));
    assert_eq!(m.state(t + ms(6000)), IndicatorKind::UsingCloud);
}

#[test]
fn fresh_status_saying_cloud_idle_ends_own_cloud_working() {
    let t0 = Instant::now();
    let a = AskId::next();
    let mut m = connected(t0);
    m.on_working(a, Some(Where::Cloud), t0);
    m.on_signal(&up(false, true), t0 + ms(100));
    assert_eq!(m.state(t0 + ms(3000)), IndicatorKind::UsingCloud);
    assert_eq!(m.state(t0 + ms(3200)), IndicatorKind::Thinking);
}

#[test]
fn asks_are_tracked_one_by_one() {
    let t0 = Instant::now();
    let (a, b) = (AskId::next(), AskId::next());
    let mut m = connected(t0);
    m.on_working(a, None, t0);
    m.on_working(b, Some(Where::Device), t0);
    assert_eq!(
        m.state(t0),
        IndicatorKind::WorkingDevice,
        "the strongest state wins"
    );
    m.on_reply(b, t0 + ms(10));
    assert_eq!(
        m.state(t0 + ms(10)),
        IndicatorKind::Thinking,
        "a is still deciding"
    );
    m.on_working(a, Some(Where::Cloud), t0 + ms(20));
    m.on_working(b, None, t0 + ms(20));
    assert_eq!(m.state(t0 + ms(20)), IndicatorKind::UsingCloud);
    m.on_reply(b, t0 + ms(30));
    m.on_reply(a, t0 + ms(40));
    assert_eq!(m.state(t0 + ms(40)), IndicatorKind::UsingCloud, "held");
    assert_eq!(m.state(t0 + ms(3100)), IndicatorKind::DeviceAndCloud);
}

#[test]
fn ask_activity_drives_the_same_slots() {
    let t0 = Instant::now();
    let a = AskId::next();
    let mut m = connected(t0);
    m.on_ask(
        &AskActivity {
            ask: a,
            event: AskEvent::Working(Some(Where::Device)),
        },
        t0,
    );
    assert_eq!(m.state(t0), IndicatorKind::WorkingDevice);
    m.on_ask(
        &AskActivity {
            ask: a,
            event: AskEvent::Ended,
        },
        t0,
    );
    assert_eq!(m.state(t0), IndicatorKind::DeviceAndCloud);
}
