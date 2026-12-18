//! Alarms and timers: the rules. No disk, no clock and no window here: the time, the time zone
//! and how long the computer has been on are passed in ([`Now`]), so tests use a pretend time.
//!
//! - this file: what an alarm and a timer are, and when an alarm is due;
//! - [`keeper`]: what happens when someone looks at the clock, and every change a person can make;
//! - [`phrases`]: what a typed sentence asks for;
//! - [`words`]: the sentences that Clock says.
//!
//! `pikko-ringer` is the only program that keeps them. Clock's window has two things of its own:
//!
//! - [`stopwatch`];
//! - [`cities`] and [`world`]: the world clock;
//! - [`kept`]: what it keeps of both.

pub mod cities;
pub mod keeper;
pub mod kept;
pub mod phrases;
pub mod stopwatch;
pub mod words;
pub mod world;

use chrono::{
    DateTime, Datelike, Days as Later, LocalResult, NaiveDate, NaiveDateTime, TimeDelta, TimeZone,
    Utc,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// An alarm that is at most this late still rings; later it is a miss.
pub const LATE_MS: u64 = 10 * 60_000;
/// How long an alarm rings when nobody answers.
pub const ALARM_RINGS_MS: u64 = 10 * 60_000;
/// How long a timer rings when nobody answers.
pub const TIMER_RINGS_MS: u64 = 2 * 60_000;
pub const SNOOZE_MS: u64 = 10 * 60_000;
pub const ADD_MS: u64 = 60_000;
/// On battery the computer stays awake only for what is due within this time.
pub const BATTERY_AHEAD_MS: u64 = 60 * 60_000;
pub const MAX_ALARMS: usize = 100;
pub const MAX_TIMERS: usize = 20;
/// In characters.
pub const MAX_NAME: usize = 60;
pub const MAX_TIMER_S: u32 = 24 * 60 * 60;

/// The longest gap in a day's clock that is crossed to find the minute after it. Summer time
/// takes an hour (half an hour in places); a whole day that a country skipped isn't crossed.
const MAX_GAP_MINUTES: i64 = 180;
/// No computer is on for longer than this, and nothing is to wait for longer.
const CENTURY_MS: u64 = 100 * 365 * 24 * 60 * 60_000;

/// The days of the week an alarm rings on: bit 0 is Monday, bit 6 is Sunday. None of them means
/// it rings once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Days(pub u8);

impl Days {
    pub const ONCE: Days = Days(0);
    pub const EVERY: Days = Days(0b111_1111);
    pub const WEEKDAYS: Days = Days(0b001_1111);
    pub const WEEKENDS: Days = Days(0b110_0000);

    pub fn is_once(self) -> bool {
        self.0 == 0
    }

    /// `day`: 0 is Monday.
    pub fn has(self, day: u32) -> bool {
        day < 7 && self.0 & (1 << day) != 0
    }

    pub fn is_valid(self) -> bool {
        self.0 <= Days::EVERY.0
    }
}

/// What time it is: the clock on the wall, which a person or the internet can set, and how long
/// this computer has been on (sleep included), which nobody can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub wall: DateTime<Utc>,
    /// Which start of the computer `up_ms` counts from.
    pub boot: Uuid,
    pub up_ms: u64,
}

/// A moment a person asked for as "in ten minutes". It counts real time: setting the clock
/// doesn't move it. After a restart only the wall is left to go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moment {
    pub at: DateTime<Utc>,
    pub boot: Uuid,
    pub up_ms: u64,
}

impl Moment {
    pub fn after(now: &Now, ms: u64) -> Moment {
        Moment {
            at: now.wall + delta(ms),
            boot: now.boot,
            up_ms: now.up_ms.saturating_add(ms),
        }
    }

    /// How long until it comes; less than nothing once it has passed.
    pub fn left_ms(&self, now: &Now) -> i64 {
        if self.boot == now.boot {
            i64::try_from(self.up_ms).unwrap_or(i64::MAX)
                - i64::try_from(now.up_ms).unwrap_or(i64::MAX)
        } else {
            (self.at - now.wall).num_milliseconds()
        }
    }

    /// When it comes, by the clock on the wall as it is set now.
    pub fn on_the_wall(&self, now: &Now) -> DateTime<Utc> {
        now.wall + TimeDelta::milliseconds(self.left_ms(now))
    }

    /// Whether it can be reckoned with, as [`is_near`] says of a day.
    fn is_near(&self) -> bool {
        is_near(self.at.date_naive()) && self.up_ms <= CENTURY_MS
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alarm {
    pub id: u32,
    pub hour: u8,
    pub minute: u8,
    pub days: Days,
    /// The day a one-time alarm is for.
    pub date: Option<NaiveDate>,
    pub name: String,
    pub on: bool,
    /// A one-time alarm that switched itself off, because it was stopped or missed. One that a
    /// person switched off isn't.
    pub done: bool,
    /// Only what comes after this counts: when it was set, or the last time it was dealt with.
    pub after: DateTime<Utc>,
    /// Until when it is snoozed. It stays while it rings again, until that is answered.
    pub snoozed: Option<Moment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub id: u32,
    pub name: String,
    pub length_s: u32,
    /// When it ends; `None` while it is paused.
    pub ends: Option<Moment>,
    /// What was left when it was paused.
    pub left_ms: u64,
}

/// Whether a day can be reckoned with. No computer's clock gets as far as the year 9999, and long
/// after it comes the last day that `chrono` knows.
fn is_near(day: NaiveDate) -> bool {
    (0..=9999).contains(&day.year())
}

pub(crate) fn delta(ms: u64) -> TimeDelta {
    TimeDelta::milliseconds(i64::try_from(ms).unwrap_or(i64::MAX / 2))
}

/// When the clock on the wall shows `hour:minute` on `date`. When summer time makes that minute
/// come twice it is the first one; when it skips the minute it is the first one after the gap. A
/// day that a country skipped altogether has no such moment.
pub fn instant<Z: TimeZone>(
    date: NaiveDate,
    hour: u8,
    minute: u8,
    zone: &Z,
) -> Option<DateTime<Utc>> {
    let wanted = date.and_hms_opt(u32::from(hour), u32::from(minute), 0)?;
    (0..=MAX_GAP_MINUTES).find_map(|crossed| {
        first_showing(
            wanted.checked_add_signed(TimeDelta::minutes(crossed))?,
            zone,
        )
    })
}

/// The first moment the clock on the wall shows `shown`.
fn first_showing<Z: TimeZone>(shown: NaiveDateTime, zone: &Z) -> Option<DateTime<Utc>> {
    match zone.from_local_datetime(&shown) {
        LocalResult::Single(t) => Some(t.to_utc()),
        // The computer's own zone (`chrono::Local`) gives the two in the other order, and gives two
        // for the minute after the repeated hour as well, so neither is taken at its word.
        LocalResult::Ambiguous(a, b) => [a, b]
            .into_iter()
            .map(|t| t.to_utc())
            .filter(|t| t.with_timezone(zone).naive_local() == shown)
            .min(),
        LocalResult::None => None,
    }
}

impl Alarm {
    /// When it rings by its days or its date, without a snooze, on `date`.
    fn on_date<Z: TimeZone>(&self, date: NaiveDate, zone: &Z) -> Option<DateTime<Utc>> {
        let counts = if self.days.is_once() {
            self.date == Some(date)
        } else {
            self.days.has(date.weekday().num_days_from_monday())
        };
        if counts {
            instant(date, self.hour, self.minute, zone)
        } else {
            None
        }
    }

    /// When a one-time alarm rings, whether it is on or not.
    fn once_at<Z: TimeZone>(&self, zone: &Z) -> Option<DateTime<Utc>> {
        self.on_date(self.date.filter(|_| self.days.is_once())?, zone)
    }

    /// The first time it is due after `now` (a snooze isn't counted). `None` when it is off.
    pub fn next<Z: TimeZone>(&self, now: DateTime<Utc>, zone: &Z) -> Option<DateTime<Utc>> {
        if !self.on {
            return None;
        }
        let after = now.max(self.after);
        if self.days.is_once() {
            return self.once_at(zone).filter(|t| *t > after);
        }
        // A day either side of the week: a zone change or a skipped day moves the edges.
        let today = after.with_timezone(zone).date_naive();
        let start = today.checked_sub_days(Later::new(1))?;
        start
            .iter_days()
            .take(16)
            .filter_map(|d| self.on_date(d, zone))
            .find(|t| *t > after)
    }

    /// The last time it was due, after [`Alarm::after`] and up to `now`. `None` when it is off.
    pub fn latest<Z: TimeZone>(&self, now: DateTime<Utc>, zone: &Z) -> Option<DateTime<Utc>> {
        if !self.on || now <= self.after {
            return None;
        }
        let due = |t: &DateTime<Utc>| *t > self.after && *t <= now;
        if self.days.is_once() {
            return self.once_at(zone).filter(due);
        }
        let today = now.with_timezone(zone).date_naive();
        let start = today.checked_add_days(Later::new(1))?;
        (0..16)
            .filter_map(|back| start.checked_sub_days(Later::new(back)))
            .filter_map(|d| self.on_date(d, zone))
            .find(due)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Africa::Casablanca;
    use chrono_tz::America::New_York;
    use chrono_tz::Asia::Kolkata;
    use chrono_tz::Europe::London;
    use chrono_tz::Pacific::Apia;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("a date")
    }

    fn utc(y: i32, m: u32, day: u32, h: u32, min: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, day, h, min, 0).unwrap()
    }

    fn alarm(hour: u8, minute: u8, days: Days, after: DateTime<Utc>) -> Alarm {
        Alarm {
            id: 1,
            hour,
            minute,
            days,
            date: None,
            name: String::new(),
            on: true,
            done: false,
            after,
            snoozed: None,
        }
    }

    #[test]
    fn a_minute_that_summer_time_skips_is_the_first_one_after() {
        // 29 March 2026: 01:00 to 02:00 isn't there in London. 02:00 is 01:00 UTC.
        for minute in [0, 1, 30, 59] {
            assert_eq!(
                instant(d(2026, 3, 29), 1, minute, &London),
                Some(utc(2026, 3, 29, 1, 0)),
                "01:{minute:02}"
            );
        }
        assert_eq!(
            instant(d(2026, 3, 29), 2, 0, &London),
            Some(utc(2026, 3, 29, 1, 0))
        );
        // 8 March 2026: 02:30 isn't there in New York; 03:00 is 07:00 UTC.
        assert_eq!(
            instant(d(2026, 3, 8), 2, 30, &New_York),
            Some(utc(2026, 3, 8, 7, 0))
        );
    }

    #[test]
    fn a_minute_that_comes_twice_is_the_first_one() {
        // 25 October 2026: 01:30 in summer time is 00:30 UTC, and again at 01:30 UTC.
        assert_eq!(
            instant(d(2026, 10, 25), 1, 30, &London),
            Some(utc(2026, 10, 25, 0, 30))
        );
    }

    #[test]
    fn a_day_a_country_skipped_has_no_such_minute() {
        assert_eq!(instant(d(2011, 12, 30), 8, 0, &Apia), None);
        // A daily alarm goes on with the next day there is: 31 December, 08:00, is 18:00 UTC.
        let a = alarm(8, 0, Days::EVERY, utc(2011, 12, 29, 19, 0));
        assert_eq!(
            a.next(utc(2011, 12, 29, 19, 0), &Apia),
            Some(utc(2011, 12, 30, 18, 0))
        );
    }

    #[test]
    fn a_time_that_is_no_time_is_never_due() {
        assert_eq!(instant(d(2026, 12, 17), 24, 0, &London), None);
        assert_eq!(instant(d(2026, 12, 17), 7, 60, &London), None);
    }

    #[test]
    fn the_end_of_all_days_has_no_time() {
        // In New York its last evening would be a day that isn't there any more.
        assert_eq!(instant(NaiveDate::MAX, 23, 59, &New_York), None);
        assert!(is_near(d(9999, 12, 31)) && is_near(d(1969, 12, 31)));
        for far in [d(10_000, 1, 1), NaiveDate::MAX, NaiveDate::MIN] {
            assert!(!is_near(far), "{far}");
        }
    }

    #[test]
    fn every_choice_of_days_rings_only_on_those_days() {
        // Monday 14 December 2026, midnight, in a zone without summer time.
        let start = d(2026, 12, 14);
        let midnight = instant(start, 0, 0, &Kolkata).expect("there");
        for bits in 1..=Days::EVERY.0 {
            let a = alarm(7, 0, Days(bits), midnight);
            let mut at = midnight;
            let mut rang = Vec::new();
            while let Some(t) = a.next(at, &Kolkata) {
                let day = t.with_timezone(&Kolkata).date_naive();
                if day >= start + TimeDelta::days(21) {
                    break;
                }
                rang.push(day);
                at = t;
            }
            let wanted: Vec<NaiveDate> = start
                .iter_days()
                .take(21)
                .filter(|day| bits & (1 << day.weekday().num_days_from_monday()) != 0)
                .collect();
            assert_eq!(rang, wanted, "days {bits:07b}");
        }
    }

    #[test]
    fn a_one_time_alarm_rings_on_its_date_only() {
        let set = utc(2026, 12, 17, 10, 0);
        let mut a = alarm(7, 0, Days::ONCE, set);
        a.date = Some(d(2026, 12, 18));
        assert_eq!(a.next(set, &London), Some(utc(2026, 12, 18, 7, 0)));
        assert_eq!(a.latest(utc(2026, 12, 18, 6, 59), &London), None);
        assert_eq!(
            a.latest(utc(2026, 12, 25, 0, 0), &London),
            Some(utc(2026, 12, 18, 7, 0))
        );
        assert_eq!(a.next(utc(2026, 12, 18, 7, 0), &London), None);
        // Without a date it has nowhere to ring.
        a.date = None;
        assert_eq!(a.next(set, &London), None);
    }

    #[test]
    fn an_alarm_that_is_off_is_never_due() {
        let mut a = alarm(7, 0, Days::EVERY, utc(2026, 12, 17, 0, 0));
        a.on = false;
        assert_eq!(a.next(utc(2026, 12, 17, 0, 0), &London), None);
        assert_eq!(a.latest(utc(2026, 12, 19, 0, 0), &London), None);
    }

    #[test]
    fn nothing_before_it_was_set_counts() {
        // Set at 10:00 for 7:00 every day: today's 7:00 is gone.
        let set = utc(2026, 12, 17, 10, 0);
        let a = alarm(7, 0, Days::EVERY, set);
        assert_eq!(a.latest(utc(2026, 12, 17, 23, 0), &London), None);
        assert_eq!(
            a.latest(utc(2026, 12, 18, 7, 0), &London),
            Some(utc(2026, 12, 18, 7, 0)),
            "due the moment the minute begins"
        );
        // Set at 7:00 exactly: that minute doesn't ring.
        let a = alarm(7, 0, Days::EVERY, utc(2026, 12, 17, 7, 0));
        assert_eq!(a.latest(utc(2026, 12, 17, 7, 5), &London), None);
        // Stopped at 7:00, and then the clock is put back a little: the next one is tomorrow's.
        assert_eq!(
            a.next(utc(2026, 12, 17, 6, 59), &London),
            Some(utc(2026, 12, 18, 7, 0))
        );
    }

    #[test]
    fn after_a_week_off_only_the_last_one_is_due() {
        let a = alarm(7, 0, Days::EVERY, utc(2026, 12, 10, 8, 0));
        assert_eq!(
            a.latest(utc(2026, 12, 17, 12, 0), &London),
            Some(utc(2026, 12, 17, 7, 0))
        );
        // Mondays only, a month off.
        let a = alarm(7, 0, Days(1), utc(2026, 11, 10, 8, 0));
        assert_eq!(
            a.latest(utc(2026, 12, 17, 12, 0), &London),
            Some(utc(2026, 12, 14, 7, 0))
        );
    }

    #[test]
    fn the_second_one_thirty_of_the_night_doesnt_count() {
        let first = utc(2026, 10, 25, 0, 30);
        let mut a = alarm(1, 30, Days::EVERY, utc(2026, 10, 24, 12, 0));
        assert_eq!(a.latest(first, &London), Some(first));
        // Dealt with: an hour later the clock shows 01:30 again.
        a.after = first;
        assert_eq!(a.latest(utc(2026, 10, 25, 1, 30), &London), None);
        assert_eq!(a.next(first, &London), Some(utc(2026, 10, 26, 1, 30)));
    }

    #[test]
    fn ramadan_in_morocco_moves_the_clock_twice() {
        // 15 February 2026 at 03:00 the clock goes back to 02:00, and forward on 22 March.
        let a = alarm(2, 30, Days::EVERY, utc(2026, 2, 14, 12, 0));
        assert_eq!(
            a.next(utc(2026, 2, 14, 12, 0), &Casablanca),
            Some(utc(2026, 2, 15, 1, 30)),
            "the first 02:30 of that night"
        );
        let a = alarm(2, 30, Days::EVERY, utc(2026, 3, 21, 12, 0));
        assert_eq!(
            a.next(utc(2026, 3, 21, 12, 0), &Casablanca),
            Some(utc(2026, 3, 22, 2, 0)),
            "02:30 isn't there, 03:00 is"
        );
    }

    #[test]
    fn an_alarm_follows_the_wall_when_the_zone_changes() {
        let a = alarm(7, 0, Days::EVERY, utc(2026, 12, 17, 12, 0));
        assert_eq!(
            a.next(utc(2026, 12, 17, 12, 0), &Kolkata),
            Some(utc(2026, 12, 18, 1, 30))
        );
        assert_eq!(
            a.next(utc(2026, 12, 17, 12, 0), &London),
            Some(utc(2026, 12, 18, 7, 0))
        );
    }

    fn now(wall: DateTime<Utc>, boot: u128, up_ms: u64) -> Now {
        Now {
            wall,
            boot: Uuid::from_u128(boot),
            up_ms,
        }
    }

    #[test]
    fn a_timer_ignores_a_clock_that_is_set() {
        let start = now(utc(2026, 12, 17, 12, 0), 1, 5_000);
        let ends = Moment::after(&start, 10 * 60_000);
        assert_eq!(ends.left_ms(&start), 600_000);
        // A minute later someone puts the clock three hours ahead.
        let later = now(utc(2026, 12, 17, 15, 1), 1, 65_000);
        assert_eq!(ends.left_ms(&later), 540_000);
        assert_eq!(ends.on_the_wall(&later), utc(2026, 12, 17, 15, 10));
    }

    #[test]
    fn a_timer_goes_by_the_wall_after_a_restart() {
        let start = now(utc(2026, 12, 17, 12, 0), 1, 9_000_000);
        let ends = Moment::after(&start, 10 * 60_000);
        let restarted = now(utc(2026, 12, 17, 12, 4), 2, 20_000);
        assert_eq!(ends.left_ms(&restarted), 360_000);
        let late = now(utc(2026, 12, 17, 12, 15), 2, 680_000);
        assert_eq!(ends.left_ms(&late), -300_000);
    }

    #[test]
    fn days_are_monday_first_and_seven() {
        assert!(Days(1).has(0) && !Days(1).has(6));
        assert!(Days(0b100_0000).has(6));
        assert!(!Days::EVERY.has(7), "there is no eighth day");
        assert!(Days::EVERY.is_valid() && !Days(0x80).is_valid());
        assert!(Days::ONCE.is_once());
    }
}
