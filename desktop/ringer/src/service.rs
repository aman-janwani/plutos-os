//! What `pikko-ringer` knows, and `org.pikkoos.Ringer1`, through which others ask and answer.
//!
//! A change is on the disk before the caller hears that it was made; if it can't be written it isn't
//! made and the caller is told. Stopping a sound is the exception: it always works.
//!
//! A disk can take seconds to write. One thread has the file and does nothing else, so questions,
//! Stop and the sound never wait for it.

use std::fmt::Display;
use std::future::poll_fn;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::thread;
use std::time::Duration;

use chrono::{Local, NaiveDate};
use futures_util::task::AtomicWaker;
use pikko_apps_core::clock::keeper::{
    AlarmEdit, Answer, Book, Keeper, Machine, Refusal, Ring, Sentence, What,
};
use pikko_apps_core::clock::phrases::{Asked, NotClear, understand};
use pikko_apps_core::clock::{Days, Now, words};
use pikko_bridge::{MissedView, RingKind, RingView, RingingView};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zbus::fdo;
use zbus::object_server::SignalEmitter;

use crate::now::{now, this_boot};
use crate::sound::Want;
use crate::store::Store;
use crate::{NAME, PATH};

pub const NOT_SAVED: &str = "Plutos couldn't save that. The disk may be full.";

/// Why the waiting ends early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// Something was changed, or the computer woke up.
    Look,
    /// Somebody wants to hear what an alarm is like.
    Hear,
    Quit,
}

/// What one look at the clock came to.
#[derive(Debug)]
pub struct Look {
    /// Others have to hear about it.
    pub changed: bool,
    pub want: Want,
    /// How long until the next one.
    pub wait: Duration,
}

/// The alarms and timers, with the file they are kept in and the real clock.
pub struct Desk {
    boot: Uuid,
    inner: Mutex<Inner>,
    /// The thread that has the file.
    disk: Sender<Job>,
    wake: Sender<Wake>,
}

struct Inner {
    keeper: Keeper,
    machine: Machine,
    /// What others were last told about.
    told: Option<(Book, Vec<Ring>, Machine)>,
}

/// The file, and what it holds.
struct Kept {
    store: Store,
    saved: Book,
}

type Job = Box<dyn FnOnce(&mut Kept) + Send>;

impl Kept {
    fn save(&mut self, book: &Book) -> io::Result<()> {
        if *book != self.saved {
            self.store.save(book)?;
            self.saved = book.clone();
        }
        Ok(())
    }
}

/// What the sound is for. The newest alarm counts: one that begins is turned up even when an
/// earlier one was turned down again.
fn sound_for(rings: &[Ring]) -> Want {
    match rings.iter().filter(|r| r.is_alarm()).map(|r| r.id).max() {
        Some(newest) => Want::Alarm(newest),
        None if rings.is_empty() => Want::Nothing,
        None => Want::Timer,
    }
}

/// Everything Clock and the assistant show, names included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub sentence: Sentence,
    /// By the time of the day.
    pub alarms: Vec<AlarmState>,
    /// In the order they were started.
    pub timers: Vec<TimerState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmState {
    pub id: u32,
    pub hour: u8,
    pub minute: u8,
    /// "7:00", or "7:00 AM".
    pub time: String,
    /// "Weekdays", "Tomorrow" or "Snoozed until 7:10".
    pub when: String,
    pub days: Days,
    pub date: Option<NaiveDate>,
    pub name: String,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerState {
    pub id: u32,
    pub name: String,
    /// "10 minute timer".
    pub label: String,
    /// "Ready at 15:20", or "Paused".
    pub when: String,
    pub paused: bool,
    pub length_s: u32,
    pub left_ms: u64,
}

impl Desk {
    /// Reads what was kept in `dir`. `wake` ends the wait after a change.
    pub fn open(dir: PathBuf, wake: Sender<Wake>) -> Desk {
        let boot = this_boot();
        let store = Store::at(dir);
        let book = store.load(&now(boot));
        // A file that had to be set aside is gone, and the book says so: it differs from an empty
        // one and is written at the first look.
        let saved = if book.missed.iter().any(|m| m.what == What::File) {
            Book::default()
        } else {
            book.clone()
        };
        let mut kept = Kept { store, saved };
        let (disk, jobs) = channel::<Job>();
        if let Err(e) = thread::Builder::new()
            .name("ringer-disk".to_owned())
            .spawn(move || jobs.iter().for_each(|job| job(&mut kept)))
        {
            // It rings all the same, and whoever changes something hears that it can't be saved.
            eprintln!("pikko-ringer: nothing can be saved: {e}");
        }
        Desk {
            boot,
            inner: Mutex::new(Inner {
                keeper: Keeper::new(book),
                machine: Machine::default(),
                told: None,
            }),
            disk,
            wake,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks at the clock: what is due rings, and what rang long enough was missed.
    pub fn look(&self) -> Look {
        let mut d = self.lock();
        let now = now(self.boot);
        d.keeper.look(&now, &Local);
        let changed = d.told.as_ref().is_none_or(|(book, rings, machine)| {
            book != d.keeper.book() || rings != d.keeper.rings() || *machine != d.machine
        });
        if changed {
            let told = (
                d.keeper.book().clone(),
                d.keeper.rings().to_vec(),
                d.machine,
            );
            d.told = Some(told);
        }
        Look {
            changed,
            want: sound_for(d.keeper.rings()),
            wait: Duration::from_millis(d.keeper.wait_ms(&now, &Local)),
        }
    }

    /// Has what is new written down.
    pub fn save(self: &Arc<Self>) {
        let desk = self.clone();
        let _ = self.disk.send(Box::new(move |kept| {
            let book = desk.lock().keeper.book().clone();
            if let Err(e) = kept.save(&book) {
                // It is tried again after the next look. Until then the file is behind.
                eprintln!("pikko-ringer: the alarms can't be saved: {e}");
            }
        }));
    }

    /// The same, and waits until it is done.
    pub fn save_and_wait(self: &Arc<Self>) {
        self.save();
        let (tell, told) = channel();
        let _ = self.disk.send(Box::new(move |_| {
            let _ = tell.send(());
        }));
        let _ = told.recv();
    }

    /// Makes a change, unless it is refused or can't be written down: it is tried and written
    /// first, and made when it is safe.
    async fn change<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Keeper, &Now) -> Result<T, Refusal> + Clone + Send + 'static,
    ) -> fdo::Result<T> {
        let desk = self.clone();
        // A timer counts from when it was asked for, however long the disk takes.
        let now = now(self.boot);
        let made = move |kept: &mut Kept| {
            let mut tried = desk.lock().keeper.clone();
            let ringing: Vec<u32> = tried.rings().iter().map(|r| r.id).collect();
            let would = f.clone()(&mut tried, &now).map_err(refused)?;
            if let Err(e) = kept.save(tried.book()) {
                // What it would have silenced stops all the same, as Stop always does. For a timer
                // that rings, that is all that was asked.
                let mut d = desk.lock();
                for ring in ringing {
                    if !tried.rings().iter().any(|r| r.id == ring) {
                        let _ = d.keeper.answer(ring, Answer::Stop, &now);
                    }
                }
                let all = d.keeper.book() == tried.book();
                drop(d);
                desk.again();
                return if all { Ok(would) } else { Err(not_saved(e)) };
            }
            // Something may have been answered meanwhile, so this isn't simply `tried`.
            let done = f(&mut desk.lock().keeper, &now).map_err(refused);
            desk.again();
            done
        };
        let gone = || Err(not_saved("the thread for it is gone"));
        self.on_disk(made).await.unwrap_or_else(gone)
    }

    /// What `work` comes to, done by the thread that has the file. The bus goes on meanwhile:
    /// all its calls are answered by one thread, so none may wait there.
    async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Kept) -> T + Send + 'static,
    ) -> Option<T> {
        let done = Arc::new((Mutex::new(None), AtomicWaker::new()));
        let tell = done.clone();
        let job = move |kept: &mut Kept| {
            let came_to = work(kept);
            *tell.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(came_to);
            tell.1.wake();
        };
        self.disk.send(Box::new(job)).ok()?;
        let came_to = poll_fn(|cx| {
            done.1.register(cx.waker());
            let mut came_to = done.0.lock().unwrap_or_else(PoisonError::into_inner);
            came_to.take().map_or(Poll::Pending, Poll::Ready)
        });
        Some(came_to.await)
    }

    /// Makes a change that mustn't fail or wait: the sound has to stop, also with a full disk.
    fn quieten(&self, f: impl FnOnce(&mut Keeper, &Now) -> Result<(), Refusal>) -> fdo::Result<()> {
        let done = f(&mut self.lock().keeper, &now(self.boot));
        self.again();
        done.map_err(refused)
    }

    /// The waiting thread looks again: it sets the sound, tells others and has it written down.
    fn again(&self) {
        let _ = self.wake.send(Wake::Look);
    }

    fn state(&self) -> State {
        let d = self.lock();
        let (now, h12) = (now(self.boot), d.machine.h12);
        let book = d.keeper.book();
        let mut alarms: Vec<AlarmState> = book
            .alarms
            .iter()
            .map(|a| AlarmState {
                id: a.id,
                hour: a.hour,
                minute: a.minute,
                time: words::time(a.hour, a.minute, h12),
                when: words::when(a, &now, h12, &Local),
                days: a.days,
                date: a.date,
                name: a.name.clone(),
                on: a.on,
            })
            .collect();
        alarms.sort_by_key(|a| (a.hour, a.minute, a.id));
        let timers = book.timers.iter().map(|t| TimerState {
            id: t.id,
            name: t.name.clone(),
            label: words::label(&What::Timer {
                length_s: t.length_s,
            }),
            when: words::ready(t, &now, h12, &Local),
            paused: t.ends.is_none(),
            length_s: t.length_s,
            left_ms: t
                .ends
                .map_or(t.left_ms, |m| u64::try_from(m.left_ms(&now)).unwrap_or(0)),
        });
        State {
            sentence: d.keeper.sentence(d.machine, &now, &Local),
            alarms,
            timers: timers.collect(),
        }
    }

    /// What rings and what was missed. Never with a name.
    fn ringing(&self) -> RingingView {
        let d = self.lock();
        let h12 = d.machine.h12;
        RingingView {
            rings: d
                .keeper
                .rings()
                .iter()
                .map(|r| RingView {
                    id: r.id,
                    kind: if r.is_alarm() {
                        RingKind::Alarm
                    } else {
                        RingKind::Timer
                    },
                    // A snoozed alarm keeps its own time.
                    time: match r.what {
                        What::Alarm { hour, minute } => words::time(hour, minute, h12),
                        _ => words::time_of(r.due, h12, &Local),
                    },
                    label: words::label(&r.what),
                    name: None,
                })
                .collect(),
            missed: d
                .keeper
                .book()
                .missed
                .iter()
                .map(|m| MissedView {
                    id: m.id,
                    text: words::missed(m, h12, &Local),
                })
                .collect(),
        }
    }
}

fn refused(why: Refusal) -> fdo::Error {
    fdo::Error::Failed(why.words().to_owned())
}

fn not_saved(why: impl Display) -> fdo::Error {
    eprintln!("pikko-ringer: a change can't be saved: {why}");
    fdo::Error::Failed(NOT_SAVED.to_owned())
}

fn json(value: &impl Serialize) -> fdo::Result<String> {
    serde_json::to_string(value).map_err(|e| fdo::Error::Failed(e.to_string()))
}

/// The bus object.
pub struct Ringer(Arc<Desk>);

// Plain comments: a doc comment would end up in the description on the bus.
#[zbus::interface(name = "org.pikkoos.Ringer1")]
impl Ringer {
    // [`State`] as JSON.
    fn state(&self) -> fdo::Result<String> {
        json(&self.0.state())
    }

    // [`RingingView`] as JSON, without any name: the lock screen asks for this one only.
    fn ringing(&self) -> fdo::Result<String> {
        json(&self.0.ringing())
    }

    // The name of what rings, empty when it has none.
    fn name(&self, ring: u32) -> String {
        let d = self.0.lock();
        d.keeper.name(ring).unwrap_or_default().to_owned()
    }

    // Makes or changes an alarm, an [`AlarmEdit`] as JSON; its id.
    async fn set_alarm(&self, edit: &str) -> fdo::Result<u32> {
        let edit: AlarmEdit = serde_json::from_str(edit)
            .map_err(|e| fdo::Error::InvalidArgs(format!("not an alarm: {e}")))?;
        let set = move |k: &mut Keeper, now: &Now| k.set_alarm(edit, now, &Local);
        self.0.change(set).await
    }

    async fn switch_alarm(&self, id: u32, on: bool) -> fdo::Result<()> {
        let switch = move |k: &mut Keeper, now: &Now| k.switch_alarm(id, on, now, &Local);
        self.0.change(switch).await
    }

    async fn delete_alarm(&self, id: u32) -> fdo::Result<()> {
        self.0.change(move |k, now| k.delete_alarm(id, now)).await
    }

    async fn start_timer(&self, seconds: u32, name: String) -> fdo::Result<u32> {
        let start = move |k: &mut Keeper, now: &Now| k.start_timer(seconds, &name, now);
        self.0.change(start).await
    }

    async fn pause_timer(&self, id: u32) -> fdo::Result<()> {
        self.0.change(move |k, now| k.pause_timer(id, now)).await
    }

    async fn resume_timer(&self, id: u32) -> fdo::Result<()> {
        self.0.change(move |k, now| k.resume_timer(id, now)).await
    }

    async fn stop_timer(&self, id: u32) -> fdo::Result<()> {
        self.0.change(move |k, now| k.stop_timer(id, now)).await
    }

    // Undo, for the alarm or timer that was deleted last.
    async fn put_back(&self, id: u32) -> fdo::Result<()> {
        self.0.change(move |k, now| k.put_back(id, now)).await
    }

    // Does what a typed sentence asks for; the id of the alarm or timer. One that isn't understood
    // is `InvalidArgs`, so the assistant can go on to something else.
    async fn say(&self, said: &str) -> fdo::Result<u32> {
        let h12 = self.0.lock().machine.h12;
        let asked = understand(said, h12, now(self.0.boot).wall, &Local).map_err(|why| {
            let words = why.words().to_owned();
            match why {
                NotClear::Unknown => fdo::Error::InvalidArgs(words),
                NotClear::NoonOrMidnight => fdo::Error::Failed(words),
            }
        })?;
        let make = move |k: &mut Keeper, now: &Now| match asked {
            Asked::Alarm(edit) => k.set_alarm(edit, now, &Local),
            Asked::Timer { seconds, name } => k.start_timer(seconds, &name, now),
        };
        self.0.change(make).await
    }

    // Plays the chime once, as loud as an alarm gets.
    fn hear(&self) {
        let _ = self.0.wake.send(Wake::Hear);
    }

    // `how`: "stop", "snooze" or "add_minute".
    fn answer(&self, ring: u32, how: &str) -> fdo::Result<()> {
        let answer = match how {
            "stop" => Answer::Stop,
            "snooze" => Answer::Snooze,
            "add_minute" => Answer::AddMinute,
            _ => return Err(fdo::Error::InvalidArgs("not an answer".to_owned())),
        };
        self.0.quieten(|k, now| match k.answer(ring, answer, now) {
            // Two screens may both have the button, and the second finds it stopped already.
            Err(Refusal::NotThere) if answer == Answer::Stop => Ok(()),
            done => done,
        })
    }

    // OK on the quiet card, for the ones it showed.
    fn dismiss(&self, missed: Vec<u32>) -> fdo::Result<()> {
        self.0.quieten(|k, _| {
            k.dismiss(&missed);
            Ok(())
        })
    }

    // Whether the computer should stay awake for what is coming.
    fn keep_awake(&self, on_battery: bool) -> bool {
        let d = self.0.lock();
        d.keeper.keep_awake(on_battery, &now(self.0.boot), &Local)
    }

    // What the desktop knows about this computer; the sentences follow it.
    fn set_machine(&self, h12: bool, battery_sleeps: bool, lid_sleeps: bool) {
        self.0.lock().machine = Machine {
            h12,
            battery_sleeps,
            lid_sleeps,
        };
        self.0.again();
    }

    // Something in here is different now.
    #[zbus(signal)]
    pub async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Answers on the session bus from now on. An error when another one does already: two would write
/// the same file. (Unless told otherwise, zbus takes the name away from whoever has it.)
pub async fn serve(desk: Arc<Desk>) -> zbus::Result<SignalEmitter<'static>> {
    let conn = zbus::connection::Builder::session()
        .name(NAME)
        .allow_name_replacements(false)
        .replace_existing_names(false)
        .serve_at(PATH, Ringer(desk))
        .build()
        .await?;
    SignalEmitter::new(&conn, PATH).map(SignalEmitter::into_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use pikko_apps_core::clock::keeper::Source;

    fn ring(id: u32, source: Source) -> Ring {
        Ring {
            id,
            source,
            what: What::Timer { length_s: 60 },
            due: Utc::now(),
            began_ms: 0,
        }
    }

    #[test]
    fn the_sound_is_for_the_newest_alarm() {
        assert_eq!(sound_for(&[]), Want::Nothing);
        assert_eq!(sound_for(&[ring(4, Source::Timer(1))]), Want::Timer);
        let rings = [
            ring(4, Source::Timer(1)),
            ring(9, Source::Alarm(2)),
            ring(7, Source::Alarm(3)),
        ];
        assert_eq!(sound_for(&rings), Want::Alarm(9));
    }
}
