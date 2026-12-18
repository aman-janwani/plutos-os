//! Keeps the alarms and timers: what rings when someone looks at the clock ([`Keeper::look`]),
//! what was missed, and every change a person can make.
//!
//! Nothing is marked as dealt with before it was answered or rang to its end. So a ringer that
//! dies in the middle finds the alarm due again when it starts, and it rings again.
//!
//! The clock on the wall can be wrong. A computer that also runs Windows often starts hours ahead
//! or behind and is put right a minute later, and one with an empty clock battery starts years
//! back. [`Keeper::look`] therefore takes back what it said about a time that turns out to lie
//! ahead, and remembers it for when the clock goes forward again. What it found too late to ring
//! rings after all if it is due just now.

use chrono::{DateTime, Days as Later, NaiveDate, TimeDelta, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use super::words;
use super::{
    ADD_MS, ALARM_RINGS_MS, Alarm, BATTERY_AHEAD_MS, CENTURY_MS, Days, LATE_MS, MAX_ALARMS,
    MAX_NAME, MAX_TIMER_S, MAX_TIMERS, Moment, Now, SNOOZE_MS, TIMER_RINGS_MS, Timer, instant,
    is_near,
};

/// A clock put back by less than this is a correction: what was dealt with stays dealt with.
const SMALL_STEP: TimeDelta = TimeDelta::seconds(60);
/// A clock that moves this much further than real time was wrong before, or is now.
const JUMP: TimeDelta = TimeDelta::days(1);
/// The quiet card never holds more than this; the oldest go first.
const MAX_MISSED: usize = 20;
/// The longest anyone waits before looking again: a clock or a time zone may have been changed.
const LOOK_AGAIN_MS: u64 = 60_000;

/// Everything that is kept, as it stands in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    pub version: u32,
    pub next_id: u32,
    pub alarms: Vec<Alarm>,
    pub timers: Vec<Timer>,
    pub missed: Vec<Missed>,
}

impl Default for Book {
    fn default() -> Book {
        Book {
            version: Book::VERSION,
            next_id: 1,
            alarms: Vec::new(),
            timers: Vec::new(),
            missed: Vec::new(),
        }
    }
}

impl Book {
    pub const VERSION: u32 = 1;

    /// Whether this could have been written by [`Keeper`]: a file that was changed by something
    /// else isn't guessed at.
    pub fn is_sound(&self) -> bool {
        let mut ids: Vec<u32> = self.alarms.iter().map(|a| a.id).collect();
        ids.extend(self.timers.iter().map(|t| t.id));
        let all = ids.len();
        ids.sort_unstable();
        ids.dedup();
        self.version == Book::VERSION
            && self.alarms.len() <= MAX_ALARMS
            && self.timers.len() <= MAX_TIMERS
            && self.missed.len() <= MAX_MISSED
            && ids.len() == all
            && ids.last().is_none_or(|last| *last < self.next_id)
            // There have to be enough of them left.
            && self.next_id < u32::MAX / 2
            && self.is_near()
            && self
                .alarms
                .iter()
                .all(|a| a.hour < 24 && a.minute < 60 && a.days.is_valid() && name_fits(&a.name))
            && self
                .timers
                .iter()
                .all(|t| (1..=MAX_TIMER_S).contains(&t.length_s) && name_fits(&t.name))
    }

    /// Whether every moment in it can be reckoned with.
    fn is_near(&self) -> bool {
        let near = |t: DateTime<Utc>| is_near(t.date_naive());
        let alarms = self.alarms.iter().all(|a| {
            near(a.after) && a.date.is_none_or(is_near) && a.snoozed.is_none_or(|m| m.is_near())
        });
        let timers = self
            .timers
            .iter()
            .all(|t| t.left_ms <= CENTURY_MS && t.ends.is_none_or(|m| m.is_near()));
        alarms && timers && self.missed.iter().all(|m| near(m.due))
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// When a running timer ends or a snooze is over. Both count real time.
    fn moment(&self, source: Source) -> Option<Moment> {
        match source {
            Source::Alarm(id) => self.alarms.iter().find(|a| a.id == id)?.snoozed,
            Source::Timer(id) => self.timers.iter().find(|t| t.id == id)?.ends,
            Source::File => None,
        }
    }

    /// Notes a miss, in place of an older one of the same alarm; its id.
    fn note(&mut self, source: Source, what: What, due: DateTime<Utc>, why: Why) -> u32 {
        self.missed.retain(|m| m.source != source);
        let id = self.new_id();
        self.show(Missed {
            id,
            source,
            what,
            due,
            why,
        });
        id
    }

    /// Puts a miss on the quiet card.
    fn show(&mut self, missed: Missed) {
        self.missed.push(missed);
        let over = self.missed.len().saturating_sub(MAX_MISSED);
        self.missed.drain(..over);
    }

    /// Notes that the file before this one couldn't be read.
    pub fn note_lost(&mut self, now: DateTime<Utc>) {
        self.note(Source::File, What::File, now, Why::Lost);
    }
}

/// What a ring or a miss came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Alarm(u32),
    Timer(u32),
    File,
}

/// What it is called, as it was when it rang: a later change of the alarm doesn't change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Alarm { hour: u8, minute: u8 },
    Timer { length_s: u32 },
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The computer was asleep or off.
    Off,
    /// The clock or the time zone was set past it.
    Moved,
    /// It rang to its end.
    NoAnswer,
    /// The file couldn't be read.
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Missed {
    pub id: u32,
    pub source: Source,
    pub what: What,
    pub due: DateTime<Utc>,
    pub why: Why,
}

/// Something that rings now. Kept in memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring {
    pub id: u32,
    pub source: Source,
    pub what: What,
    pub due: DateTime<Utc>,
    /// Since when, by [`Now::up_ms`].
    pub began_ms: u64,
}

impl Ring {
    pub fn is_alarm(&self) -> bool {
        matches!(self.source, Source::Alarm(_))
    }

    fn lasts_ms(&self) -> u64 {
        if self.is_alarm() {
            ALARM_RINGS_MS
        } else {
            TIMER_RINGS_MS
        }
    }
}

/// What the desktop knows about this computer, for the sentences.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Machine {
    /// Times as "3:20 PM".
    pub h12: bool,
    /// It runs on battery and goes to sleep by itself after a while.
    pub battery_sleeps: bool,
    /// Closing the lid puts it to sleep.
    pub lid_sleeps: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sentence {
    pub text: String,
    /// It may not ring as things are now.
    pub warn: bool,
}

/// An alarm as a person sets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlarmEdit {
    /// The alarm to change; `None` makes a new one.
    #[serde(default)]
    pub id: Option<u32>,
    pub hour: u8,
    pub minute: u8,
    #[serde(default)]
    pub days: Days,
    /// The day of a one-time alarm; `None` is the next time the clock shows this time.
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub on: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Stop,
    Snooze,
    AddMinute,
}

/// Why a change wasn't made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TooManyAlarms,
    TooManyTimers,
    NotThere,
    NotATime,
    Past,
    TooLong,
    LongName,
    NotNow,
}

impl Refusal {
    pub fn words(self) -> &'static str {
        match self {
            Refusal::TooManyAlarms => {
                "That's 100 alarms, the most Clock can keep. Delete one first."
            }
            Refusal::TooManyTimers => "That's 20 timers, the most Clock can keep. Stop one first.",
            Refusal::NotThere => "That one isn't there any more.",
            Refusal::NotATime => "That isn't a time.",
            Refusal::Past => "That time has already passed.",
            Refusal::TooLong => "A timer can be 24 hours at most.",
            Refusal::LongName => "That name is too long. Use 60 letters or fewer.",
            Refusal::NotNow => "That can't be done while it rings.",
        }
    }
}

fn name_fits(name: &str) -> bool {
    name.chars().count() <= MAX_NAME
}

/// A name on one line, without spaces around it.
fn clean_name(name: &str) -> Result<String, Refusal> {
    let one_line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = one_line.trim().to_owned();
    if name_fits(&name) {
        Ok(name)
    } else {
        Err(Refusal::LongName)
    }
}

/// The day a one-time alarm rings: `wanted` if that is still to come, or without one the first
/// day whose `hour:minute` is.
pub(super) fn day_for<Z: TimeZone>(
    hour: u8,
    minute: u8,
    wanted: Option<NaiveDate>,
    now: DateTime<Utc>,
    zone: &Z,
) -> Option<NaiveDate> {
    let to_come = |d: &NaiveDate| instant(*d, hour, minute, zone).is_some_and(|t| t > now);
    if wanted.is_some() {
        return wanted.filter(to_come);
    }
    let today = now.with_timezone(zone).date_naive();
    (0..3)
        .filter_map(|n| today.checked_add_days(Later::new(n)))
        .find(to_come)
}

/// A timer or a snooze from before this computer started that was missed, as it was. If the clock
/// was ahead at the start, its time is still to come.
#[derive(Debug, Clone)]
struct Over {
    /// The miss on the quiet card.
    missed: u32,
    source: Source,
    ends: Moment,
    /// It rang to its end. Otherwise it was found too late to ring.
    rang: bool,
    /// The snoozed alarm's [`Alarm::after`].
    after: Option<DateTime<Utc>>,
    timer: Option<Timer>,
}

/// An alarm that was found too late to ring, until it is done with: answered, rung to its end or
/// missed again. A ring at a time that turns out to lie ahead doesn't count. If the clock was ahead
/// when it was found too late, its time may come only now.
#[derive(Debug, Clone)]
struct Late {
    /// The miss on the quiet card.
    missed: u32,
    source: Source,
    due: DateTime<Utc>,
    /// Its [`Alarm::after`] until then.
    after: DateTime<Utc>,
}

/// What was known about an alarm before the clock was put back.
#[derive(Debug, Clone)]
struct Before {
    alarm: u32,
    /// Its [`Alarm::after`].
    after: DateTime<Utc>,
    missed: Option<Missed>,
}

/// What was deleted last, for Undo.
#[derive(Debug, Clone)]
struct Removed {
    what: Taken,
    /// Where it stood in its list.
    place: usize,
    /// When, by [`Now::up_ms`].
    up_ms: u64,
}

#[derive(Debug, Clone)]
enum Taken {
    Alarm(Alarm),
    Timer(Timer),
}

/// Only the book is kept. [`Over`], [`Late`] and [`Before`] are for the minutes until the internet
/// puts the clock right, and [`Removed`] for as long as Undo is there.
#[derive(Debug, Clone, Default)]
pub struct Keeper {
    book: Book,
    /// Alarms first, then by the time they were due.
    rings: Vec<Ring>,
    next_ring: u32,
    last: Option<Now>,
    over: Vec<Over>,
    late: Vec<Late>,
    before: Vec<Before>,
    removed: Option<Removed>,
}

impl Keeper {
    pub fn new(book: Book) -> Keeper {
        Keeper {
            book,
            next_ring: 1,
            ..Keeper::default()
        }
    }

    pub fn book(&self) -> &Book {
        &self.book
    }

    pub fn rings(&self) -> &[Ring] {
        &self.rings
    }

    // ------------------------------------------------------------- the clock

    /// Looks at the clock. True when something began or stopped ringing, was missed, or has to
    /// be written down.
    pub fn look<Z: TimeZone>(&mut self, now: &Now, zone: &Z) -> bool {
        let before = (self.book.clone(), self.rings.clone());
        self.follow_the_clock(now, zone);
        self.end_rings(now);
        self.ring_alarms(now, zone);
        self.ring_timers(now);
        self.last = Some(*now);
        before.0 != self.book || before.1 != self.rings
    }

    /// The clock on the wall was set since the last look, or was wrong when this began.
    fn follow_the_clock<Z: TimeZone>(&mut self, now: &Now, zone: &Z) {
        let jump = match &self.last {
            Some(last) if last.boot == now.boot => {
                let real = TimeDelta::milliseconds(now.up_ms as i64 - last.up_ms as i64);
                now.wall - last.wall - real
            }
            _ => TimeDelta::zero(),
        };
        self.take_back(jump < -SMALL_STEP, now, zone);
        self.put_right(now);
        // The clock is past a time it was put back from. When it was set there, all is as it was.
        // When it got there by itself, that time has really come again.
        let (passed, stay): (Vec<Before>, Vec<Before>) =
            self.before.drain(..).partition(|b| b.after <= now.wall);
        self.before = stay;
        if jump > SMALL_STEP {
            for b in passed {
                self.as_before(b, zone);
            }
        }
        // Put forward by more than a day: repeating alarms go on from the new time. A one-time
        // alarm that this skips can't ring any more, and is reported like any other miss.
        if jump > JUMP {
            for a in self.book.alarms.iter_mut().filter(|a| !a.days.is_once()) {
                a.after = now.wall;
            }
        }
        if jump.abs() > SMALL_STEP {
            self.decide_again(now);
        }
    }

    /// Alarms that were found too late to ring, and by the new time aren't: they count from where
    /// they did before.
    fn decide_again(&mut self, now: &Now) {
        let too_late = |l: &Late| (now.wall - l.due).num_milliseconds() > LATE_MS as i64;
        for l in self.late.iter().filter(|l| !too_late(l)) {
            for a in &mut self.book.alarms {
                if l.source == Source::Alarm(a.id) {
                    a.after = l.after.min(now.wall);
                    a.on = a.on || a.done;
                    a.done = false;
                }
            }
            self.book.missed.retain(|m| m.id != l.missed);
        }
    }

    /// Timers and snoozes of this start count real time. What the wall will show then is all that
    /// is left after the next one, so it follows a clock that is set.
    fn put_right(&mut self, now: &Now) {
        let snoozes = self
            .book
            .alarms
            .iter_mut()
            .filter_map(|a| a.snoozed.as_mut());
        let timers = self.book.timers.iter_mut().filter_map(|t| t.ends.as_mut());
        for m in snoozes.chain(timers).filter(|m| m.boot == now.boot) {
            let at = m.on_the_wall(now);
            if (m.at - at).abs() > SMALL_STEP {
                m.at = at;
            }
        }
    }

    /// Takes back what was said about a time that hasn't come yet after all. `put_back`: the clock
    /// went back since the last look, so a timer that was found too late may end only now.
    fn take_back<Z: TimeZone>(&mut self, put_back: bool, now: &Now, zone: &Z) {
        let ahead = |t: DateTime<Utc>| t > now.wall + SMALL_STEP;
        let to_come = |m: Moment| m.left_ms(now) > SMALL_STEP.num_milliseconds();
        let in_time = |o: &Over| put_back && !o.rang && o.ends.left_ms(now) >= -(LATE_MS as i64);
        let book = &mut self.book;
        self.rings
            .retain(|r| !book.moment(r.source).map_or(ahead(r.due), to_come));
        // Timers and snoozes: they are back as they were.
        let (wrong, over): (Vec<Over>, Vec<Over>) = self
            .over
            .drain(..)
            .partition(|o| to_come(o.ends) || in_time(o));
        self.over = over;
        for o in wrong {
            if let Some(timer) = o.timer {
                if book.timers.len() == MAX_TIMERS {
                    continue; // Others have taken its place, so it stays missed.
                }
                book.timers.push(timer);
            }
            for a in &mut book.alarms {
                if o.source == Source::Alarm(a.id) {
                    a.snoozed = Some(o.ends);
                    a.after = o.after.unwrap_or(a.after);
                    a.on = true;
                    a.done = false;
                }
            }
            book.missed.retain(|m| m.id != o.missed);
        }
        // Alarms: they count from now on again.
        let (gone, stay): (Vec<Missed>, Vec<Missed>) = book
            .missed
            .drain(..)
            .partition(|m| matches!(m.source, Source::Alarm(_)) && ahead(m.due));
        book.missed = stay;
        for a in book.alarms.iter_mut().filter(|a| ahead(a.after)) {
            let missed = gone.iter().find(|m| m.source == Source::Alarm(a.id));
            let known = self.before.iter().position(|b| b.alarm == a.id);
            let older = known.map(|i| self.before.remove(i));
            self.before.push(Before {
                alarm: a.id,
                after: older.as_ref().map_or(a.after, |b| b.after.max(a.after)),
                missed: missed.cloned().or(older.and_then(|b| b.missed)),
            });
            a.after = now.wall;
            if a.done && a.once_at(zone).is_some_and(ahead) {
                a.on = true;
                a.done = false;
            }
        }
    }

    /// The clock is right again, and this is what was known before it was wrong.
    fn as_before<Z: TimeZone>(&mut self, b: Before, zone: &Z) {
        let source = Source::Alarm(b.alarm);
        if self.rings.iter().any(|r| r.source == source) {
            return;
        }
        let Ok(i) = self.alarm_at(b.alarm) else {
            return;
        };
        let a = &mut self.book.alarms[i];
        a.after = a.after.max(b.after);
        if a.on && a.snoozed.is_none() && a.once_at(zone).is_some_and(|t| t <= a.after) {
            a.on = false;
            a.done = true;
        }
        if let Some(missed) = b.missed
            && !self.book.missed.iter().any(|m| m.source == source)
        {
            self.book.show(missed);
        }
    }

    /// What has rung long enough without an answer was missed.
    fn end_rings(&mut self, now: &Now) {
        let (over, stay): (Vec<Ring>, Vec<Ring>) = self
            .rings
            .drain(..)
            .partition(|r| now.up_ms.saturating_sub(r.began_ms) >= r.lasts_ms());
        self.rings = stay;
        for r in over {
            self.miss(r.source, r.what, r.due, Why::NoAnswer, true, now);
        }
    }

    fn ring_alarms<Z: TimeZone>(&mut self, now: &Now, zone: &Z) {
        for i in 0..self.book.alarms.len() {
            let a = &self.book.alarms[i];
            let (source, what) = (
                Source::Alarm(a.id),
                What::Alarm {
                    hour: a.hour,
                    minute: a.minute,
                },
            );
            if self.rings.iter().any(|r| r.source == source) {
                continue;
            }
            if let Some(snoozed) = a.snoozed
                && snoozed.left_ms(now) <= 0
            {
                let due = snoozed.on_the_wall(now);
                if snoozed.left_ms(now).unsigned_abs() <= LATE_MS {
                    self.ring(source, what, due, now);
                    continue;
                }
                self.miss(source, what, due, Why::NoAnswer, false, now);
            }
            let Some(due) = self.book.alarms[i].latest(now.wall, zone) else {
                continue;
            };
            if (now.wall - due).num_milliseconds() <= LATE_MS as i64 {
                self.book.alarms[i].snoozed = None;
                self.ring(source, what, due, now);
            } else {
                let why = self.why_late(due, now);
                let after = self.book.alarms[i].after;
                let missed = self.miss(source, what, due, why, false, now);
                self.late.push(Late {
                    missed,
                    source,
                    due,
                    after,
                });
            }
        }
    }

    /// Why an alarm is found too late to ring. While someone looks at the clock every minute, only
    /// a clock or a time zone that was changed goes past one; unless the computer wasn't even on
    /// then, and it is the new time that is right.
    fn why_late(&self, due: DateTime<Utc>, now: &Now) -> Why {
        let looked = self.last.is_some_and(|last| {
            last.boot == now.boot && now.up_ms.saturating_sub(last.up_ms) <= LATE_MS
        });
        if looked && due > now.wall - super::delta(now.up_ms) {
            Why::Moved
        } else {
            Why::Off
        }
    }

    fn ring_timers(&mut self, now: &Now) {
        let due: Vec<(Source, What, Moment)> = self
            .book
            .timers
            .iter()
            .filter_map(|t| {
                let ends = t.ends.filter(|e| e.left_ms(now) <= 0)?;
                let what = What::Timer {
                    length_s: t.length_s,
                };
                Some((Source::Timer(t.id), what, ends))
            })
            .filter(|(source, ..)| !self.rings.iter().any(|r| r.source == *source))
            .collect();
        for (source, what, ends) in due {
            let at = ends.on_the_wall(now);
            if ends.left_ms(now).unsigned_abs() <= LATE_MS {
                self.ring(source, what, at, now);
            } else {
                self.miss(source, what, at, Why::Off, false, now);
            }
        }
    }

    fn ring(&mut self, source: Source, what: What, due: DateTime<Utc>, now: &Now) {
        let id = self.next_ring;
        self.next_ring += 1;
        self.rings.push(Ring {
            id,
            source,
            what,
            due,
            began_ms: now.up_ms,
        });
        self.rings.sort_by_key(|r| (!r.is_alarm(), r.due, r.id));
    }

    /// Nobody answered (`rang`), or it came too late to ring. The id of the miss.
    fn miss(
        &mut self,
        source: Source,
        what: What,
        due: DateTime<Utc>,
        why: Why,
        rang: bool,
        now: &Now,
    ) -> u32 {
        let ends = self.book.moment(source);
        let alarms = &self.book.alarms;
        let alarm = alarms.iter().find(|a| source == Source::Alarm(a.id));
        let after = alarm.map(|a| a.after);
        let timers = &self.book.timers;
        let timer = timers.iter().find(|t| source == Source::Timer(t.id));
        let timer = timer.cloned();
        self.done_with(source, due);
        let missed = self.book.note(source, what, due, why);
        // One that began since the start counted real time, so nothing was wrong about it.
        if let Some(ends) = ends.filter(|m| m.boot != now.boot) {
            self.over.push(Over {
                missed,
                source,
                ends,
                rang,
                after,
                timer,
            });
        }
        missed
    }

    /// The alarm or timer rang, or never will: a timer goes, a one-time alarm is switched off, and
    /// a repeating one waits for its next day.
    fn done_with(&mut self, source: Source, due: DateTime<Utc>) {
        self.late.retain(|l| l.source != source);
        match source {
            Source::Alarm(id) => {
                if let Some(a) = self.book.alarms.iter_mut().find(|a| a.id == id) {
                    a.after = a.after.max(due);
                    a.snoozed = None;
                    if a.days.is_once() {
                        a.on = false;
                        a.done = true;
                    }
                }
            }
            Source::Timer(id) => self.book.timers.retain(|t| t.id != id),
            Source::File => {}
        }
    }

    /// How long from now each alarm that is on and each running timer is due.
    fn coming<Z: TimeZone>(&self, now: &Now, zone: &Z) -> Vec<(Source, u64)> {
        let until = |ms: i64| u64::try_from(ms).unwrap_or(0);
        let mut all = Vec::new();
        for a in &self.book.alarms {
            if let Some(m) = a.snoozed {
                all.push((Source::Alarm(a.id), until(m.left_ms(now))));
            }
            if let Some(t) = a.next(now.wall, zone) {
                let left = (t - now.wall).num_milliseconds();
                all.push((Source::Alarm(a.id), until(left)));
            }
        }
        for t in &self.book.timers {
            if let Some(m) = t.ends {
                all.push((Source::Timer(t.id), until(m.left_ms(now))));
            }
        }
        all.retain(|(source, _)| !self.rings.iter().any(|r| r.source == *source));
        all
    }

    /// How long until it has to look again, at most a minute.
    pub fn wait_ms<Z: TimeZone>(&self, now: &Now, zone: &Z) -> u64 {
        let ends = self
            .rings
            .iter()
            .map(|r| (r.began_ms + r.lasts_ms()).saturating_sub(now.up_ms));
        self.coming(now, zone)
            .into_iter()
            .map(|(_, ms)| ms)
            .chain(ends)
            .min()
            // A millisecond more, so it isn't a moment too early.
            .map_or(LOOK_AGAIN_MS, |ms| (ms + 1).min(LOOK_AGAIN_MS))
    }

    // ------------------------------------------------------- what others ask

    /// Whether an alarm rings now, or only timers; `None` when nothing does.
    pub fn alarm_rings(&self) -> Option<bool> {
        self.rings.first().map(Ring::is_alarm)
    }

    /// The name behind a ring.
    pub fn name(&self, ring: u32) -> Option<&str> {
        let source = self.rings.iter().find(|r| r.id == ring)?.source;
        let name = match source {
            Source::Alarm(id) => &self.book.alarms.iter().find(|a| a.id == id)?.name,
            Source::Timer(id) => &self.book.timers.iter().find(|t| t.id == id)?.name,
            Source::File => return None,
        };
        Some(name.as_str()).filter(|n| !n.is_empty())
    }

    /// Whether the computer should stay awake: plugged in, while any alarm or timer is on; on
    /// battery, while something is due within the hour. And while something rings.
    pub fn keep_awake<Z: TimeZone>(&self, on_battery: bool, now: &Now, zone: &Z) -> bool {
        let within = if on_battery {
            BATTERY_AHEAD_MS
        } else {
            u64::MAX
        };
        !self.rings.is_empty() || self.coming(now, zone).iter().any(|(_, ms)| *ms <= within)
    }

    /// The sentence under the time: when the next alarm rings, and whether it can.
    pub fn sentence<Z: TimeZone>(&self, m: Machine, now: &Now, zone: &Z) -> Sentence {
        let coming = self.coming(now, zone);
        let too_far = coming
            .iter()
            .map(|(_, ms)| *ms)
            .filter(|ms| *ms > BATTERY_AHEAD_MS)
            .min();
        if let Some(ms) = too_far.filter(|_| m.battery_sleeps) {
            let at = words::time_of(now.wall + super::delta(ms), m.h12, zone);
            return Sentence {
                text: format!("Plug this computer in, or it may be asleep at {at}."),
                warn: true,
            };
        }
        let next = coming
            .iter()
            .filter(|(source, _)| matches!(source, Source::Alarm(_)))
            .map(|(_, ms)| *ms)
            .min();
        let text = match next {
            None => "No alarm is on.".to_owned(),
            Some(ms) => {
                let lid = if m.lid_sleeps {
                    " Keep the lid open."
                } else {
                    ""
                };
                format!("Next alarm in {}.{lid}", words::span(ms))
            }
        };
        Sentence { text, warn: false }
    }

    // ------------------------------------------------------- changes

    /// Makes an alarm, or changes one; its id.
    pub fn set_alarm<Z: TimeZone>(
        &mut self,
        edit: AlarmEdit,
        now: &Now,
        zone: &Z,
    ) -> Result<u32, Refusal> {
        if edit.hour > 23
            || edit.minute > 59
            || !edit.days.is_valid()
            || !edit.date.is_none_or(is_near)
        {
            return Err(Refusal::NotATime);
        }
        let name = clean_name(&edit.name)?;
        // Only the name is new: everything else stays as it is, a snooze and the day too.
        let only_name = |a: &Alarm| {
            (a.hour, a.minute, a.days, a.on) == (edit.hour, edit.minute, edit.days, edit.on)
                && edit.date.is_none_or(|day| a.date == Some(day))
        };
        let alarms = &mut self.book.alarms;
        if let Some(a) = alarms.iter_mut().find(|a| Some(a.id) == edit.id)
            && only_name(a)
        {
            a.name = name;
            return Ok(a.id);
        }
        let date = if edit.days.is_once() && edit.on {
            let day = day_for(edit.hour, edit.minute, edit.date, now.wall, zone);
            Some(day.ok_or(Refusal::Past)?)
        } else {
            edit.date.filter(|_| edit.days.is_once())
        };
        let place = match edit.id {
            Some(id) => Some(self.alarm_at(id)?),
            None if self.book.alarms.len() >= MAX_ALARMS => return Err(Refusal::TooManyAlarms),
            None => None,
        };
        let id = edit.id.unwrap_or_else(|| self.book.new_id());
        let alarm = Alarm {
            id,
            hour: edit.hour,
            minute: edit.minute,
            days: edit.days,
            date,
            name,
            on: edit.on,
            done: false,
            after: now.wall,
            snoozed: None,
        };
        match place {
            Some(i) => self.book.alarms[i] = alarm,
            None => self.book.alarms.push(alarm),
        }
        self.forget(id);
        Ok(id)
    }

    pub fn switch_alarm<Z: TimeZone>(
        &mut self,
        id: u32,
        on: bool,
        now: &Now,
        zone: &Z,
    ) -> Result<(), Refusal> {
        let i = self.alarm_at(id)?;
        let a = &mut self.book.alarms[i];
        if a.on == on {
            return Ok(());
        }
        if on && a.days.is_once() {
            // Its own day if that is still to come, else the next time the clock shows it.
            a.date = day_for(a.hour, a.minute, a.date, now.wall, zone)
                .or_else(|| day_for(a.hour, a.minute, None, now.wall, zone));
        }
        a.on = on;
        a.done = false;
        a.after = now.wall;
        a.snoozed = None;
        self.forget(id);
        Ok(())
    }

    /// [`Keeper::put_back`] takes it back.
    pub fn delete_alarm(&mut self, id: u32, now: &Now) -> Result<(), Refusal> {
        let place = self.alarm_at(id)?;
        self.stop_ringing(Source::Alarm(id));
        self.removed = Some(Removed {
            what: Taken::Alarm(self.book.alarms.remove(place)),
            place,
            up_ms: now.up_ms,
        });
        self.forget(id);
        Ok(())
    }

    /// Starts a timer; its id.
    pub fn start_timer(&mut self, length_s: u32, name: &str, now: &Now) -> Result<u32, Refusal> {
        if length_s == 0 {
            return Err(Refusal::NotATime);
        }
        if length_s > MAX_TIMER_S {
            return Err(Refusal::TooLong);
        }
        let name = clean_name(name)?;
        if self.book.timers.len() >= MAX_TIMERS {
            return Err(Refusal::TooManyTimers);
        }
        let id = self.book.new_id();
        self.book.timers.push(Timer {
            id,
            name,
            length_s,
            ends: Some(Moment::after(now, u64::from(length_s) * 1000)),
            left_ms: 0,
        });
        Ok(id)
    }

    pub fn pause_timer(&mut self, id: u32, now: &Now) -> Result<(), Refusal> {
        self.not_ringing(Source::Timer(id))?;
        let t = self.timer(id)?;
        if let Some(ends) = t.ends.take() {
            t.left_ms = u64::try_from(ends.left_ms(now)).unwrap_or(0);
        }
        Ok(())
    }

    pub fn resume_timer(&mut self, id: u32, now: &Now) -> Result<(), Refusal> {
        let t = self.timer(id)?;
        if t.ends.is_none() {
            t.ends = Some(Moment::after(now, t.left_ms));
            t.left_ms = 0;
        }
        Ok(())
    }

    /// [`Keeper::put_back`] takes it back, unless it rang: then Stop was the answer.
    pub fn stop_timer(&mut self, id: u32, now: &Now) -> Result<(), Refusal> {
        if self.stop_ringing(Source::Timer(id)) {
            return Ok(());
        }
        let place = self.book.timers.iter().position(|t| t.id == id);
        let place = place.ok_or(Refusal::NotThere)?;
        self.removed = Some(Removed {
            what: Taken::Timer(self.book.timers.remove(place)),
            place,
            up_ms: now.up_ms,
        });
        Ok(())
    }

    /// Undo: what was deleted last is there again as it was. Only for as long as it can still ring
    /// if its time came meanwhile.
    pub fn put_back(&mut self, id: u32, now: &Now) -> Result<(), Refusal> {
        let r = self.removed.take_if(|r| match &r.what {
            Taken::Alarm(a) => a.id == id,
            Taken::Timer(t) => t.id == id,
        });
        let r = r
            .filter(|r| now.up_ms.saturating_sub(r.up_ms) <= LATE_MS)
            .ok_or(Refusal::NotThere)?;
        let (alarms, timers) = (&mut self.book.alarms, &mut self.book.timers);
        match r.what {
            Taken::Alarm(_) if alarms.len() >= MAX_ALARMS => Err(Refusal::TooManyAlarms),
            Taken::Timer(_) if timers.len() >= MAX_TIMERS => Err(Refusal::TooManyTimers),
            Taken::Alarm(a) => {
                alarms.insert(r.place.min(alarms.len()), a);
                Ok(())
            }
            Taken::Timer(t) => {
                timers.insert(r.place.min(timers.len()), t);
                Ok(())
            }
        }
    }

    /// Answers what rings.
    pub fn answer(&mut self, ring: u32, answer: Answer, now: &Now) -> Result<(), Refusal> {
        let r = self
            .rings
            .iter()
            .find(|r| r.id == ring)
            .cloned()
            .ok_or(Refusal::NotThere)?;
        match (r.source, answer) {
            (_, Answer::Stop) => self.done_with(r.source, r.due),
            (Source::Alarm(id), Answer::Snooze) => {
                let i = self.alarm_at(id)?;
                let a = &mut self.book.alarms[i];
                a.after = a.after.max(r.due);
                a.snoozed = Some(Moment::after(now, SNOOZE_MS));
                self.late.retain(|l| l.source != r.source);
            }
            (Source::Timer(id), Answer::AddMinute) => {
                self.timer(id)?.ends = Some(Moment::after(now, ADD_MS));
            }
            _ => return Err(Refusal::NotNow),
        }
        self.silence(r.source);
        Ok(())
    }

    /// OK on the quiet card, for what it showed. True when that changed something.
    pub fn dismiss(&mut self, missed: &[u32]) -> bool {
        let before = self.book.missed.len();
        self.book.missed.retain(|m| !missed.contains(&m.id));
        self.book.missed.len() != before
    }

    fn silence(&mut self, source: Source) {
        self.rings.retain(|r| r.source != source);
    }

    /// As if Stop were pressed. False when it doesn't ring.
    fn stop_ringing(&mut self, source: Source) -> bool {
        let Some(due) = self
            .rings
            .iter()
            .find(|r| r.source == source)
            .map(|r| r.due)
        else {
            return false;
        };
        self.done_with(source, due);
        self.silence(source);
        true
    }

    /// A person changed this alarm: what it was before no longer counts.
    fn forget(&mut self, alarm: u32) {
        let source = Source::Alarm(alarm);
        self.silence(source);
        self.over.retain(|o| o.source != source);
        self.late.retain(|l| l.source != source);
        self.before.retain(|b| b.alarm != alarm);
    }

    fn not_ringing(&self, source: Source) -> Result<(), Refusal> {
        if self.rings.iter().any(|r| r.source == source) {
            return Err(Refusal::NotNow);
        }
        Ok(())
    }

    fn alarm_at(&self, id: u32) -> Result<usize, Refusal> {
        self.book
            .alarms
            .iter()
            .position(|a| a.id == id)
            .ok_or(Refusal::NotThere)
    }

    fn timer(&mut self, id: u32) -> Result<&mut Timer, Refusal> {
        self.book
            .timers
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or(Refusal::NotThere)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;
    use chrono_tz::Europe::{Berlin, London};
    use chrono_tz::Tz;
    use uuid::Uuid;

    const MIN: u64 = 60_000;

    /// A desk with a clock that moves only when a test says so.
    struct Desk {
        keeper: Keeper,
        now: Now,
        zone: Tz,
    }

    /// London in winter, so local time is UTC.
    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
    }

    impl Desk {
        /// Thursday 17 December 2026 at `hour:minute`, the computer on for a minute.
        fn at(hour: u32, minute: u32) -> Desk {
            Desk {
                keeper: Keeper::new(Book::default()),
                now: Now {
                    wall: at(17, hour, minute),
                    boot: Uuid::from_u128(1),
                    up_ms: MIN,
                },
                zone: London,
            }
        }

        fn look(&mut self) -> bool {
            self.keeper.look(&self.now, &self.zone)
        }

        /// Real time passes, and it looks once at the end.
        fn pass_ms(&mut self, ms: u64) -> bool {
            self.now.wall += crate::clock::delta(ms);
            self.now.up_ms += ms;
            self.look()
        }

        fn pass(&mut self, minutes: u64) -> bool {
            self.pass_ms(minutes * MIN)
        }

        /// Someone sets the clock on the wall.
        fn set_clock(&mut self, wall: DateTime<Utc>) -> bool {
            self.now.wall = wall;
            self.look()
        }

        /// The ringer dies and another one starts: only the file is left.
        fn next_ringer(&mut self) -> bool {
            let file = serde_json::to_string(self.keeper.book()).expect("JSON");
            let book: Book = serde_json::from_str(&file).expect("the file reads back");
            assert!(book.is_sound(), "a book it wrote itself is sound");
            self.keeper = Keeper::new(book);
            self.look()
        }

        /// The computer is off until `wall`, then started.
        fn restart(&mut self, wall: DateTime<Utc>) -> bool {
            self.now = Now {
                wall,
                boot: Uuid::from_u128(self.now.boot.as_u128() + 1),
                up_ms: 20_000,
            };
            self.next_ringer()
        }

        fn alarm(&mut self, hour: u8, minute: u8, days: Days) -> u32 {
            let edit = AlarmEdit {
                id: None,
                hour,
                minute,
                days,
                date: None,
                name: "Tea".to_owned(),
                on: true,
            };
            self.keeper
                .set_alarm(edit, &self.now, &self.zone)
                .expect("an alarm")
        }

        fn timer(&mut self, minutes: u32) -> u32 {
            self.keeper
                .start_timer(minutes * 60, "Rice", &self.now)
                .expect("a timer")
        }

        fn answer(&mut self, answer: Answer) {
            let id = self.keeper.rings()[0].id;
            self.keeper.answer(id, answer, &self.now).expect("rings");
        }

        fn rings(&self) -> Vec<Source> {
            self.keeper.rings().iter().map(|r| r.source).collect()
        }

        fn missed(&self) -> Vec<String> {
            self.keeper
                .book()
                .missed
                .iter()
                .map(|m| words::missed(m, false, &self.zone))
                .collect()
        }

        fn is_on(&self, id: u32) -> bool {
            let alarms = &self.keeper.book().alarms;
            alarms.iter().find(|a| a.id == id).expect("there").on
        }
    }

    #[test]
    fn rings_at_the_minute_and_stops_when_answered() {
        let mut d = Desk::at(6, 58);
        let id = d.alarm(7, 0, Days::EVERY);
        assert!(!d.pass(1), "a minute early nothing happens");
        assert!(d.pass(1));
        assert_eq!(d.rings(), [Source::Alarm(id)]);
        assert_eq!(d.keeper.rings()[0].due, at(17, 7, 0));
        assert_eq!(d.keeper.alarm_rings(), Some(true));
        assert_eq!(d.keeper.name(d.keeper.rings()[0].id), Some("Tea"));
        assert!(!d.pass(1), "it goes on ringing, and isn't started twice");
        d.answer(Answer::Stop);
        assert!(d.rings().is_empty());
        assert!(!d.pass(5), "the same minute doesn't ring again");
        assert!(d.is_on(id), "a daily alarm stays on");
        d.pass(24 * 60 - 7);
        assert!(d.rings().is_empty());
        d.pass(1);
        assert_eq!(d.rings(), [Source::Alarm(id)], "and rings the next day");
        assert!(d.missed().is_empty());
    }

    #[test]
    fn a_snoozed_alarm_rings_ten_minutes_later_and_again() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::ONCE);
        d.pass(1);
        for _ in 0..4 {
            d.answer(Answer::Snooze);
            assert!(d.rings().is_empty());
            assert!(d.is_on(id), "a snoozed one-time alarm is still on");
            d.pass(9);
            assert!(d.rings().is_empty(), "nine minutes is too early");
            d.pass(1);
            assert_eq!(d.rings(), [Source::Alarm(id)]);
            assert_eq!(
                d.keeper.rings()[0].what,
                What::Alarm { hour: 7, minute: 0 },
                "it is still the 7:00 alarm"
            );
        }
        d.answer(Answer::Stop);
        assert!(!d.is_on(id), "a one-time alarm is off once it is stopped");
        d.pass(60 * 24 * 2);
        assert!(d.rings().is_empty() && d.missed().is_empty());
    }

    #[test]
    fn a_snooze_survives_a_restart() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::EVERY);
        d.pass(1);
        d.answer(Answer::Snooze);
        d.restart(at(17, 7, 4));
        assert!(d.rings().is_empty());
        d.pass(6);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
        // And one whose time went by while the computer was off is a miss.
        d.answer(Answer::Snooze);
        d.restart(at(17, 9, 0));
        assert!(d.rings().is_empty());
        assert_eq!(d.missed(), ["You missed the 7:00 alarm."]);
    }

    #[test]
    fn a_snoozed_alarm_that_rings_again_isnt_lost_with_the_ringer() {
        for computer_too in [false, true] {
            let mut d = Desk::at(6, 59);
            let id = d.alarm(7, 0, Days::ONCE);
            d.pass(1);
            d.answer(Answer::Snooze);
            d.pass(10);
            assert_eq!(d.rings(), [Source::Alarm(id)]);
            if computer_too {
                d.restart(at(17, 7, 12));
            } else {
                d.next_ringer();
            }
            assert_eq!(d.rings(), [Source::Alarm(id)], "nobody has answered it");
            d.answer(Answer::Stop);
            d.next_ringer();
            assert!(d.rings().is_empty() && d.missed().is_empty());
            assert!(!d.is_on(id));
        }
    }

    #[test]
    fn a_snoozed_alarm_nobody_answers_is_missed_once() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::EVERY);
        d.pass(1);
        d.answer(Answer::Snooze);
        d.pass(10);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
        d.pass(10);
        assert!(d.rings().is_empty());
        assert_eq!(d.missed(), ["You missed the 7:00 alarm."]);
        assert!(!d.pass(1), "and it isn't rung or missed again");
    }

    #[test]
    fn add_a_minute_rings_a_minute_later() {
        let mut d = Desk::at(12, 0);
        let id = d.timer(10);
        d.pass(10);
        assert_eq!(d.rings(), [Source::Timer(id)]);
        assert_eq!(d.keeper.alarm_rings(), Some(false));
        d.answer(Answer::AddMinute);
        assert!(d.rings().is_empty());
        d.pass_ms(59_000);
        assert!(d.rings().is_empty());
        d.pass_ms(1_000);
        assert_eq!(d.rings(), [Source::Timer(id)]);
        d.answer(Answer::Stop);
        assert!(d.keeper.book().timers.is_empty(), "a stopped timer is gone");
    }

    #[test]
    fn an_answer_that_doesnt_fit_changes_nothing() {
        let mut d = Desk::at(6, 59);
        d.alarm(7, 0, Days::EVERY);
        d.timer(1);
        d.pass(1);
        let ids: Vec<u32> = d.keeper.rings().iter().map(|r| r.id).collect();
        let before = d.keeper.book().clone();
        assert_eq!(
            d.keeper.answer(ids[0], Answer::AddMinute, &d.now),
            Err(Refusal::NotNow)
        );
        assert_eq!(
            d.keeper.answer(ids[1], Answer::Snooze, &d.now),
            Err(Refusal::NotNow)
        );
        assert_eq!(
            d.keeper.answer(999, Answer::Stop, &d.now),
            Err(Refusal::NotThere)
        );
        assert_eq!(d.keeper.rings().len(), 2);
        assert_eq!(d.keeper.book(), &before);
    }

    #[test]
    fn ten_minutes_late_rings_eleven_is_missed() {
        for (minute, rings) in [(5, true), (10, true), (11, false)] {
            let mut d = Desk::at(6, 0);
            let id = d.alarm(7, 0, Days::EVERY);
            d.restart(at(17, 7, minute));
            if rings {
                assert_eq!(d.rings(), [Source::Alarm(id)], "{minute} minutes late");
                assert!(d.missed().is_empty());
            } else {
                assert!(d.rings().is_empty(), "{minute} minutes late");
                assert_eq!(
                    d.missed(),
                    ["Your 7:00 alarm didn't ring. The computer was asleep or off."]
                );
            }
        }
    }

    #[test]
    fn the_same_holds_for_a_computer_that_slept() {
        // Asleep the time since the start goes on too.
        let mut d = Desk::at(6, 0);
        d.alarm(7, 0, Days::EVERY);
        d.pass(69);
        assert_eq!(d.rings().len(), 1, "woken 9 minutes late");
        let mut d = Desk::at(6, 0);
        d.alarm(7, 0, Days::EVERY);
        d.look();
        d.pass(90);
        assert!(d.rings().is_empty());
        assert_eq!(
            d.missed(),
            ["Your 7:00 alarm didn't ring. The computer was asleep or off."]
        );
    }

    #[test]
    fn a_week_off_is_one_miss_for_each_alarm() {
        let mut d = Desk::at(12, 0);
        d.alarm(7, 0, Days::EVERY);
        d.alarm(9, 30, Days::EVERY);
        d.restart(at(24, 12, 0));
        assert_eq!(
            d.missed(),
            [
                "Your 7:00 alarm didn't ring. The computer was asleep or off.",
                "Your 9:30 alarm didn't ring. The computer was asleep or off.",
            ]
        );
        assert_eq!(d.keeper.book().missed[0].due, at(24, 7, 0));
        // The next day's takes its place.
        d.pass(24 * 60);
        assert_eq!(d.missed().len(), 2);
        assert_eq!(d.keeper.book().missed[0].due, at(25, 7, 0));
        // OK takes away what was shown, and nothing else.
        let shown = [d.keeper.book().missed[0].id];
        assert!(d.keeper.dismiss(&shown));
        assert!(!d.keeper.dismiss(&shown), "a second OK changes nothing");
        assert_eq!(d.missed().len(), 1);
    }

    #[test]
    fn nobody_answers() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::EVERY);
        d.timer(1);
        d.pass(1);
        assert_eq!(d.rings().len(), 2);
        assert_eq!(d.rings()[0], Source::Alarm(id), "alarms come first");
        d.pass_ms(2 * MIN - 1);
        assert_eq!(d.rings().len(), 2);
        d.pass_ms(1);
        assert_eq!(d.rings(), [Source::Alarm(id)], "a timer rings two minutes");
        assert_eq!(d.missed(), ["Your 1 minute timer ended at 7:00."]);
        d.pass_ms(8 * MIN - 1);
        assert_eq!(d.rings().len(), 1);
        d.pass_ms(1);
        assert!(d.rings().is_empty(), "an alarm rings ten");
        assert_eq!(d.missed()[1], "You missed the 7:00 alarm.");
        assert!(d.is_on(id));
        assert!(!d.pass(1), "and it isn't rung or missed again");
    }

    #[test]
    fn a_one_time_alarm_switches_off_and_stays() {
        // Missed because the computer was off.
        let mut d = Desk::at(6, 0);
        let id = d.alarm(7, 0, Days::ONCE);
        d.restart(at(17, 8, 0));
        assert!(!d.is_on(id));
        assert_eq!(d.missed().len(), 1);
        // Rang to its end.
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::ONCE);
        d.pass(1);
        d.pass(10);
        assert!(!d.is_on(id));
        assert_eq!(d.missed(), ["You missed the 7:00 alarm."]);
    }

    #[test]
    fn a_ringer_that_dies_while_it_rings_rings_again() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::ONCE);
        let timer = d.timer(1);
        d.pass(1);
        assert_eq!(d.rings().len(), 2);
        // The file as it was while it rang.
        d.restart(at(17, 7, 1));
        assert_eq!(d.rings(), [Source::Alarm(id), Source::Timer(timer)]);
        // Answered, it stays answered.
        d.answer(Answer::Stop);
        d.answer(Answer::Stop);
        d.restart(at(17, 7, 2));
        assert!(d.rings().is_empty() && d.missed().is_empty());
    }

    #[test]
    fn changing_switching_or_deleting_a_ringing_alarm_stops_it() {
        let ringing = || {
            let mut d = Desk::at(6, 59);
            let id = d.alarm(7, 0, Days::EVERY);
            d.pass(1);
            assert_eq!(d.rings().len(), 1);
            (d, id)
        };
        let (mut d, id) = ringing();
        d.keeper
            .switch_alarm(id, false, &d.now, &d.zone)
            .expect("there");
        assert!(d.rings().is_empty() && !d.pass(1));
        let (mut d, id) = ringing();
        d.keeper.delete_alarm(id, &d.now).expect("there");
        assert!(d.rings().is_empty() && !d.pass(1));
        let (mut d, id) = ringing();
        let edit = AlarmEdit {
            id: Some(id),
            hour: 7,
            minute: 5,
            days: Days::EVERY,
            date: None,
            name: String::new(),
            on: true,
        };
        d.keeper.set_alarm(edit, &d.now, &d.zone).expect("there");
        assert!(d.rings().is_empty());
        d.pass(5);
        assert_eq!(d.rings(), [Source::Alarm(id)], "and rings at its new time");
        assert_eq!(
            d.keeper.name(d.keeper.rings()[0].id),
            None,
            "it has no name"
        );
    }

    #[test]
    fn a_new_name_changes_nothing_else() {
        for days in [Days::EVERY, Days::ONCE] {
            // Snoozed: 7:00 is over, the snooze and the day aren't.
            let mut d = Desk::at(6, 59);
            let id = d.alarm(7, 0, days);
            d.pass(1);
            d.answer(Answer::Snooze);
            let was = d.keeper.book().alarms[0].clone();
            let renamed = AlarmEdit {
                id: Some(id),
                hour: 7,
                minute: 0,
                days,
                date: was.date,
                name: "Run".to_owned(),
                on: true,
            };
            let set = d.keeper.set_alarm(renamed.clone(), &d.now, &d.zone);
            assert_eq!(set, Ok(id), "{days:?}");
            let run = Alarm {
                name: "Run".to_owned(),
                ..was
            };
            assert_eq!(d.keeper.book().alarms, [run], "{days:?}");
            d.pass(10);
            assert_eq!(d.rings(), [Source::Alarm(id)], "{days:?} at 7:10");
            // Another time ends the snooze.
            d.answer(Answer::Snooze);
            let later = AlarmEdit {
                minute: 30,
                ..renamed
            };
            d.keeper.set_alarm(later, &d.now, &d.zone).expect("set");
            assert_eq!(d.keeper.book().alarms[0].snoozed, None, "{days:?}");
        }
    }

    // ------------------------------------------------ Undo

    #[test]
    fn what_was_deleted_comes_back_as_it_was() {
        let mut d = Desk::at(6, 59);
        let daily = d.alarm(7, 0, Days::EVERY);
        let once = d.alarm(8, 0, Days::ONCE);
        let rice = d.timer(30);
        // Snoozed until 7:10.
        d.pass(1);
        d.answer(Answer::Snooze);
        for id in [daily, once] {
            let before = d.keeper.book().clone();
            d.keeper.delete_alarm(id, &d.now).expect("there");
            assert_eq!(d.keeper.book().alarms.len(), 1);
            assert_eq!(d.keeper.put_back(id, &d.now), Ok(()));
            assert_eq!(*d.keeper.book(), before, "in its place too");
            assert_eq!(
                d.keeper.put_back(id, &d.now),
                Err(Refusal::NotThere),
                "once only"
            );
        }
        // A timer goes on as if it had never been stopped.
        let before = d.keeper.book().clone();
        d.keeper.stop_timer(rice, &d.now).expect("there");
        d.pass(5);
        assert_eq!(d.keeper.put_back(rice, &d.now), Ok(()));
        assert_eq!(d.keeper.book().timers, before.timers);
        d.pass(5);
        assert_eq!(d.rings(), [Source::Alarm(daily)], "the snooze is over");
        assert!(d.keeper.book().is_sound());
    }

    #[test]
    fn only_the_last_one_comes_back_and_only_for_a_while() {
        let mut d = Desk::at(12, 0);
        let (tea, rice) = (d.alarm(7, 0, Days::EVERY), d.timer(60));
        d.keeper.delete_alarm(tea, &d.now).expect("there");
        d.keeper.stop_timer(rice, &d.now).expect("there");
        assert_eq!(d.keeper.put_back(tea, &d.now), Err(Refusal::NotThere));
        assert_eq!(d.keeper.put_back(999, &d.now), Err(Refusal::NotThere));
        d.pass(11);
        assert_eq!(d.keeper.put_back(rice, &d.now), Err(Refusal::NotThere));
        assert!(d.keeper.book().timers.is_empty());
    }

    #[test]
    fn one_whose_time_came_meanwhile_rings() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::ONCE);
        d.keeper.delete_alarm(id, &d.now).expect("there");
        assert!(!d.pass(10), "a deleted alarm is silent");
        assert_eq!(d.keeper.put_back(id, &d.now), Ok(()));
        assert!(d.look());
        assert_eq!(d.rings(), [Source::Alarm(id)]);
        assert!(d.missed().is_empty());
    }

    #[test]
    fn what_rang_when_it_was_deleted_doesnt_ring_again() {
        let mut d = Desk::at(6, 59);
        let (daily, once) = (d.alarm(7, 0, Days::EVERY), d.alarm(7, 0, Days::ONCE));
        let rice = d.timer(1);
        d.pass(1);
        assert_eq!(d.rings().len(), 3);
        for id in [daily, once] {
            d.keeper.delete_alarm(id, &d.now).expect("there");
            assert_eq!(d.keeper.put_back(id, &d.now), Ok(()));
        }
        assert!(d.is_on(daily));
        assert!(!d.is_on(once), "it rang, so it is off");
        // Stopping a timer that rings is its answer, not a mistake.
        d.keeper.stop_timer(rice, &d.now).expect("there");
        assert_eq!(d.keeper.put_back(rice, &d.now), Err(Refusal::NotThere));
        d.pass(1);
        assert!(d.rings().is_empty() && d.missed().is_empty());
    }

    #[test]
    fn it_comes_back_only_while_there_is_room() {
        let mut d = Desk::at(12, 0);
        let ids: Vec<u32> = (0..MAX_ALARMS)
            .map(|_| d.alarm(7, 0, Days::EVERY))
            .collect();
        d.keeper.delete_alarm(ids[0], &d.now).expect("there");
        let new = d.alarm(8, 0, Days::EVERY);
        assert_eq!(
            d.keeper.put_back(ids[0], &d.now),
            Err(Refusal::TooManyAlarms)
        );
        let timers: Vec<u32> = (0..MAX_TIMERS).map(|_| d.timer(60)).collect();
        d.keeper.stop_timer(timers[0], &d.now).expect("there");
        d.timer(60);
        assert_eq!(
            d.keeper.put_back(timers[0], &d.now),
            Err(Refusal::TooManyTimers)
        );
        assert!(d.keeper.book().alarms.iter().any(|a| a.id == new));
        assert!(d.keeper.book().is_sound());
    }

    // ------------------------------------------------ a clock that is wrong

    #[test]
    fn a_jump_of_two_days_is_silent_for_repeating_alarms() {
        let mut d = Desk::at(12, 0);
        let id = d.alarm(7, 0, Days::EVERY);
        d.look();
        d.set_clock(at(19, 7, 3));
        assert!(
            d.rings().is_empty(),
            "not even one that looks 3 minutes late"
        );
        assert!(d.missed().is_empty());
        d.pass(24 * 60 - 3);
        assert_eq!(d.rings(), [Source::Alarm(id)], "and it goes on from there");
    }

    #[test]
    fn the_same_jump_reports_a_one_time_alarm() {
        let mut d = Desk::at(12, 0);
        let id = d.alarm(7, 0, Days::ONCE);
        d.look();
        d.set_clock(at(20, 12, 0));
        assert_eq!(
            d.missed(),
            ["Your 7:00 alarm didn't ring. The computer was asleep or off."]
        );
        assert!(!d.is_on(id));
        // It was the new time that was wrong: the alarm is on again, and rings.
        d.set_clock(at(17, 12, 1));
        assert!(d.missed().is_empty() && d.is_on(id));
        d.pass(18 * 60 + 59);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    #[test]
    fn a_clock_hours_ahead_at_start_takes_its_miss_back() {
        // Off at night; started at 6:50 with a clock that says 10:50.
        let mut d = Desk::at(1, 0);
        let once = d.alarm(7, 0, Days::ONCE);
        let daily = d.alarm(7, 5, Days::EVERY);
        d.restart(at(17, 10, 50));
        assert_eq!(d.missed().len(), 2);
        assert!(!d.is_on(once));
        // A minute later the internet puts it right.
        d.pass(1);
        d.set_clock(at(17, 6, 51));
        assert!(d.missed().is_empty());
        assert!(d.is_on(once));
        d.pass(9);
        assert_eq!(d.rings(), [Source::Alarm(once)]);
        d.answer(Answer::Stop);
        d.pass(5);
        assert_eq!(d.rings(), [Source::Alarm(daily)]);
    }

    #[test]
    fn a_ring_at_the_wrong_time_stops_and_comes_at_the_right_one() {
        // Started at 3:05 with a clock that says 7:05.
        let mut d = Desk::at(1, 0);
        let id = d.alarm(7, 0, Days::ONCE);
        d.restart(at(17, 7, 5));
        assert_eq!(d.rings(), [Source::Alarm(id)]);
        d.set_clock(at(17, 3, 6));
        assert!(d.rings().is_empty() && d.missed().is_empty() && d.is_on(id));
        d.pass(3 * 60 + 54);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    #[test]
    fn stopping_it_at_the_wrong_time_doesnt_lose_the_right_one() {
        // Started at 1:35 with a clock that says 7:05, so it rings in the middle of the night.
        let mut d = Desk::at(1, 0);
        let id = d.alarm(7, 0, Days::ONCE);
        d.restart(at(17, 7, 5));
        d.answer(Answer::Stop);
        d.look();
        assert!(!d.is_on(id));
        d.set_clock(at(17, 1, 36));
        assert!(d.is_on(id), "7:00 is still to come");
        d.pass(5 * 60 + 24);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    /// 7:00 comes while the clock is an hour ahead, or three days.
    #[test]
    fn what_a_wrong_clock_called_too_late_rings_if_it_is_due_just_now() {
        for ahead in [TimeDelta::hours(1), TimeDelta::days(3)] {
            for days in [Days::EVERY, Days::ONCE] {
                for seconds_after in [-30, 0, 30, 9 * 60] {
                    let right = at(17, 7, 0) + TimeDelta::seconds(seconds_after);
                    let mut d = Desk::at(1, 0);
                    let id = d.alarm(7, 0, days);
                    d.restart(right - TimeDelta::minutes(1) + ahead);
                    d.pass(1);
                    d.set_clock(right);
                    d.pass_ms(30_000);
                    let case = format!("{ahead}, {days:?}, put right {seconds_after} s after");
                    assert_eq!(d.rings(), [Source::Alarm(id)], "{case}");
                    assert!(d.missed().is_empty(), "{case}");
                    // It has rung now, so a clock that goes back a little changes nothing.
                    d.answer(Answer::Stop);
                    d.pass(4);
                    d.set_clock(d.now.wall - TimeDelta::minutes(3));
                    assert!(d.rings().is_empty() && d.missed().is_empty(), "{case}");
                }
            }
        }
    }

    /// Three days ahead, it rings at its own time of the day, on the wrong day. What a person
    /// answered then stays answered once the clock is right.
    #[test]
    fn what_rang_by_a_wrong_clock_and_was_answered_stays_answered() {
        for answer in [Answer::Snooze, Answer::Stop] {
            let mut d = Desk::at(1, 0);
            let id = d.alarm(7, 0, Days::EVERY);
            d.restart(at(17, 6, 59) + TimeDelta::days(3));
            d.pass(1);
            assert_eq!(d.rings(), [Source::Alarm(id)]);
            d.answer(answer);
            d.set_clock(at(17, 7, 1));
            assert!(d.rings().is_empty() && d.missed().is_empty(), "{answer:?}");
            // Ten minutes after it was snoozed.
            d.pass(10);
            let snooze = [Source::Alarm(id)]
                .into_iter()
                .filter(|_| answer == Answer::Snooze);
            assert_eq!(d.rings(), snooze.collect::<Vec<_>>(), "{answer:?} at 7:11");
        }
    }

    #[test]
    fn so_do_a_timer_and_a_snooze() {
        for seconds_after in [-30, 0, 30, 9 * 60, 11 * 60] {
            let mut d = Desk::at(6, 59);
            let alarm = d.alarm(7, 0, Days::ONCE);
            let timer = d.timer(11);
            d.pass(1);
            d.answer(Answer::Snooze);
            // Both are due at 7:10.
            let right = at(17, 7, 10) + TimeDelta::seconds(seconds_after);
            d.restart(right + TimeDelta::minutes(59));
            assert_eq!(d.missed().len(), 2);
            d.pass(1);
            d.set_clock(right);
            d.pass_ms(30_000);
            if seconds_after < 600 {
                let both = [Source::Alarm(alarm), Source::Timer(timer)];
                assert_eq!(d.rings(), both, "{seconds_after} s after");
                assert!(d.missed().is_empty(), "{seconds_after} s after");
            } else {
                assert!(d.rings().is_empty());
                assert_eq!(d.missed().len(), 2, "eleven minutes is too late");
            }
        }
    }

    #[test]
    fn what_is_too_late_by_the_right_time_too_stays_missed() {
        for (ahead, minute) in [(TimeDelta::hours(1), 11), (TimeDelta::days(3), 21)] {
            let mut d = Desk::at(1, 0);
            d.alarm(7, 0, Days::EVERY);
            d.restart(at(17, 7, minute - 1) + ahead);
            assert_eq!(d.missed().len(), 1);
            d.pass(1);
            d.set_clock(at(17, 7, minute));
            assert!(d.rings().is_empty());
            assert_eq!(
                d.missed(),
                ["Your 7:00 alarm didn't ring. The computer was asleep or off."]
            );
            assert_eq!(d.keeper.book().missed[0].due, at(17, 7, 0), "today's");
        }
        // Once OK was pressed, it doesn't come back.
        let mut d = Desk::at(1, 0);
        d.alarm(7, 0, Days::EVERY);
        d.restart(at(17, 8, 10));
        let shown = [d.keeper.book().missed[0].id];
        assert!(d.keeper.dismiss(&shown));
        d.pass(1);
        d.set_clock(at(17, 7, 11));
        assert!(d.rings().is_empty() && d.missed().is_empty());
    }

    #[test]
    fn a_clock_that_is_put_right_in_two_steps_loses_nothing() {
        // Started at 6:58 with a clock that is an hour ahead, and first put back too far.
        for days in [Days::EVERY, Days::ONCE] {
            let mut d = Desk::at(1, 0);
            let id = d.alarm(7, 0, days);
            d.restart(at(17, 7, 58));
            let shown = [d.keeper.book().missed[0].id];
            assert!(d.keeper.dismiss(&shown), "someone pressed OK meanwhile");
            d.pass(1);
            d.set_clock(at(17, 5, 59));
            d.pass(2);
            d.set_clock(at(17, 7, 1));
            assert_eq!(d.rings(), [Source::Alarm(id)], "{days:?}");
            assert!(d.missed().is_empty());
        }
        // The same with one that is snoozed until 7:10.
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::EVERY);
        d.pass(1);
        d.answer(Answer::Snooze);
        d.restart(at(17, 8, 2));
        d.pass(1);
        d.set_clock(at(17, 6, 3));
        d.pass(1);
        d.set_clock(at(17, 7, 4));
        d.pass(5);
        assert!(d.rings().is_empty() && d.missed().is_empty());
        d.pass(1);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    #[test]
    fn a_one_time_alarm_comes_back_only_for_a_clock_that_was_wrong() {
        // A person switched it off, before its time or while it was snoozed.
        for snoozed in [false, true] {
            let mut d = Desk::at(6, 59);
            let id = d.alarm(7, 0, Days::ONCE);
            if snoozed {
                d.pass(1);
                d.answer(Answer::Snooze);
            }
            d.keeper
                .switch_alarm(id, false, &d.now, &d.zone)
                .expect("there");
            d.set_clock(at(17, 1, 0));
            assert!(!d.is_on(id), "snoozed: {snoozed}");
        }
        // Stopped in Berlin. Then the flight lands in London, where 7:00 is still to come.
        let mut d = Desk::at(5, 59);
        d.zone = Berlin;
        let id = d.alarm(7, 0, Days::ONCE);
        d.pass(1);
        d.answer(Answer::Stop);
        d.zone = London;
        d.look();
        assert!(!d.is_on(id));
        d.pass(60);
        assert!(d.rings().is_empty() && d.missed().is_empty());
    }

    #[test]
    fn a_clock_hours_ahead_at_start_loses_no_timer_and_no_snooze() {
        // Started again at 7:03 with a clock that is hours ahead, or so little that both seem to be
        // due just now. It is put right after a minute, or only when the timer has rung to its end.
        for wrong in [at(17, 11, 3), at(17, 7, 20)] {
            for minutes in [1, 3] {
                let mut d = Desk::at(6, 59);
                let alarm = d.alarm(7, 0, Days::ONCE);
                let timer = d.timer(20);
                d.pass(1);
                d.answer(Answer::Snooze);
                d.restart(wrong);
                assert_eq!(d.missed().len() + d.rings().len(), 2, "{wrong}");
                d.pass(minutes);
                d.set_clock(at(17, 7, 3 + minutes as u32));
                assert!(d.rings().is_empty() && d.missed().is_empty(), "{wrong}");
                assert!(d.is_on(alarm));
                d.pass(7 - minutes);
                assert_eq!(d.rings(), [Source::Alarm(alarm)], "snoozed until 7:10");
                d.answer(Answer::Stop);
                d.pass(9);
                assert_eq!(d.rings(), [Source::Timer(timer)], "it ends at 7:19");
            }
        }
    }

    #[test]
    fn ok_on_a_wrong_miss_doesnt_lose_the_timer() {
        let mut d = Desk::at(7, 0);
        let timer = d.timer(20);
        d.restart(at(17, 11, 3));
        let shown = [d.keeper.book().missed[0].id];
        assert!(d.keeper.dismiss(&shown));
        d.set_clock(at(17, 7, 4));
        assert!(d.missed().is_empty());
        d.pass(16);
        assert_eq!(d.rings(), [Source::Timer(timer)]);
    }

    #[test]
    fn a_timer_comes_back_only_while_there_is_room() {
        let mut d = Desk::at(7, 0);
        d.timer(20);
        d.restart(at(17, 11, 3));
        for _ in 0..MAX_TIMERS {
            d.timer(60);
        }
        d.set_clock(at(17, 7, 4));
        assert_eq!(d.missed(), ["Your 20 minute timer ended at 7:20."]);
        assert_eq!(d.keeper.book().timers.len(), MAX_TIMERS);
        assert!(d.keeper.book().is_sound());
    }

    #[test]
    fn a_clock_that_is_put_back_twice_remembers_the_first_time() {
        for answered in [true, false] {
            let mut d = Desk::at(6, 59);
            let id = d.alarm(7, 0, Days::EVERY);
            d.pass(1);
            if answered {
                d.answer(Answer::Stop);
            } else {
                d.pass(10);
            }
            let said = d.missed();
            assert_eq!(said.is_empty(), answered);
            d.set_clock(at(17, 5, 0));
            d.set_clock(at(17, 3, 0));
            assert!(d.missed().is_empty());
            d.set_clock(at(17, 7, 30));
            assert!(d.rings().is_empty(), "answered: {answered}");
            assert_eq!(d.missed(), said);
            d.pass(23 * 60 + 30);
            assert_eq!(d.rings(), [Source::Alarm(id)]);
        }
    }

    #[test]
    fn a_clock_hours_behind_at_start_doesnt_ring_or_miss_what_was_stopped() {
        // Stopped at 7:00. Started again at 7:04 or 12:04 with a clock five hours behind, or years,
        // which the internet puts right a minute later.
        let years = Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
        for (hour, wrong) in [(7, at(17, 2, 4)), (12, at(17, 7, 4)), (12, years)] {
            let mut d = Desk::at(6, 59);
            let daily = d.alarm(7, 0, Days::EVERY);
            let once = d.alarm(7, 0, Days::ONCE);
            d.pass(1);
            d.answer(Answer::Stop);
            d.answer(Answer::Stop);
            d.restart(wrong);
            d.pass(1);
            d.set_clock(at(17, hour, 5));
            assert!(d.rings().is_empty(), "{wrong}");
            assert!(d.missed().is_empty(), "{wrong}");
            assert!(!d.is_on(once), "{wrong}");
            d.pass(u64::from(24 + 7 - hour) * 60 - 5);
            assert_eq!(d.rings(), [Source::Alarm(daily)], "the next day it rings");
        }
    }

    #[test]
    fn a_miss_stays_as_it_was_through_a_clock_that_starts_behind() {
        let mut d = Desk::at(6, 50);
        d.alarm(7, 0, Days::EVERY);
        for _ in 0..MAX_MISSED {
            d.timer(1);
        }
        for minutes in [1, 2, 7, 10] {
            d.pass(minutes);
        }
        assert_eq!(d.missed().len(), MAX_MISSED);
        assert_eq!(d.missed()[MAX_MISSED - 1], "You missed the 7:00 alarm.");
        d.restart(at(17, 3, 0));
        assert_eq!(d.missed().len(), MAX_MISSED - 1, "7:00 is still to come");
        d.timer(1);
        d.pass(1);
        d.pass(2);
        assert_eq!(d.missed().len(), MAX_MISSED);
        d.set_clock(at(17, 8, 0));
        assert_eq!(d.missed().len(), MAX_MISSED);
        assert_eq!(d.missed()[MAX_MISSED - 1], "You missed the 7:00 alarm.");
        assert!(d.keeper.book().is_sound());
    }

    #[test]
    fn a_clock_hours_behind_at_start_still_rings_and_misses_the_rest() {
        let started = |wrong, right| {
            let mut d = Desk::at(1, 0);
            d.alarm(7, 0, Days::EVERY);
            d.restart(wrong);
            d.pass(1);
            d.set_clock(right);
            d
        };
        let late = started(at(17, 2, 2), at(17, 7, 3));
        assert_eq!(late.rings().len(), 1, "three minutes late");
        let off = started(at(17, 3, 0), at(17, 8, 1));
        assert_eq!(
            off.missed(),
            ["Your 7:00 alarm didn't ring. The computer was asleep or off."]
        );
    }

    #[test]
    fn a_clock_or_a_time_zone_that_skips_an_alarm_is_said() {
        let moved = ["Your 7:00 alarm didn't ring. The clock was moved past it."];
        let on_since_five = || {
            let mut d = Desk::at(5, 0);
            d.alarm(7, 0, Days::EVERY);
            d.pass(90);
            d
        };
        let mut d = on_since_five();
        d.zone = Berlin;
        d.look();
        assert_eq!(d.missed(), moved, "6:30 in London is 7:30 in Berlin");
        let mut d = on_since_five();
        d.set_clock(at(17, 8, 0));
        assert_eq!(d.missed(), moved);
    }

    #[test]
    fn a_clock_put_back_five_seconds_after_stop_doesnt_ring_twice() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::EVERY);
        d.pass_ms(MIN + 2_000);
        d.answer(Answer::Stop);
        d.set_clock(at(17, 7, 0) - TimeDelta::seconds(3));
        assert!(!d.pass_ms(5_000));
        assert!(d.rings().is_empty());
        d.set_clock(at(18, 7, 0));
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    #[test]
    fn a_clock_put_back_an_hour_rings_again() {
        let mut d = Desk::at(6, 59);
        let id = d.alarm(7, 0, Days::EVERY);
        d.pass(1);
        d.answer(Answer::Stop);
        d.set_clock(at(17, 6, 5));
        assert!(d.rings().is_empty());
        d.pass(55);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    #[test]
    fn an_empty_clock_battery_starts_in_the_past() {
        let mut d = Desk::at(12, 0);
        let id = d.alarm(7, 0, Days::EVERY);
        let long_ago = Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
        d.restart(long_ago);
        assert!(d.rings().is_empty() && d.missed().is_empty());
        d.pass(1);
        d.set_clock(at(19, 6, 50));
        assert!(d.rings().is_empty() && d.missed().is_empty());
        d.pass(10);
        assert_eq!(d.rings(), [Source::Alarm(id)]);
    }

    #[test]
    fn a_timer_is_never_moved_by_the_clock() {
        let mut d = Desk::at(12, 0);
        let id = d.timer(10);
        d.pass(5);
        d.set_clock(at(17, 18, 0));
        assert!(
            d.rings().is_empty(),
            "six hours on the wall are no time at all"
        );
        d.set_clock(at(16, 1, 0));
        assert!(d.rings().is_empty());
        d.pass(5);
        assert_eq!(d.rings(), [Source::Timer(id)]);
        d.pass(2);
        assert_eq!(d.missed(), ["Your 10 minute timer ended at 1:05."]);
        // The miss is real whatever the clock says next.
        d.set_clock(at(15, 1, 0));
        assert_eq!(d.missed().len(), 1);
    }

    #[test]
    fn what_began_by_a_wrong_clock_is_right_after_the_next_start() {
        // It is twelve, and the clock is an hour ahead or behind.
        for wrong in [at(17, 13, 0), at(17, 11, 0)] {
            let mut d = Desk::at(12, 0);
            d.now.wall = wrong;
            let alarm = d.alarm(wrong.hour() as u8, 1, Days::ONCE);
            let timer = d.timer(30);
            d.pass(1);
            d.answer(Answer::Snooze);
            d.pass(1);
            d.set_clock(at(17, 12, 2));
            d.restart(at(17, 12, 5));
            assert!(d.rings().is_empty() && d.missed().is_empty(), "{wrong}");
            d.pass(6);
            assert_eq!(d.rings(), [Source::Alarm(alarm)], "snoozed until 12:11");
            d.answer(Answer::Stop);
            d.pass(18);
            assert!(d.rings().is_empty() && d.missed().is_empty(), "{wrong}");
            d.pass(1);
            assert_eq!(d.rings(), [Source::Timer(timer)], "it ends at 12:30");
        }
    }

    // ------------------------------------------------ timers

    #[test]
    fn a_paused_timer_keeps_what_is_left() {
        let mut d = Desk::at(12, 0);
        let id = d.timer(10);
        d.pass(4);
        d.keeper.pause_timer(id, &d.now).expect("there");
        d.keeper.pause_timer(id, &d.now).expect("twice is fine");
        assert_eq!(d.keeper.book().timers[0].left_ms, 6 * MIN);
        d.restart(at(17, 15, 0));
        assert!(d.rings().is_empty() && d.missed().is_empty());
        d.keeper.resume_timer(id, &d.now).expect("there");
        d.pass(5);
        assert!(d.rings().is_empty());
        d.pass(1);
        assert_eq!(d.rings(), [Source::Timer(id)]);
        assert_eq!(d.keeper.pause_timer(id, &d.now), Err(Refusal::NotNow));
        d.keeper.stop_timer(id, &d.now).expect("there");
        assert!(d.rings().is_empty());
        assert_eq!(d.keeper.stop_timer(id, &d.now), Err(Refusal::NotThere));
    }

    #[test]
    fn a_timer_that_ended_while_the_computer_was_off() {
        let mut d = Desk::at(12, 0);
        let id = d.timer(10);
        d.restart(at(17, 12, 19));
        assert_eq!(d.rings(), [Source::Timer(id)], "nine minutes late");
        let mut d = Desk::at(15, 10);
        d.timer(10);
        d.restart(at(17, 16, 0));
        assert!(d.rings().is_empty());
        assert_eq!(d.missed(), ["Your 10 minute timer ended at 15:20."]);
        assert!(d.keeper.book().timers.is_empty());
    }

    // ------------------------------------------------ limits

    #[test]
    fn limits_are_kept() {
        let mut d = Desk::at(12, 0);
        let edit = |hour, minute, days, name: &str| AlarmEdit {
            id: None,
            hour,
            minute,
            days,
            date: None,
            name: name.to_owned(),
            on: true,
        };
        // A day that nobody's clock will ever show, and the alarm on or off.
        let far = |on| AlarmEdit {
            date: Some(NaiveDate::MAX),
            on,
            ..edit(23, 59, Days::ONCE, "")
        };
        for bad in [
            edit(24, 0, Days::EVERY, ""),
            edit(7, 60, Days::EVERY, ""),
            edit(7, 0, Days(0x80), ""),
            far(true),
            far(false),
        ] {
            assert_eq!(
                d.keeper.set_alarm(bad, &d.now, &d.zone),
                Err(Refusal::NotATime)
            );
        }
        // Sixty letters in any script, sixty-one not.
        let long = "ழ".repeat(60);
        assert!(
            d.keeper
                .set_alarm(edit(7, 0, Days::EVERY, &long), &d.now, &d.zone)
                .is_ok()
        );
        assert_eq!(
            d.keeper.set_alarm(
                edit(7, 0, Days::EVERY, &format!("{long}a")),
                &d.now,
                &d.zone
            ),
            Err(Refusal::LongName)
        );
        for _ in 1..MAX_ALARMS {
            d.alarm(7, 0, Days::EVERY);
        }
        assert_eq!(
            d.keeper
                .set_alarm(edit(7, 0, Days::EVERY, ""), &d.now, &d.zone),
            Err(Refusal::TooManyAlarms)
        );
        assert_eq!(d.keeper.start_timer(0, "", &d.now), Err(Refusal::NotATime));
        assert_eq!(
            d.keeper.start_timer(MAX_TIMER_S + 1, "", &d.now),
            Err(Refusal::TooLong)
        );
        for _ in 0..MAX_TIMERS {
            d.timer(1440);
        }
        assert_eq!(
            d.keeper.start_timer(60, "", &d.now),
            Err(Refusal::TooManyTimers)
        );
        assert!(d.keeper.book().is_sound());
    }

    #[test]
    fn a_name_is_one_line() {
        let mut d = Desk::at(12, 0);
        let id = d
            .keeper
            .start_timer(60, "  tea\nfor\ttwo ", &d.now)
            .expect("a timer");
        let timers = &d.keeper.book().timers;
        assert_eq!(timers[0].id, id);
        assert_eq!(timers[0].name, "tea for two");
    }

    #[test]
    fn a_one_time_alarm_gets_its_day() {
        let mut d = Desk::at(12, 0);
        let day = |d: &Desk, id: u32| {
            let alarms = &d.keeper.book().alarms;
            alarms.iter().find(|a| a.id == id).expect("there").date
        };
        let date = |n| NaiveDate::from_ymd_opt(2026, 12, n);
        let later_today = d.alarm(12, 1, Days::ONCE);
        assert_eq!(day(&d, later_today), date(17));
        let this_minute = d.alarm(12, 0, Days::ONCE);
        assert_eq!(day(&d, this_minute), date(18));
        // A day that was asked for stays through off and on, until it has passed.
        let edit = AlarmEdit {
            id: None,
            hour: 8,
            minute: 30,
            days: Days::ONCE,
            date: date(19),
            name: String::new(),
            on: true,
        };
        let saturday = d
            .keeper
            .set_alarm(edit.clone(), &d.now, &d.zone)
            .expect("an alarm");
        for on in [false, true] {
            d.keeper
                .switch_alarm(saturday, on, &d.now, &d.zone)
                .expect("there");
        }
        assert_eq!(day(&d, saturday), date(19));
        d.keeper
            .switch_alarm(saturday, false, &d.now, &d.zone)
            .expect("there");
        d.restart(at(21, 9, 0));
        d.keeper
            .switch_alarm(saturday, true, &d.now, &d.zone)
            .expect("there");
        assert_eq!(day(&d, saturday), date(22));
        assert_eq!(
            d.keeper.set_alarm(edit, &d.now, &d.zone),
            Err(Refusal::Past)
        );
    }

    // ------------------------------------------------ waiting and staying awake

    #[test]
    fn waits_until_the_next_thing_and_never_over_a_minute() {
        let mut d = Desk::at(6, 0);
        let wait = |d: &Desk| d.keeper.wait_ms(&d.now, &d.zone);
        assert_eq!(wait(&d), MIN, "nothing on: once a minute");
        d.alarm(7, 0, Days::EVERY);
        assert_eq!(wait(&d), MIN);
        d.pass_ms(59 * MIN + 20_000);
        assert_eq!(wait(&d), 40_001);
        d.pass_ms(40_000);
        assert_eq!(d.rings().len(), 1);
        d.pass_ms(10 * MIN - 5_000);
        assert_eq!(wait(&d), 5_001, "until the ringing ends");
    }

    #[test]
    fn when_the_computer_stays_awake() {
        let mut d = Desk::at(12, 0);
        let awake = |d: &Desk, battery| d.keeper.keep_awake(battery, &d.now, &d.zone);
        assert!(!awake(&d, false) && !awake(&d, true), "nothing is on");
        // Monday's alarm, set on Thursday.
        let id = d.alarm(7, 0, Days(1));
        assert!(awake(&d, false), "plugged in, however far away");
        assert!(!awake(&d, true));
        d.keeper
            .switch_alarm(id, false, &d.now, &d.zone)
            .expect("there");
        assert!(!awake(&d, false), "it is off");
        let timer = d.timer(61);
        assert!(awake(&d, false) && !awake(&d, true));
        d.pass(1);
        assert!(awake(&d, true), "within the hour");
        d.keeper.pause_timer(timer, &d.now).expect("there");
        assert!(!awake(&d, false), "a paused timer waits for a person");
        d.keeper.resume_timer(timer, &d.now).expect("there");
        d.pass(60);
        assert_eq!(d.rings().len(), 1);
        assert!(awake(&d, true) && awake(&d, false), "while it rings");
    }

    #[test]
    fn the_sentence_says_whether_it_can_ring() {
        let mut d = Desk::at(21, 48);
        let says = |d: &Desk, m: Machine| d.keeper.sentence(m, &d.now, &d.zone);
        let plain = Machine::default();
        let lid = Machine {
            lid_sleeps: true,
            ..plain
        };
        let battery = Machine {
            battery_sleeps: true,
            lid_sleeps: true,
            h12: false,
        };
        assert_eq!(says(&d, battery).text, "No alarm is on.");
        d.alarm(7, 0, Days::EVERY);
        assert_eq!(says(&d, plain).text, "Next alarm in 9 hours 12 minutes.");
        assert_eq!(
            says(&d, lid).text,
            "Next alarm in 9 hours 12 minutes. Keep the lid open."
        );
        assert!(!says(&d, lid).warn);
        assert_eq!(
            says(&d, battery),
            Sentence {
                text: "Plug this computer in, or it may be asleep at 7:00.".to_owned(),
                warn: true
            }
        );
        let h12 = Machine {
            h12: true,
            ..battery
        };
        assert_eq!(
            says(&d, h12).text,
            "Plug this computer in, or it may be asleep at 7:00 AM."
        );
        // Within the hour the computer stays awake, on battery too.
        d.pass(8 * 60 + 12);
        assert_eq!(
            says(&d, battery).text,
            "Next alarm in 1 hour. Keep the lid open."
        );
    }

    #[test]
    fn the_sentence_also_warns_for_a_long_timer() {
        let mut d = Desk::at(12, 0);
        d.timer(120);
        let battery = Machine {
            battery_sleeps: true,
            ..Machine::default()
        };
        let s = d.keeper.sentence(battery, &d.now, &d.zone);
        assert_eq!(
            s.text,
            "Plug this computer in, or it may be asleep at 14:00."
        );
        assert!(s.warn);
        // Something sooner doesn't hide it.
        d.alarm(12, 30, Days::ONCE);
        assert!(d.keeper.sentence(battery, &d.now, &d.zone).warn);
        let plugged = d.keeper.sentence(Machine::default(), &d.now, &d.zone);
        assert_eq!(plugged.text, "Next alarm in 30 minutes.");
    }

    #[test]
    fn a_snoozed_alarm_is_the_next_one() {
        let mut d = Desk::at(6, 59);
        d.alarm(7, 0, Days::EVERY);
        d.pass(1);
        d.answer(Answer::Snooze);
        let s = d.keeper.sentence(Machine::default(), &d.now, &d.zone);
        assert_eq!(s.text, "Next alarm in 10 minutes.");
    }

    // ------------------------------------------------ the file

    #[test]
    fn a_book_that_was_tampered_with_isnt_sound() {
        let mut d = Desk::at(12, 0);
        d.alarm(7, 0, Days::EVERY);
        d.timer(5);
        let good = d.keeper.book().clone();
        assert!(good.is_sound());
        let spoil = |f: fn(&mut Book)| {
            let mut b = good.clone();
            f(&mut b);
            b.is_sound()
        };
        assert!(!spoil(|b| b.version = 2));
        assert!(!spoil(|b| b.alarms[0].hour = 24));
        assert!(!spoil(|b| b.alarms[0].days = Days(255)));
        assert!(!spoil(|b| b.alarms[0].name = "a".repeat(61)));
        assert!(!spoil(|b| b.timers[0].length_s = 0));
        assert!(!spoil(|b| b.timers[0].id = b.alarms[0].id));
        assert!(!spoil(|b| b.next_id = 1));
        assert!(!spoil(|b| b.next_id = u32::MAX), "the next would be 0");
        assert!(!spoil(|b| b.alarms = vec![b.alarms[0].clone(); 101]));
    }

    /// Reckoning with one of these would end the ringer, and every one that starts after it.
    #[test]
    fn nor_is_one_with_a_time_at_the_end_of_all_days() {
        let mut d = Desk::at(12, 0);
        d.alarm(7, 0, Days::EVERY);
        d.timer(5);
        let mut good = d.keeper.book().clone();
        good.note_lost(d.now.wall);
        let soon = Moment::after(&d.now, SNOOZE_MS);
        let never = DateTime::<Utc>::MAX_UTC;
        let spoil = |f: &dyn Fn(&mut Book)| {
            let mut b = good.clone();
            f(&mut b);
            b.is_sound()
        };
        assert!(
            spoil(&|b| b.alarms[0].snoozed = Some(soon)),
            "as good as before"
        );
        for (at, up_ms) in [(never, soon.up_ms), (soon.at, u64::MAX)] {
            let far = Some(Moment { at, up_ms, ..soon });
            assert!(!spoil(&|b| b.alarms[0].snoozed = far));
            assert!(!spoil(&|b| b.timers[0].ends = far));
        }
        assert!(!spoil(&|b| b.alarms[0].date = Some(NaiveDate::MAX)));
        assert!(!spoil(&|b| b.alarms[0].after = never));
        assert!(!spoil(&|b| b.timers[0].left_ms = u64::MAX));
        assert!(!spoil(&|b| b.missed[0].due = never));
    }

    #[test]
    fn the_quiet_card_doesnt_grow_without_end() {
        let mut d = Desk::at(12, 0);
        for _ in 0..30 {
            d.timer(1);
            d.pass(1);
            d.pass(2);
        }
        assert_eq!(d.missed().len(), MAX_MISSED);
        assert!(d.keeper.book().is_sound());
    }

    #[test]
    fn every_refusal_has_its_words() {
        for r in [
            Refusal::TooManyAlarms,
            Refusal::TooManyTimers,
            Refusal::NotThere,
            Refusal::NotATime,
            Refusal::Past,
            Refusal::TooLong,
            Refusal::LongName,
            Refusal::NotNow,
        ] {
            assert!(r.words().ends_with('.'));
        }
        assert!(
            Refusal::TooManyAlarms
                .words()
                .contains(&MAX_ALARMS.to_string())
        );
        assert!(
            Refusal::TooManyTimers
                .words()
                .contains(&MAX_TIMERS.to_string())
        );
        assert!(Refusal::LongName.words().contains(&MAX_NAME.to_string()));
    }
}
