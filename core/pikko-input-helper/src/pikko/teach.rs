//! Pictures without the teaching marks (PAP Task 31). The shell draws its
//! teach layer over every window; the assistant must never see it, so each
//! screen copy is taken while the shell has the layer hidden: `TeachHide`
//! hides it and says until when, the helper waits one frame for the
//! compositor to draw the screen without it, then copies, then says
//! `TeachShow` so the marks come back at once. A copy that ends after the
//! shell's hold may show them, so it is taken again, once.
//!
//! Pure apart from the clock and the guard it is given, so it is tested on
//! every system; `capture.rs` (Linux) runs every copy through it.

use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pikko_agent::computer::HelperError;

use super::elements::ShellGuard;

/// How long the compositor gets to draw the screen without the layer: one
/// frame at 30 Hz, so two at the usual 60.
pub const TEACH_FRAME: Duration = Duration::from_millis(34);
/// How long the shell has to hide the layer.
pub const HIDE_TIMEOUT: Duration = Duration::from_secs(1);
/// Copies tried before giving up.
const TRIES: usize = 2;

const NOT_HIDDEN: &str = "I couldn't hide the teaching marks to look at the screen, so I didn't.";
const NOT_CLEAN: &str = "I couldn't get a clear look at the screen. Try again.";

/// Now, in Unix milliseconds (the clock `TeachHide`'s answer is on).
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Runs `copy` with the teach layer hidden and gives back its picture.
/// Nothing drawn (`TeachHide` says 0): copied at once. The shell can't
/// hide it (an error or no answer): no picture, in plain words, since the
/// marks could be in it.
pub async fn without_teach<T, F, Fut>(
    guard: &dyn ShellGuard,
    now: impl Fn() -> u64,
    mut copy: F,
) -> Result<T, HelperError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, HelperError>>,
{
    let mut last = 0;
    for _ in 0..TRIES {
        let until = match tokio::time::timeout(HIDE_TIMEOUT, guard.teach_hide()).await {
            Ok(Ok(until)) => until,
            _ => return Err(HelperError::Failed(NOT_HIDDEN.into())),
        };
        if until == 0 {
            return copy().await;
        }
        tokio::time::sleep(TEACH_FRAME).await;
        let picture = copy().await;
        if picture.is_err() || now() < until {
            show(guard, until).await;
            return picture;
        }
        last = until;
    }
    show(guard, last).await;
    Err(HelperError::Failed(NOT_CLEAN.into()))
}

/// The picture is taken: the marks may come back now (`TeachShow`), from
/// the hold `until` names only. Best effort; the shell's hold ends by
/// itself anyway. (The helper takes one picture at a time: requests are
/// answered in turn on one connection, and the capture thread copies one
/// screen at a time.)
async fn show(guard: &dyn ShellGuard, until: u64) {
    let _ = tokio::time::timeout(HIDE_TIMEOUT, guard.teach_show(until)).await;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    use super::*;
    use crate::pikko::elements::{FakeGuard, GuardState};

    fn guard(until: Option<u64>) -> FakeGuard {
        let g = FakeGuard::new(GuardState::default());
        g.set_teach(until);
        g
    }

    #[tokio::test]
    async fn nothing_drawn_copies_at_once() {
        let g = guard(Some(0));
        let copies = AtomicU64::new(0);
        let start = Instant::now();
        let got = without_teach(
            &g,
            || 0,
            || async {
                copies.fetch_add(1, Ordering::SeqCst);
                Ok::<_, HelperError>(7)
            },
        )
        .await;
        assert_eq!(got, Ok(7));
        assert_eq!(copies.load(Ordering::SeqCst), 1);
        assert_eq!(g.teach_hides(), 1);
        assert!(start.elapsed() < TEACH_FRAME);
    }

    #[tokio::test]
    async fn hidden_layer_waits_a_frame_then_copies_once() {
        let g = guard(Some(1_000));
        let start = Instant::now();
        let got = without_teach(&g, || 500, || async { Ok::<_, HelperError>("picture") }).await;
        assert_eq!(got, Ok("picture"));
        assert!(start.elapsed() >= TEACH_FRAME);
        assert_eq!(g.teach_hides(), 1);
    }

    /// Review fix 4: the marks come back as soon as the picture is taken,
    /// not when the shell's hold ends; and only when they were hidden.
    #[tokio::test]
    async fn the_layer_is_shown_again_right_after_the_copy() {
        let g = guard(Some(1_000));
        let got = without_teach(&g, || 500, || async { Ok::<_, HelperError>(1) }).await;
        assert_eq!(got, Ok(1));
        assert_eq!(g.teach_shows(), 1);
        // A copy that failed: shown again too.
        let g = guard(Some(1_000));
        let got: Result<(), _> = without_teach(
            &g,
            || 500,
            || async { Err(HelperError::Failed("no".into())) },
        )
        .await;
        assert!(got.is_err());
        assert_eq!(g.teach_shows(), 1);
        // Nothing drawn: nothing to show again.
        let g = guard(Some(0));
        let _ = without_teach(&g, || 0, || async { Ok::<_, HelperError>(()) }).await;
        assert_eq!(g.teach_shows(), 0);
    }

    /// Re-review: `TeachShow` names the hold it ends (the `until` of the
    /// hide it follows), so another hide's hold is never cut short.
    #[tokio::test]
    async fn the_shell_is_told_which_hold_ended() {
        let g = guard(Some(1_000));
        let _ = without_teach(&g, || 500, || async { Ok::<_, HelperError>(()) }).await;
        assert_eq!(g.teach_shown_untils(), vec![1_000]);
    }

    #[tokio::test]
    async fn a_copy_after_the_layer_came_back_is_taken_again_once() {
        let g = guard(Some(1_000));
        // The clock passes `until` during the first copy only.
        let clock = Arc::new(AtomicU64::new(500));
        let c = clock.clone();
        let copies = AtomicU64::new(0);
        let got = without_teach(
            &g,
            || clock.load(Ordering::SeqCst),
            || {
                let n = copies.fetch_add(1, Ordering::SeqCst);
                c.store(if n == 0 { 1_000 } else { 900 }, Ordering::SeqCst);
                async move { Ok::<_, HelperError>(n) }
            },
        )
        .await;
        assert_eq!(got, Ok(1));
        assert_eq!(g.teach_hides(), 2);

        // Late every time: no picture.
        let g = guard(Some(1_000));
        let got = without_teach(&g, || 2_000, || async { Ok::<_, HelperError>(()) }).await;
        assert_eq!(got, Err(HelperError::Failed(NOT_CLEAN.into())));
        assert_eq!(g.teach_hides(), 2);
    }

    #[tokio::test]
    async fn a_shell_that_cant_hide_the_layer_gets_no_picture() {
        let g = guard(None);
        let copies = AtomicU64::new(0);
        let got = without_teach(&g, now_ms, || async {
            copies.fetch_add(1, Ordering::SeqCst);
            Ok::<_, HelperError>(())
        })
        .await;
        assert_eq!(got, Err(HelperError::Failed(NOT_HIDDEN.into())));
        assert_eq!(copies.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_copy_that_fails_says_why() {
        let g = guard(Some(1_000));
        let got: Result<(), _> = without_teach(
            &g,
            || 500,
            || async {
                Err(HelperError::Failed(
                    "This computer can't share its screen with me.".into(),
                ))
            },
        )
        .await;
        assert_eq!(
            got,
            Err(HelperError::Failed(
                "This computer can't share its screen with me.".into()
            ))
        );
    }

    #[test]
    fn now_ms_is_after_2026() {
        assert!(now_ms() > 1_767_225_600_000);
    }
}
