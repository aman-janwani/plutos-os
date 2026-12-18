//! For the programs that show what the ringer keeps and pass on what a person does: the desktop
//! and the lock screen (what rings), and Clock (everything).
//!
//! The ringer may be slow, gone or about to start again. Nothing here waits for it longer than
//! [`ANSWER_WITHIN`], and without it nothing rings. A change is the exception: the ringer writes it
//! down before it answers, and a disk can be slow.

use std::pin::pin;
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender, bounded};
use futures_util::stream::{self, StreamExt};
use pikko_apps_core::clock::keeper::AlarmEdit;
use pikko_bridge::{Call, RingAnswer, RingingView};
use serde::de::DeserializeOwned;
use zbus::{connection, fdo};

use crate::service::State;

const ANSWER_WITHIN: Duration = Duration::from_secs(2);
const CHANGE_WITHIN: Duration = Duration::from_secs(20);
/// What a page says when the ringer didn't take its answer.
const NOT_TAKEN: &str = "That didn't work. Try again.";
/// What Clock says when there is no ringer, or none that makes a change.
pub const NO_ANSWER: &str = "Alarms aren't working right now.";
/// How soon the bus is tried again after it went away, and the longest wait between tries.
const SOON: Duration = Duration::from_millis(500);
const LATE: Duration = Duration::from_secs(30);
/// How often a ringer that is there but doesn't answer is asked, before it counts as gone.
const TRIES: u32 = 5;

#[zbus::proxy(
    interface = "org.pikkoos.Ringer1",
    default_service = "org.pikkoos.Ringer1",
    default_path = "/org/pikkoos/Ringer1"
)]
pub trait Ringer {
    fn say(&self, said: &str) -> zbus::Result<u32>;
    fn set_alarm(&self, edit: &str) -> zbus::Result<u32>;
    fn switch_alarm(&self, id: u32, on: bool) -> zbus::Result<()>;
    fn delete_alarm(&self, id: u32) -> zbus::Result<()>;
    fn start_timer(&self, seconds: u32, name: &str) -> zbus::Result<u32>;
    fn pause_timer(&self, id: u32) -> zbus::Result<()>;
    fn resume_timer(&self, id: u32) -> zbus::Result<()>;
    fn stop_timer(&self, id: u32) -> zbus::Result<()>;
    fn put_back(&self, id: u32) -> zbus::Result<()>;
    fn hear(&self) -> zbus::Result<()>;
    fn name(&self, ring: u32) -> zbus::Result<String>;
    fn answer(&self, ring: u32, how: &str) -> zbus::Result<()>;
    fn dismiss(&self, missed: &[u32]) -> zbus::Result<()>;
    fn keep_awake(&self, on_battery: bool) -> zbus::Result<bool>;
    fn set_machine(&self, h12: bool, battery_sleeps: bool, lid_sleeps: bool) -> zbus::Result<()>;
    #[zbus(signal)]
    fn changed(&self) -> zbus::Result<()>;
}

async fn ringer(within: Duration) -> zbus::Result<RingerProxy<'static>> {
    let conn = connection::Builder::session()
        .method_timeout(within)
        .build()
        .await?;
    RingerProxy::new(&conn).await
}

/// Passes on what a page answered: Stop, Snooze, Add a minute or OK. The error is in words for
/// that page; `who` is for the log.
pub async fn take(who: &str, call: Call) -> Result<(), &'static str> {
    let taken = match call {
        Call::RingerAnswer { id, answer: how } => answer(id, how).await,
        Call::RingerDismiss { ids } => dismiss(&ids).await,
        _ => return Err(NOT_TAKEN),
    };
    taken.map_err(|e| {
        eprintln!("{who}: the ringer didn't take an answer: {e}");
        NOT_TAKEN
    })
}

/// Stop, Snooze or Add a minute. To stop one that has stopped already is no error.
async fn answer(ring: u32, answer: RingAnswer) -> zbus::Result<()> {
    let how = match answer {
        RingAnswer::Stop => "stop",
        RingAnswer::Snooze => "snooze",
        RingAnswer::AddMinute => "add_minute",
    };
    ringer(CHANGE_WITHIN).await?.answer(ring, how).await
}

/// OK on the quiet card, for the ones it showed.
async fn dismiss(missed: &[u32]) -> zbus::Result<()> {
    ringer(CHANGE_WITHIN).await?.dismiss(missed).await
}

/// The name of what rings, empty if it has none; `None` without an answer. Not for the lock screen.
pub async fn name(ring: u32) -> Option<String> {
    ringer(ANSWER_WITHIN).await.ok()?.name(ring).await.ok()
}

/// Whether the computer should stay awake; `None` without an answer.
pub async fn keep_awake(on_battery: bool) -> Option<bool> {
    let ringer = ringer(ANSWER_WITHIN).await.ok()?;
    ringer.keep_awake(on_battery).await.ok()
}

pub async fn set_machine(h12: bool, battery_sleeps: bool, lid_sleeps: bool) -> zbus::Result<()> {
    ringer(CHANGE_WITHIN)
        .await?
        .set_machine(h12, battery_sleeps, lid_sleeps)
        .await
}

/// A change that was asked for in Clock. The error is in words for the person: the ringer's own
/// when it refused, else that there is none.
async fn change<T>(
    what: impl AsyncFnOnce(RingerProxy<'static>) -> zbus::Result<T>,
) -> Result<T, String> {
    let done = match ringer(CHANGE_WITHIN).await {
        Ok(ringer) => what(ringer).await,
        Err(e) => Err(e),
    };
    done.map_err(words_of)
}

/// The ringer's own words when it refused, else that there is no ringer that makes a change. It
/// refuses with `Failed` or `InvalidArgs`, which zbus gives back as its `fdo` errors.
fn words_of(e: zbus::Error) -> String {
    if let zbus::Error::FDO(refused) = &e
        && let fdo::Error::Failed(words) | fdo::Error::InvalidArgs(words) = refused.as_ref()
    {
        return words.clone();
    }
    eprintln!("the ringer didn't make a change: {e}");
    NO_ANSWER.to_owned()
}

/// Does what a typed sentence asks for; the id of the new alarm or timer.
pub async fn say(said: &str) -> Result<u32, String> {
    change(async |r| r.say(said).await).await
}

/// Makes an alarm, or changes one; its id.
pub async fn set_alarm(edit: &AlarmEdit) -> Result<u32, String> {
    let edit = serde_json::to_string(edit).map_err(|e| e.to_string())?;
    change(async |r| r.set_alarm(&edit).await).await
}

pub async fn switch_alarm(id: u32, on: bool) -> Result<(), String> {
    change(async |r| r.switch_alarm(id, on).await).await
}

pub async fn delete_alarm(id: u32) -> Result<(), String> {
    change(async |r| r.delete_alarm(id).await).await
}

/// Starts a timer; its id.
pub async fn start_timer(seconds: u32, name: &str) -> Result<u32, String> {
    change(async |r| r.start_timer(seconds, name).await).await
}

pub async fn pause_timer(id: u32) -> Result<(), String> {
    change(async |r| r.pause_timer(id).await).await
}

pub async fn resume_timer(id: u32) -> Result<(), String> {
    change(async |r| r.resume_timer(id).await).await
}

pub async fn stop_timer(id: u32) -> Result<(), String> {
    change(async |r| r.stop_timer(id).await).await
}

/// Undo, for the alarm or timer that was deleted last.
pub async fn put_back(id: u32) -> Result<(), String> {
    change(async |r| r.put_back(id).await).await
}

/// Plays the chime once.
pub async fn hear() -> Result<(), String> {
    change(async |r| r.hear().await).await
}

/// What can be followed.
pub trait Said: DeserializeOwned {
    /// The ringer's method that says it, as JSON.
    const METHOD: &'static str;
}

/// What rings, without names.
impl Said for RingingView {
    const METHOD: &'static str = "Ringing";
}

/// Everything, for Clock.
impl Said for State {
    const METHOD: &'static str = "State";
}

/// What the ringer says, on a thread of its own: now and after each change, for as long as `tell`
/// returns true. When the ringer is gone nothing rings; while it is only slow, what it said last
/// stays. `who` is for the log.
///
/// Nobody else should ask the ringer for the same: there is one question at a time here, so an
/// older answer never comes after a newer one.
pub fn follow<T: Said>(
    who: &'static str,
    tell: impl Fn(Told<T>) -> bool + Send + 'static,
) -> Again {
    // One question answers everybody who asked before it.
    let (ask, asked) = bounded(1);
    let run = move || {
        let mut wait = SOON;
        loop {
            let began = Instant::now();
            match zbus::block_on(watch(&tell, asked.clone())) {
                Ok(()) => return,
                Err(e) => eprintln!("{who}: can't hear the ringer: {e}"),
            }
            if !tell(Told::Gone) {
                return;
            }
            if began.elapsed() > LATE {
                wait = SOON;
            }
            pause(wait, &asked);
            wait = (wait * 2).min(LATE);
        }
    };
    let thread = thread::Builder::new()
        .name("ringer-watch".to_owned())
        .spawn(run);
    Again {
        ask,
        thread: match thread {
            Ok(handle) => Some(handle.thread().clone()),
            Err(e) => {
                eprintln!("{who}: can't follow the ringer: {e}");
                None
            }
        },
    }
}

/// Waits before the bus is tried again, unless somebody asks in the meantime. The next try begins
/// with that question, so it is taken here.
fn pause(wait: Duration, asked: &Receiver<()>) {
    let until = Instant::now() + wait;
    while asked.try_recv().is_err()
        && let Some(left) = until.checked_duration_since(Instant::now())
    {
        thread::park_timeout(left);
    }
}

/// For who follows the ringer and wants to hear it again before something changes: its sentences
/// grow old by themselves ("Next alarm in 9 hours 12 minutes"). Dropping it ends nothing.
pub struct Again {
    ask: Sender<()>,
    thread: Option<thread::Thread>,
}

impl Again {
    /// Returns at once; what the ringer says is told as ever. Like any question, it also starts a
    /// ringer that isn't running.
    pub fn ask(&self) {
        // When it is full, a question is on its way already.
        let _ = self.ask.try_send(());
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }
}

/// What [`follow`] tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told<T> {
    /// The ringer has (again) begun to answer. It doesn't know about this computer yet
    /// ([`set_machine`]).
    Here,
    Says(T),
    Gone,
}

/// Why [`watch`] goes on.
enum News {
    /// There is something new to hear, or somebody wants to hear it again.
    Ask,
    /// The ringer left. Asking would start it again, which is the session's job.
    Left,
    /// The bus is gone, and nothing will be heard on it any more.
    NoBus,
}

/// Until nobody listens any more. An error when the bus goes away.
async fn watch<T: Said>(tell: &impl Fn(Told<T>) -> bool, asked: Receiver<()>) -> zbus::Result<()> {
    let ringer = ringer(ANSWER_WITHIN).await?;
    let changed = ringer.receive_changed().await?.map(|_| News::Ask);
    let owner = ringer.inner().receive_owner_changed().await?;
    let owner = owner.map(|o| if o.is_some() { News::Ask } else { News::Left });
    // It ends with the bus, whoever may still ask.
    let bus = stream::select(changed, owner).chain(stream::iter([News::NoBus]));
    let mut news = pin!(stream::select(bus, asked.map(|()| News::Ask)));
    let mut here = false;
    loop {
        let view = ask(&ringer).await?;
        if view.is_some() && !here && !tell(Told::Here) {
            return Ok(());
        }
        here = view.is_some();
        if !tell(view.map_or(Told::Gone, Told::Says)) {
            return Ok(());
        }
        loop {
            match news.next().await {
                Some(News::Ask) => break,
                Some(News::Left) => {
                    here = false;
                    if !tell(Told::Gone) {
                        return Ok(());
                    }
                }
                Some(News::NoBus) | None => {
                    return Err(zbus::Error::Failure("the bus is gone".to_owned()));
                }
            }
        }
    }
}

/// What it says now, or `None` when there is no ringer. The first call also starts one that isn't
/// running. On a computer that has just started or woken it may take its time, so one that is
/// there is asked again: the next change may be a long way off.
async fn ask<T: Said>(ringer: &RingerProxy<'_>) -> zbus::Result<Option<T>> {
    let (bus, name) = (ringer.inner().connection(), ringer.inner().destination());
    let mut tries = 0;
    loop {
        let said: zbus::Result<String> = ringer.inner().call(T::METHOD, &()).await;
        let e = match said {
            Ok(said) => return Ok(serde_json::from_str(&said).ok()),
            Err(e) => e,
        };
        let there = fdo::DBusProxy::new(bus).await?;
        if !there.name_has_owner(name.clone()).await? {
            return Ok(None);
        }
        tries += 1;
        if tries == TRIES {
            return Err(e);
        }
        // Nothing else runs on this thread.
        thread::sleep(SOON);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::message::Message;

    /// What comes back from the bus when the ringer refused, or answered with something else.
    fn reply(name: &str, words: &str) -> zbus::Error {
        let call = Message::method_call("/org/pikkoos/Ringer1", "PauseTimer")
            .build(&())
            .expect("a call");
        let reply = Message::error(&call.header(), name).build(&(words,));
        zbus::Error::from(reply.expect("a reply"))
    }

    #[test]
    fn a_refusal_is_said_in_the_ringers_own_words() {
        let gone = "That one isn't there any more.";
        let failed = reply("org.freedesktop.DBus.Error.Failed", gone);
        assert_eq!(words_of(failed), gone);
        let unclear = reply(
            "org.freedesktop.DBus.Error.InvalidArgs",
            "I didn't get that.",
        );
        assert_eq!(words_of(unclear), "I didn't get that.");
        // No ringer, one that doesn't answer, or an answer that isn't a refusal.
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.UnknownMethod",
            "org.pikkoos.Ringer1.Error.Other",
        ] {
            assert_eq!(words_of(reply(name, "details")), NO_ANSWER, "{name}");
        }
        let no_bus = zbus::Error::InputOutput(std::io::Error::other("no bus").into());
        assert_eq!(words_of(no_bus), NO_ANSWER);
    }

    #[test]
    fn a_question_ends_the_wait_and_nothing_else_does() {
        let (ask, asked) = bounded(1);
        let again = Again {
            ask,
            thread: Some(thread::current()),
        };
        // A wake-up that is left over from something else isn't a question.
        thread::current().unpark();
        let began = Instant::now();
        pause(Duration::from_millis(50), &asked);
        assert!(began.elapsed() >= Duration::from_millis(50));
        // Asked before the wait began, twice: one answer is enough for both.
        again.ask();
        again.ask();
        pause(Duration::from_secs(60), &asked);
        assert!(
            asked.is_empty(),
            "or a bus that is gone would be tried without a pause"
        );
        // Asked while it waits.
        let asker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            again.ask();
        });
        pause(Duration::from_secs(60), &asked);
        asker.join().expect("it asked");
        assert!(began.elapsed() < Duration::from_secs(30));
    }
}
