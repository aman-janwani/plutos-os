//! What the Pikko backend needs from its environment, read once at start-up.
//! Pure (the environment is passed in), so every platform tests it.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use pikko_agent::computer::NeverShow;

/// Said whenever the helper is not inside the Pikko desktop session with its
/// trusted socket.
pub const NEED_SESSION: &str = "I need the Plutos desktop session.";

/// The limits on apps' rings (`pap::consumer`, `pap::scene`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingLimits {
    /// The most scenes the helper follows at once, and of one app.
    pub max_scenes: usize,
    pub max_scenes_per_app: usize,
    /// What may wait for its picture, per ring.
    pub waiting_frames: usize,
    pub waiting_bytes: usize,
    /// How long the app has to write the snapshot it owes (after it is
    /// subscribed to, or after a dropped frame) before it is asked.
    pub own_snapshot_within: Duration,
    /// How often one app is asked for a snapshot: at first, and at the
    /// slowest when asking doesn't help.
    pub snapshot_every: Duration,
    pub snapshot_at_most_every: Duration,
    /// How long a tree that is out of step is still used.
    pub stale_after: Duration,
    /// How long the rings' frames are worked through at a stretch. Then
    /// nothing is done for `turn_rest` times as long, and the next ring has
    /// its turn (`pap::pace`).
    pub turn_time: Duration,
    pub turn_rest: u32,
    /// How much of that time one app's rings together may take: one part in
    /// `app_share` of the time that passes, saved up to `app_burst`.
    pub app_share: u32,
    pub app_burst: Duration,
    /// How much memory one app's rings together may take, and all rings
    /// (`NativeSource::memory`). Over either, the biggest ring isn't read
    /// any more.
    pub app_bytes: usize,
    pub total_bytes: usize,
    /// The shortest time between two drains of one ring.
    pub drain_gap: Duration,
    /// How long the first read waits for the apps' first trees.
    pub first_trees_within: Duration,
    /// How long the compositor has to answer when the helper connects, and
    /// how soon it is tried again after it didn't.
    pub connect_within: Duration,
    pub connect_again: Duration,
}

impl Default for RingLimits {
    fn default() -> Self {
        RingLimits {
            max_scenes: 64,
            max_scenes_per_app: 16,
            waiting_frames: 256,
            waiting_bytes: 1024 * 1024,
            own_snapshot_within: Duration::from_millis(500),
            snapshot_every: Duration::from_secs(1),
            snapshot_at_most_every: Duration::from_secs(30),
            stale_after: Duration::from_secs(3),
            turn_time: Duration::from_millis(4),
            turn_rest: 1,
            app_share: 4,
            app_burst: Duration::from_secs(2),
            // Plutos's own apps send trees of at most 50,000 nodes; one that
            // big takes about 48 MiB while it is sent again beside the old
            // one. Three such apps at once take 2.3 % of an 8 GB laptop.
            app_bytes: 64 * 1024 * 1024,
            total_bytes: 192 * 1024 * 1024,
            drain_gap: Duration::from_millis(2),
            first_trees_within: Duration::from_millis(300),
            connect_within: Duration::from_secs(2),
            connect_again: Duration::from_secs(5),
        }
    }
}

/// How a wait for a condition (`pap::wait`, Task 28) watches besides the
/// trees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitLimits {
    /// How often it asks whether the screen locked, a system prompt opened
    /// or the screen is shared, and whether the student pressed Stop or
    /// Pause or used the mouse or keyboard. It asks again before it
    /// answers, whenever that is.
    pub watch_every: Duration,
    /// A press the app says the student made counts only with the
    /// student's own mouse or keyboard input this soon before it.
    pub press_input_within: Duration,
}

impl Default for WaitLimits {
    fn default() -> Self {
        WaitLimits {
            watch_every: Duration::from_millis(100),
            press_input_within: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PikkoConfig {
    pub never_show: NeverShow,
    /// The trusted Wayland socket, from `WAYLAND_DISPLAY`. Always absolute:
    /// a bare name would be the apps' restricted socket, or nothing.
    pub display: PathBuf,
    /// Capture through `wlr-screencopy` even where `ext-image-copy-capture`
    /// exists (a test seam; `false` in every shipped build).
    pub force_screencopy: bool,
    /// The limits on apps' rings.
    pub rings: RingLimits,
    /// How waits for a condition watch the student and the screen.
    pub waits: WaitLimits,
}

impl PikkoConfig {
    /// `env` answers environment lookups (`std::env::var_os` in the binary).
    pub fn from_env(
        env: impl Fn(&str) -> Option<OsString>,
        never_show: NeverShow,
    ) -> Result<Self, String> {
        let wayland = env("XDG_SESSION_TYPE").is_some_and(|t| t == "wayland");
        let display = env("WAYLAND_DISPLAY")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from);
        match display {
            Some(display) if wayland && display.is_absolute() => Ok(Self {
                never_show,
                display,
                force_screencopy: force_screencopy(&env),
                rings: RingLimits::default(),
                waits: WaitLimits::default(),
            }),
            _ => Err(NEED_SESSION.into()),
        }
    }
}

#[cfg(feature = "test-hooks")]
fn force_screencopy(env: &impl Fn(&str) -> Option<OsString>) -> bool {
    env("PIKKO_HELPER_FORCE_SCREENCOPY").is_some_and(|v| v == "1")
}

#[cfg(not(feature = "test-hooks"))]
fn force_screencopy(_env: &impl Fn(&str) -> Option<OsString>) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn an_absolute_display_in_a_wayland_session_is_accepted() {
        let c = PikkoConfig::from_env(
            env(&[
                ("XDG_SESSION_TYPE", "wayland"),
                ("WAYLAND_DISPLAY", "/run/user/1000/pikko-wl/wayland-0"),
            ]),
            NeverShow::default(),
        )
        .unwrap();
        assert_eq!(
            c.display,
            PathBuf::from("/run/user/1000/pikko-wl/wayland-0")
        );
        assert!(!c.force_screencopy);
    }

    #[test]
    fn anything_else_gets_the_plain_words() {
        let cases: &[&'static [(&str, &str)]] = &[
            &[],
            &[("XDG_SESSION_TYPE", "wayland")],
            &[("XDG_SESSION_TYPE", "wayland"), ("WAYLAND_DISPLAY", "")],
            &[
                ("XDG_SESSION_TYPE", "wayland"),
                ("WAYLAND_DISPLAY", "wayland-0"),
            ],
            &[
                ("XDG_SESSION_TYPE", "x11"),
                ("WAYLAND_DISPLAY", "/run/x/wayland-0"),
            ],
            &[("WAYLAND_DISPLAY", "/run/x/wayland-0")],
        ];
        for pairs in cases {
            let err = PikkoConfig::from_env(env(pairs), NeverShow::default()).unwrap_err();
            assert_eq!(err, NEED_SESSION, "{pairs:?}");
        }
    }
}
