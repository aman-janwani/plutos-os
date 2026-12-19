//! The shell's `org.pikkoos.Shell.ComputerControl1` on the session bus (Task
//! 22): the helper's `ShellGuard`. The words that go over the bus and the
//! reading of what comes back are pure and tested everywhere; the connection
//! (`DBusShellGuard`) is Linux only.
//!
//! No answer within the time means refuse (R5): `Guard()` gets 200 ms, `Bar`
//! 1 s, `OpenApp` 2 s, `TakeEvents` 1 s, `TeachHide`, `TeachShow` and
//! `TeachMarks` 1 s (PAP Tasks 31 and 32). A
//! shell that isn't on the bus, or doesn't know `TeachHide`, draws no marks:
//! that is 0, nothing to hide.

use pikko_agent::computer::{BarState, HelperEvent, Rect};

use super::elements::{GuardState, ProtectedRect};

pub const BUS_NAME: &str = "org.pikkoos.Shell";
pub const OBJECT_PATH: &str = "/org/pikkoos/Shell/ComputerControl1";
pub const INTERFACE: &str = "org.pikkoos.Shell.ComputerControl1";

/// The text the shell shows when a hardware event pauses the session (R6).
pub const PAUSED_BY_INPUT: &str = "Paused: you used the keyboard or mouse.";

/// `Bar(state, text)`'s two arguments.
pub fn bar_args(state: &BarState, text: &str) -> (&'static str, String) {
    match state {
        BarState::Hidden => ("hidden", String::new()),
        BarState::Looking => ("looking", String::new()),
        BarState::Working => ("working", String::new()),
        BarState::Paused => ("paused", text.to_string()),
        BarState::NeedsYou(t) => ("needs_you", t.clone()),
    }
}

/// What `TakeEvents` said. A word this helper doesn't know is dropped: a newer
/// shell may have more, and none of them is a reason to stop.
pub fn events_from_words<I, S>(words: I) -> Vec<HelperEvent>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    words
        .into_iter()
        .filter_map(|w| match w.as_ref() {
            "stop" => Some(HelperEvent::Stop),
            "pause" => Some(HelperEvent::Pause),
            "resume" => Some(HelperEvent::Resume),
            _ => None,
        })
        .collect()
}

/// The bus errors that mean no shell with a teach layer is there: nothing
/// drawn, so nothing to hide.
pub const NO_TEACH_LAYER: [&str; 3] = [
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
    "org.freedesktop.DBus.Error.UnknownMethod",
];

/// `Guard()`'s answer: `(b locked, b shared, b system_prompt, b protected_focus, a(dddds))`.
pub type GuardReply = (bool, bool, bool, bool, Vec<(f64, f64, f64, f64, String)>);

pub fn guard_from_reply(r: GuardReply) -> GuardState {
    let (locked, shared, system_prompt, protected_focus, rects) = r;
    GuardState {
        locked,
        shared,
        system_prompt,
        protected_focus,
        protected: rects
            .into_iter()
            .map(|(x, y, width, height, what)| ProtectedRect {
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                what,
            })
            .collect(),
    }
}

#[cfg(target_os = "linux")]
pub use bus::DBusShellGuard;

#[cfg(target_os = "linux")]
mod bus {
    use std::time::Duration;

    use async_trait::async_trait;
    use pikko_agent::computer::{BarState, HelperError, HelperEvent};
    use zbus::{Connection, Message};

    use super::{
        BUS_NAME, GuardReply, INTERFACE, OBJECT_PATH, bar_args, events_from_words, guard_from_reply,
    };
    use crate::pikko::elements::{GuardState, ShellGuard};

    const GUARD_TIMEOUT: Duration = Duration::from_millis(200);
    const BAR_TIMEOUT: Duration = Duration::from_secs(1);
    const EVENTS_TIMEOUT: Duration = Duration::from_secs(1);
    const OPEN_TIMEOUT: Duration = Duration::from_secs(2);
    const TEACH_TIMEOUT: Duration = Duration::from_secs(1);

    const NO_SHELL: &str = "I can't reach the Plutos desktop's guard, so I stopped.";
    const NO_ANSWER: &str = "I couldn't ask the Plutos desktop whether this is safe, so I stopped.";

    /// The shell, over the session bus. The connection is made on first use
    /// and made again if it was lost.
    #[derive(Default)]
    pub struct DBusShellGuard {
        conn: tokio::sync::Mutex<Option<Connection>>,
    }

    impl DBusShellGuard {
        pub fn new() -> Self {
            Self::default()
        }

        async fn connection(&self) -> Result<Connection, HelperError> {
            let mut slot = self.conn.lock().await;
            if let Some(c) = slot.as_ref() {
                return Ok(c.clone());
            }
            let c = tokio::time::timeout(BAR_TIMEOUT, Connection::session())
                .await
                .map_err(|_| HelperError::Failed(NO_SHELL.into()))?
                .map_err(|_| HelperError::Failed(NO_SHELL.into()))?;
            *slot = Some(c.clone());
            Ok(c)
        }

        /// One method call with a time limit. The connection is dropped on a
        /// failure, so the next call starts clean.
        async fn call<B>(
            &self,
            member: &str,
            body: &B,
            limit: Duration,
            words: &str,
        ) -> Result<Message, HelperError>
        where
            B: serde_like::Body,
        {
            let conn = self.connection().await?;
            match tokio::time::timeout(limit, body.send(&conn, member)).await {
                Ok(Ok(m)) => Ok(m),
                Ok(Err(zbus::Error::MethodError(name, detail, _))) => {
                    // The shell's own plain words, when it gave some.
                    let said = detail.filter(|d| {
                        !d.is_empty() && name.as_str().starts_with("org.pikkoos.Shell.Error")
                    });
                    Err(HelperError::Failed(
                        said.unwrap_or_else(|| words.to_string()),
                    ))
                }
                Ok(Err(_)) => {
                    *self.conn.lock().await = None;
                    Err(HelperError::Failed(words.to_string()))
                }
                Err(_) => Err(HelperError::Failed(words.to_string())),
            }
        }

        /// `Bar(state, text)` with the text given, whatever the state.
        pub async fn bar_with_text(&self, s: BarState, text: &str) -> Result<(), HelperError> {
            let (state, text) = bar_args(&s, text);
            self.call("Bar", &(state, text.as_str()), BAR_TIMEOUT, NO_SHELL)
                .await
                .map(|_| ())
        }
    }

    mod serde_like {
        use zbus::{Connection, Message};

        use super::{BUS_NAME, INTERFACE, OBJECT_PATH};

        pub(super) trait Body {
            async fn send(&self, conn: &Connection, member: &str) -> zbus::Result<Message>;
        }

        macro_rules! body {
            ($t:ty) => {
                impl Body for $t {
                    async fn send(&self, conn: &Connection, member: &str) -> zbus::Result<Message> {
                        conn.call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), member, self)
                            .await
                    }
                }
            };
        }
        body!(());
        body!((&str,));
        body!((&str, &str));
    }

    #[async_trait]
    impl ShellGuard for DBusShellGuard {
        async fn guard(&self) -> Result<GuardState, HelperError> {
            let m = self.call("Guard", &(), GUARD_TIMEOUT, NO_ANSWER).await?;
            let r: GuardReply = m
                .body()
                .deserialize()
                .map_err(|_| HelperError::Failed(NO_ANSWER.into()))?;
            Ok(guard_from_reply(r))
        }

        async fn bar(&self, s: BarState) -> Result<(), HelperError> {
            self.bar_with_text(s, "").await
        }

        async fn bar_with_text(&self, s: BarState, text: &str) -> Result<(), HelperError> {
            DBusShellGuard::bar_with_text(self, s, text).await
        }

        async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
            let m = self
                .call("TakeEvents", &(), EVENTS_TIMEOUT, NO_SHELL)
                .await?;
            let words: Vec<String> = m
                .body()
                .deserialize()
                .map_err(|_| HelperError::Failed(NO_SHELL.into()))?;
            Ok(events_from_words(words))
        }

        async fn open_app(&self, name: &str) -> Result<(), HelperError> {
            self.call("OpenApp", &(name,), OPEN_TIMEOUT, "I couldn't open that.")
                .await
                .map(|_| ())
        }

        async fn teach_hide(&self) -> Result<u64, HelperError> {
            let Ok(conn) = self.connection().await else {
                // No session bus: no shell, so no marks.
                return Ok(0);
            };
            // No shell on the bus draws no marks. (A call to a name nobody
            // owns could start a service, or wait for one.)
            let owned = tokio::time::timeout(
                TEACH_TIMEOUT,
                conn.call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "NameHasOwner",
                    &(BUS_NAME,),
                ),
            )
            .await;
            match owned {
                Ok(Ok(m)) => {
                    if !m.body().deserialize::<bool>().unwrap_or(true) {
                        return Ok(0);
                    }
                }
                _ => return Err(HelperError::Failed(NO_ANSWER.into())),
            }
            let call = conn.call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some(INTERFACE),
                "TeachHide",
                &(),
            );
            match tokio::time::timeout(TEACH_TIMEOUT, call).await {
                Ok(Ok(m)) => m
                    .body()
                    .deserialize::<u64>()
                    .map_err(|_| HelperError::Failed(NO_ANSWER.into())),
                Ok(Err(zbus::Error::MethodError(name, _, _)))
                    if super::NO_TEACH_LAYER.contains(&name.as_str()) =>
                {
                    Ok(0)
                }
                Ok(Err(_)) | Err(_) => Err(HelperError::Failed(NO_ANSWER.into())),
            }
        }

        async fn teach_marks(&self, json: &str) -> Result<(), HelperError> {
            // The shell's own words come back as they are ("Teaching marks
            // are shown only during a session.").
            self.call("TeachMarks", &(json,), TEACH_TIMEOUT, NO_SHELL)
                .await
                .map(|_| ())
        }

        async fn teach_show(&self, until: u64) -> Result<(), HelperError> {
            let Ok(conn) = self.connection().await else {
                return Ok(());
            };
            let body = (until,);
            let call = conn.call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some(INTERFACE),
                "TeachShow",
                &body,
            );
            match tokio::time::timeout(TEACH_TIMEOUT, call).await {
                Ok(Ok(_)) => Ok(()),
                _ => Err(HelperError::Failed(NO_ANSWER.into())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_words_match_the_shells_states() {
        assert_eq!(bar_args(&BarState::Hidden, ""), ("hidden", String::new()));
        assert_eq!(bar_args(&BarState::Looking, ""), ("looking", String::new()));
        assert_eq!(bar_args(&BarState::Working, ""), ("working", String::new()));
        assert_eq!(
            bar_args(&BarState::Paused, PAUSED_BY_INPUT),
            ("paused", PAUSED_BY_INPUT.to_string())
        );
        assert_eq!(
            bar_args(&BarState::NeedsYou("Pick one".into()), "ignored"),
            ("needs_you", "Pick one".to_string())
        );
    }

    #[test]
    fn take_events_words_become_events_and_unknown_ones_are_dropped() {
        assert_eq!(
            events_from_words(["stop", "pause", "future-thing", "resume"]),
            vec![HelperEvent::Stop, HelperEvent::Pause, HelperEvent::Resume]
        );
        assert!(events_from_words(Vec::<String>::new()).is_empty());
    }

    #[test]
    fn a_guard_reply_becomes_a_guard_state() {
        let s = guard_from_reply((
            true,
            false,
            true,
            false,
            vec![(1.0, 2.0, 30.0, 40.0, "bar".into())],
        ));
        assert!(s.locked && !s.shared && s.system_prompt && !s.protected_focus);
        assert_eq!(s.protected.len(), 1);
        assert_eq!(
            s.protected[0].rect,
            Rect {
                x: 1.0,
                y: 2.0,
                width: 30.0,
                height: 40.0
            }
        );
        assert_eq!(s.protected[0].what, "bar");
    }
}
