# Clock, part 1: the part that makes things ring. Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Alarms and timers ring on time with no window open, on the desktop and on the lock screen, and can be stopped or snoozed with one press.

**Architecture:** The rules are pure code in `desktop/apps-core/src/clock/`, with the time and the time zone passed in. A small program of its own, `pikko-ringer`, owns the file, waits, plays the sound and answers on the session bus. The shell and the lock screen only show what it says is ringing and pass the answer back.

**Tech Stack:** Rust 1.93 (edition 2024), chrono, zbus 6, Preact pages, systemd user units, `pw-play` and `wpctl`.

**Spec:** [2026-12-17-clock-design.md](../specs/2026-12-17-clock-design.md), approved 17 December 2026. This plan is the first of its three pull requests. Clock itself and the assistant have their own plans.

## Global Constraints

- An alarm that is up to **10 minutes** late rings, later than that it is a miss. An alarm rings for **10 minutes**, a timer for **2**. Snooze is **10 minutes**, "Add a minute" is 60 seconds.
- At most **100 alarms** and **20 timers**, names up to **60 characters**, a timer up to **24 hours**.
- The sound grows for **30 seconds**. Muted or below 35 percent counts as off for an alarm, and the middle level is 50 percent.
- Plugged in: awake while any alarm or timer is on. On battery: only while something is due within **60 minutes**.
- The lock screen never gets an alarm's name. Nothing but `pikko-ringer` writes its files. It has no network.
- Under **10 MB** of memory for `pikko-ringer` (PSS).
- No Rust crate that isn't in `desktop/Cargo.lock` today.
- Colours only from `tokens.css`, sizes from the type scale, outside text only as text nodes, fixed program arguments, no network in tests.
- Every build and test runs on the test PC: `tools/remote-test.sh --runner pikko-box --label LABEL -- 'COMMAND'`. Nothing is built on the Mac.

Decisions the design left open:

- "A jump of more than a day makes nothing ring and nothing missed" holds for repeating alarms. A one-time alarm whose moment went by in the jump is still reported, because it can never ring and silence would be a lie.
- A miss that turns out to lie in the future is taken back: the clock was wrong, not the alarm.
- On battery the sentence also warns about a timer that ends more than an hour from now.

## Review Focus

1. **The clock is hours ahead at start and is put right a minute later** (a computer that also runs Windows). The alarm must not stay "missed" or switched off; it rings at the real time. Task 2.
2. **The clock is put back by a few seconds just after Stop.** The alarm must not ring a second time. Task 2.
3. **Headphones are connected while it rings.** The speakers that were turned up are the ones put back. Task 3.
4. **The disk is full when a ring ends.** It doesn't ring again every minute, and setting an alarm says it couldn't be saved. Tasks 3 and 4.
5. **No sound at all** (no sound card, `pw-play` fails at once). The card still shows and the program doesn't spin. Task 3.

## Files

| File | What it is for |
|---|---|
| `desktop/apps-core/src/clock/mod.rs` | Alarms, timers, moments in time, and when an alarm is due |
| `desktop/apps-core/src/clock/keeper.rs` | What happens when someone looks at the clock, and every change a person can make |
| `desktop/apps-core/src/clock/words.rs` | The sentences |
| `desktop/ringer/` (new crate `pikko-ringer`) | `store.rs` the file, `sound.rs` the sound, `service.rs` the bus object, `client.rs` what the shell and the lock call, `main.rs` the waiting |
| `desktop/ringer/data/` | `make_chime.py`, `chime.wav`, the unit, the bus file |
| `desktop/bridge/src/{surface,call,event}.rs` | The new surface, two calls, one event |
| `desktop/shell/src/host/ring.rs`, `surfaces/ringing.rs` | The card on the desktop |
| `desktop/ui/src/surfaces/ringing/` | The card's page |
| `desktop/lock/src/ring.rs`, `desktop/ui/src/surfaces/lock/Ring.tsx` | The blue lock screen |

---

### Task 1: When an alarm is due

**Files:** Create `desktop/apps-core/src/clock/mod.rs`. Modify `desktop/apps-core/src/lib.rs`, `desktop/apps-core/Cargo.toml` (`chrono` from the workspace with `serde`; `chrono-tz` for tests only), `desktop/Cargo.lock`. Test in the same file.

**Interfaces, produces:**

```rust
pub struct Days(pub u8);                       // bit 0 Monday … bit 6 Sunday, 0: once
pub struct Now { pub wall: DateTime<Utc>, pub boot: Uuid, pub up_ms: u64 }
pub struct Moment { pub at: DateTime<Utc>, pub boot: Uuid, pub up_ms: u64 }
impl Moment { pub fn after(now: &Now, ms: u64) -> Moment; pub fn left_ms(&self, now: &Now) -> i64; }
pub struct Alarm { pub id: u32, pub hour: u8, pub minute: u8, pub days: Days, pub date: Option<NaiveDate>,
                   pub name: String, pub on: bool, pub done: bool, pub after: DateTime<Utc>, pub snoozed: Option<Moment> }
impl Alarm {
    pub fn next<Z: TimeZone>(&self, now: DateTime<Utc>, zone: &Z) -> Option<DateTime<Utc>>;   // first one after now
    pub fn latest<Z: TimeZone>(&self, now: DateTime<Utc>, zone: &Z) -> Option<DateTime<Utc>>; // last one in (after, now]
}
pub struct Timer { pub id: u32, pub name: String, pub length_s: u32, pub ends: Option<Moment>, pub left_ms: u64 }
pub fn instant<Z: TimeZone>(date: NaiveDate, hour: u8, minute: u8, zone: &Z) -> Option<DateTime<Utc>>;
```

`Moment` counts by the time since this computer started while it is the same start, and by the wall clock after a restart, so setting the clock never shortens a timer. `Alarm::after` means "only what comes later counts": it is the time it was set, or the last time it rang to the end or was answered.

- [ ] **Step 1: Failing tests** (`Europe/London`, `America/New_York`, `Pacific/Apia` and `Asia/Kolkata` from `chrono-tz`):

```rust
// gap: 29 March 2026, 01:30 doesn't exist in London; 02:00 BST is 01:00 UTC
assert_eq!(instant(d(2026, 3, 29), 1, 30, &London), Some(utc(2026, 3, 29, 1, 0)));
// twice: 25 October 2026, 01:30 comes first in summer time
assert_eq!(instant(d(2026, 10, 25), 1, 30, &London), Some(utc(2026, 10, 25, 0, 30)));
// a whole day that isn't there
assert_eq!(instant(d(2011, 12, 30), 8, 0, &Apia), None);
```

  and `every_choice_of_days_rings_only_on_those_days` (all 128 values over 21 days against a plain weekday count), `a_one_time_alarm_rings_on_its_date_only`, `the_second_one_thirty_of_the_night_doesnt_count`, `an_alarm_follows_the_wall_when_the_zone_changes` (7:00 Kolkata is 01:30 UTC, then 7:00 London), `nothing_before_it_was_set_counts`, `a_timer_ignores_a_clock_that_is_set` (wall +3 h, up +1 min: one minute less), `a_timer_goes_by_the_wall_after_a_restart`.
- [ ] **Step 2:** `cargo test --manifest-path desktop/Cargo.toml --locked -p pikko-apps-core clock`. Expected: doesn't compile, `clock` isn't there.
- [ ] **Step 3:** Write it. A gap is crossed minute by minute, at most 180 of them.
- [ ] **Step 4:** Same command, all pass.
- [ ] **Step 5:** Commit "Clock: when an alarm is due".

### Task 2: Ringing, snoozing, missing, and the words

**Files:** Create `clock/keeper.rs`, `clock/words.rs`. Tests in both.

**Interfaces, produces:**

```rust
pub struct Book { pub version: u32, pub next_id: u32, pub alarms: Vec<Alarm>, pub timers: Vec<Timer>, pub missed: Vec<Missed> }
impl Book { pub fn sound(&self) -> bool }        // within every limit, ids unique
pub enum Source { Alarm(u32), Timer(u32), File }
pub enum What { Alarm { hour: u8, minute: u8 }, Timer { length_s: u32 }, File }
pub enum Why { Off, Moved, NoAnswer, Lost }
pub struct Missed { pub id: u32, pub source: Source, pub what: What, pub due: DateTime<Utc>, pub why: Why }
pub struct Ring { pub id: u32, pub source: Source, pub what: What, pub due: DateTime<Utc>, pub began_ms: u64 }
pub struct Machine { pub h12: bool, pub battery_sleeps: bool, pub lid_sleeps: bool }
pub struct AlarmEdit { pub id: Option<u32>, pub hour: u8, pub minute: u8, pub days: Days, pub date: Option<NaiveDate>, pub name: String, pub on: bool }
pub enum Answer { Stop, Snooze, AddMinute }
pub enum Refusal { TooMany, NotThere, NotATime, TooLong, NoName }
pub struct Keeper { … }
impl Keeper {
    pub fn new(book: Book) -> Keeper;  pub fn book(&self) -> &Book;  pub fn rings(&self) -> &[Ring];
    pub fn look<Z: TimeZone>(&mut self, now: &Now, zone: &Z) -> bool;        // true: something changed
    pub fn wait_ms<Z: TimeZone>(&self, now: &Now, zone: &Z) -> u64;          // never more than 60 000
    pub fn set_alarm<Z: TimeZone>(&mut self, e: AlarmEdit, now: &Now, zone: &Z) -> Result<u32, Refusal>;
    pub fn switch_alarm<Z: TimeZone>(&mut self, id: u32, on: bool, now: &Now, zone: &Z) -> Result<(), Refusal>;
    pub fn delete_alarm(&mut self, id: u32) -> Result<(), Refusal>;
    pub fn start_timer(&mut self, length_s: u32, name: String, now: &Now) -> Result<u32, Refusal>;
    pub fn pause_timer(&mut self, id: u32, now: &Now) -> Result<(), Refusal>;   // resume_timer, stop_timer alike
    pub fn answer(&mut self, ring: u32, a: Answer, now: &Now) -> Result<(), Refusal>;
    pub fn dismiss(&mut self, missed: &[u32]) -> bool;
    pub fn name(&self, ring: u32) -> Option<&str>;
    pub fn keep_awake<Z: TimeZone>(&self, on_battery: bool, now: &Now, zone: &Z) -> bool;
    pub fn loudest(&self) -> Option<Kind>;                                      // Alarm beats Timer
    pub fn sentence<Z: TimeZone>(&self, m: Machine, now: &Now, zone: &Z) -> Sentence; // { text, warn }
}
pub fn time(hour: u8, minute: u8, h12: bool) -> String;      // "7:00", "15:20"; "7:00 AM"
pub fn label(what: &What) -> String;                         // "Alarm", "10 minute timer"
pub fn missed<Z: TimeZone>(m: &Missed, h12: bool, zone: &Z) -> String;
```

`look` compares how far the wall clock and the time since start have moved since the last look. `after` moves to the ring's due time only when it is answered or ends, so a crash in between rings again.

- [ ] **Step 1: Failing tests.** One helper, `Desk { keeper, now, zone }` with `pass(minutes)` (both clocks) and `set_clock(wall)` (only the wall). Tests, each with a real sequence:
  `rings_at_the_minute_and_stops_when_answered`, `a_snoozed_alarm_rings_ten_minutes_later_and_again`, `add_a_minute_rings_a_minute_later`, `nine_minutes_late_rings_eleven_is_missed`, `the_latest_miss_only` (a week off: one entry for a daily alarm), `nobody_answers` (alarm after 10 minutes, timer after 2), `a_one_time_alarm_switches_off_and_stays`, `a_book_read_back_while_ringing_rings_again`, `changing_or_deleting_a_ringing_alarm_stops_it`, `a_jump_of_two_days_is_silent_for_repeating_alarms`, `the_same_jump_reports_a_one_time_alarm`, `a_clock_hours_ahead_at_start_takes_its_miss_back` (Review Focus 1: the one-time alarm is on again and rings), `a_clock_put_back_five_seconds_after_stop_doesnt_ring_twice` (Review Focus 2), `a_clock_put_back_an_hour_rings_again`, `limits_are_kept` (101st alarm, 21st timer, 61 characters, 24:00, 24 h 1 s), `waits_until_the_next_thing_and_never_over_a_minute`, `awake_rules` (plugged in with an alarm in 60 hours: yes; on battery at 61 minutes: no, at 60: yes, while ringing: yes; a paused timer: no).
  The words, as a table with the exact text of the design: the five sentences for the next alarm, `"You missed the 7:00 alarm."`, `"Your 7:00 alarm didn't ring. The computer was asleep or off."`, `"Your 10 minute timer ended at 15:20."`, `"Your alarms couldn't be read. Please set them again."`, and lengths `45 second`, `1 minute`, `1 hour 30 minute`.
- [ ] **Step 2:** `cargo test … -p pikko-apps-core clock`, fails to compile.
- [ ] **Step 3:** Write it.
- [ ] **Step 4:** Passes, and `cargo clippy … -p pikko-apps-core --all-targets -- -D warnings` is clean.
- [ ] **Step 5:** Commit "Clock: ringing, snoozing and missing".

### Task 3: The file and the sound

**Files:** Create `desktop/ringer/{Cargo.toml,src/lib.rs,src/store.rs,src/sound.rs}`, `desktop/ringer/data/{make_chime.py,chime.wav}`. Modify `desktop/Cargo.toml` (member), `desktop/Cargo.lock`, `desktop/docker/rig/audio/{wpctl,pw-play,pw-dump}`.

**Interfaces, produces:**

```rust
pub struct Store { … }
impl Store {
    pub fn at(dir: PathBuf) -> Store;
    pub fn load(&self, now: &Now) -> Book;                 // a file it can't use is set aside and noted as What::File
    pub fn save(&self, book: &Book) -> std::io::Result<()>;
}
pub enum Want { Nothing, Timer, Alarm, Quit }
pub struct Level { pub percent: u8, pub muted: bool }
pub fn gain(elapsed_ms: u64) -> f64;                       // -24 dB at 0 s, 0 dB from 30 s
pub fn raised(l: Level) -> Option<Level>;                  // muted or under 35: 50, not muted
pub struct Sound { … }                                     // a thread; Sound::start(tools, dir) -> Sound, want(Want)
```

- [ ] **Step 1: Failing tests.** Store, in a temporary folder: saved and read back equal; file mode 0600 and folder 0700; a half-written `clock.json.new` is ignored; broken JSON, a future version, 101 alarms and a 2 MB file are each renamed to `clock.json.broken-<seconds>` and leave one `Why::Lost` note; a folder that can't be written returns the error. Sound, with the stand-ins of `desktop/docker/rig/audio` (python, so this test is `#[cfg(target_os = "linux")]`): gain at 0, 15 and 30 s is 0.063, 0.251 and 1.0; a muted output is unmuted at 50 and put back muted at 40; a level the person changed meanwhile stays; the note `sound.json` is there before the first change and gone after; with a note left by a crash, starting puts it back; the output changes while ringing and the first one is put back by its number (Review Focus 3); a timer changes nothing; a player that fails at once is started at most once a second (Review Focus 5). Chime: 24 kHz, one channel, 3.0 s, peak under 0.9, last 100 ms silent.
- [ ] **Step 2:** `cargo test … -p pikko-ringer`, fails.
- [ ] **Step 3:** Write it. The player is started anew for each 3-second chime with `pw-play --volume G FILE`. The output is named by the number in the first line of `wpctl inspect @DEFAULT_AUDIO_SINK@`, and by `@DEFAULT_AUDIO_SINK@` after a restart. `make_chime.py` uses only python's own library; the test compares its output with the committed file within one step of loudness.
- [ ] **Step 4:** Passes. `python3 desktop/ringer/data/make_chime.py out.wav` gives the committed file.
- [ ] **Step 5:** Commit "The ringer's file and sound".

### Task 4: The program

**Files:** Create `desktop/ringer/src/{service.rs,client.rs,main.rs}`, `desktop/ringer/data/{pikko-ringer.service,org.pikkoos.Ringer1.service}`, `desktop/session/data/units/pikko-session.target.d/pikko-ringer.conf`, `desktop/docker/app-tests/t_ringer.sh`. Modify `desktop/app-host/Cargo.toml` (package contents), `desktop/docker/{apps-package.Dockerfile,apps-package-test.sh}`, `os/docker/release-build.sh`, `.github/workflows/ci.yml` (`desktop-logic` adds `-p pikko-ringer`), `docs/design/2026-12-13-plutos-code-rename.md` (the name).

**Interfaces, produces:** `org.pikkoos.Ringer1` at `/org/pikkoos/Ringer1`:

| Method | |
|---|---|
| `State() → s` | JSON: the sentence, every alarm and timer with names. For Clock and the assistant |
| `Ringing() → s` | JSON of `pikko_bridge::RingingView` (Task 5) with every `name` null |
| `Name(u ring) → s` | The name behind a ring, empty if it has none |
| `SetAlarm(s) → u`, `SwitchAlarm(u, b)`, `DeleteAlarm(u)` | `AlarmEdit` as JSON |
| `StartTimer(u seconds, s name) → u`, `PauseTimer(u)`, `ResumeTimer(u)`, `StopTimer(u)` | |
| `Answer(u ring, s)` | `stop`, `snooze` or `add_minute`. A ring that is gone is not an error: two screens may both press Stop |
| `Dismiss(au missed)` | OK on the quiet card |
| `KeepAwake(b on_battery) → b` | |
| `SetMachine(b h12, b battery_sleeps, b lid_sleeps)` | What the shell knows about this computer |
| signal `Changed` | After every change |

`client.rs` is what others use: `follow(tell: impl Fn(RingingView) -> bool)` (now, on `Changed`, and an empty view when the ringer is gone), `answer`, `dismiss`, `name`, `keep_awake` (false without an answer in 2 s), `set_machine`.

- [ ] **Step 1: Failing test** `t_ringer.sh`, with the real program, the stand-ins and no window: a 2 second timer named "Rice" rings within 4 s; `Ringing` has its label and not the word Rice, `Name` has it; `pw-play` was called with `--volume 0.063`; Stop empties it and no player is left; `kill -9` while it rings, start again, it rings again; an alarm for the next minute with the sound muted turns it to 50 and Stop puts back muted at 40; the same with `kill -9` and with SIGTERM in the middle; a broken file is set aside and reported; a full disk (`clock` folder on a 64 KB tmpfs, or read-only when the rig can't mount) makes `SetAlarm` fail with "Plutos couldn't save that. The disk may be full." and nothing rings twice (Review Focus 4); no TCP socket; PSS under 10 MB in a release build.
- [ ] **Step 2:** On the PC: `desktop/docker/rig-run.sh desktop/docker/app-tests/run.sh ringer`. Fails: no program.
- [ ] **Step 3:** Write it. One loop: look, save if needed, tell, set the sound, then wait for `wait_ms`, a change or logind's `PrepareForSleep(false)`. A change is saved before it is answered; if that fails it is taken back. The unit is `Type=dbus`, `Restart=always`, `RestartSec=1`, `NoNewPrivileges=yes`, `RestrictAddressFamilies=AF_UNIX`, `Slice=session.slice`. The bus file names the unit, so a call starts it again.
- [ ] **Step 4:** Passes, and `docker run --rm pikko-apps-pkg` checks the files, the unit (`systemd-analyze verify`) and that the program doesn't link GTK or GLib.
- [ ] **Step 5:** Commit "pikko-ringer: alarms and timers ring without a window".

### Task 5: The card on the desktop

**Files:** Modify `desktop/bridge/src/{surface,call,event,lib}.rs`, `desktop/ui/src/gen/` (made by `run-tests.sh`), `desktop/web-host/src/scheme.rs`, `desktop/shell-core/src/protected.rs:111`, `desktop/shell/src/host/{mod,power}.rs`, `desktop/ui/src/lib/tokens.css`. Create `desktop/shell/src/host/ring.rs`, `desktop/shell/src/surfaces/ringing.rs`, `desktop/shell/src/services/ringer.rs`, `desktop/ui/src/surfaces/ringing/{index.tsx,ringing.css}`, `desktop/ui/tests/ringing.spec.ts`, `desktop/docker/session-tests/t_ring.sh`.

**Interfaces, produces:**

```rust
Surface::Ringing  /  Namespace::Ringer              // allowed to Ringing and Lock, to nothing else
Call::RingerAnswer { id: u32, answer: RingAnswer }  // Stop, Snooze, AddMinute
Call::RingerDismiss { ids: Vec<u32> }               // at most 120
Event::Ringing(RingingView { rings: Vec<RingView>, missed: Vec<MissedView> })
RingView { id: u32, kind: RingKind, time: String, label: String, name: Option<String> }
MissedView { id: u32, text: String }
```

Colours: the blue look's roles (`--page`, `--ink`, `--quiet`, `--soft-fill`, `--hairline`, `--brand`, `--ground`, on `main` since #105), and three of Clock's own, kept off the shared `:root` (as Settings keeps its own on `.settings`): `--edge: #D9DEE8` on the ringing card (`.card` in `ringing.css`; ink in high contrast), and `--planet: #3D6BDB` and `--planet-heart: #5F88EA` on the lock screen (`.lock` in `lock.css`).

- [ ] **Step 1: Failing tests.** Bridge: only `ringing` and `lock` may call `ringer`; unknown answers and 121 ids are refused. Shell core: `web_what("ringing") == Some("card")`. Page: an alarm shows time, name, "Snooze 10 minutes" and "Stop"; a timer shows "Add a minute"; without a name the label is there; two rings are two rows, alarms first; the quiet card has its text and "OK" and sends exactly the ids it showed; names with markup stay text; nothing has focus on opening; after `keyboard_focus` Stop has it and Esc gives the keyboard back; the live text ends with "Press Super and P to answer."; buttons count only after 600 ms; axe finds nothing; a picture for CI.
- [ ] **Step 2:** `bash desktop/bridge/run-tests.sh` and `npx playwright test ringing`, fail.
- [ ] **Step 3:** Write it. One thing alone is a bar, 52 px high and as wide as its words; more are a card, 520 px wide with rows of 60 px. It is in the middle of the main screen's top, in the overlay layer, with no keyboard. It opens when something rings or was missed and the screen isn't locked. While presenting or in a slideshow the host leaves `name` out. Super+P goes to this card first (`focus_card`).
- [ ] **Step 4:** `t_ring.sh` in the rig: a 2 second timer brings the surface up over a full-screen window; the typed keys still reach that window; Super+P then Enter stops it; it is in `State().protected`; Focus on and presenting on still show it, presenting without the name.
- [ ] **Step 5:** Commit "The card when something rings".

### Task 6: The screen comes on, and the computer stays awake

**Files:** Modify `desktop/signin-core/src/idle.rs`, `desktop/shell/src/services/{idle,sleep_timer,lid,ringer}.rs`, `desktop/docker/session-tests/t_ring.sh`.

**Interfaces, produces:** `IdleInput::{Ring, Covered}`, `IdleAction::CoverFirst`; `idle::ring()`.

- [ ] **Step 1: Failing tests** in `signin-core`: a ring with the screen on does nothing; with the screen off it is `[CoverFirst]`, no second `Lock` follows, and `Covered` is `[ScreenOn]`; `[ScreenOn]` at once when nothing locks; a key while it waits is `[ScreenOn]`. In the rig with `PIKKO_IDLE_TEST=2,3` and `PIKKO_SLEEP_TEST_S=6`: the screen goes off, a timer rings, the lock covers before the first frame of the desktop shows (the first screenshot after the power comes back is the lock's), and the screen goes off again by itself; with an alarm on and plugged in there is no `Suspend` in logind's calls after 12 s, after switching it off there is one.
- [ ] **Step 2:** Run, fail.
- [ ] **Step 3:** Write it. `CoverFirst` asks for the lock, and `Covered` turns the screens on when it covers them, however long the lock takes to start: a slow computer must not show its open desktop. Where nothing can be locked (no password, the live session) they come on at once. A key turns them on in any case. After a ring turned them on, the idle watch is registered again, so the usual time applies from there. `sleep_timer` asks `ringer::keep_awake` beside its two checks. `ringer.rs` tells the ringer about 12 or 24 hours, the battery and the lid whenever one changes or the ringer comes back.
- [ ] **Step 4:** Passes.
- [ ] **Step 5:** Commit "A ring turns the screen on, and alarms keep a plugged-in computer awake".

### Task 7: The lock screen

**Files:** Create `desktop/lock/src/ring.rs`, `desktop/ui/src/surfaces/lock/Ring.tsx`. Modify `desktop/lock/{Cargo.toml,src/main.rs}`, `desktop/ui/src/surfaces/lock/{index.tsx,lock.css}`, `desktop/ui/tests/lock.spec.ts`, `desktop/docker/session-tests/t_lock.sh` (one new section) and the greeter package's test.

**Interfaces, consumes:** `pikko_ringer::client`, `Event::Ringing`, `Call::RingerAnswer`, `Call::RingerDismiss`.

- [ ] **Step 1: Failing tests.** Page: the ground is `--brand`, "Stop" and "Snooze 10 minutes" stand between the time and the password; the password slot keeps its place and its height; a timer's label stands where the date was; a view that carries a name by mistake still shows none; the ask box and "While you slept" can't be seen or tabbed to; Tab from Snooze asks for the password field; with two rings the alarm is first and the other follows after Stop; the planet takes 30 s to rise, and with Reduce motion it is simply there; the quiet card stands in the zone above the password with "OK" and the ground stays dark; axe finds nothing; two pictures for CI. In the rig: `pikko-lock` with a ringing timer named "Rice" has "2 second timer" and not "Rice" in its page, the pixel at (5,5) is `#1F4FC4`, Tab from the password reaches Stop and Enter stops it, and the passphrase still unlocks while it rings.
- [ ] **Step 2:** Run, fail.
- [ ] **Step 3:** Write it. The planet is drawn in the page as the canvas has it: a circle of radius 560 at (1060, 900) and the heart at (1110, 850), turned by 10 degrees, scale 24, in a 1440 × 900 box that covers the screen.
- [ ] **Step 4:** Passes.
- [ ] **Step 5:** Commit "The lock screen turns blue when something rings".

### Task 8: The whole, and the pull request

- [ ] **Step 1:** On the PC, at the final commit: the four crates of `desktop-logic` plus `pikko-ringer`, clippy with `-D warnings`, `cargo fmt --check`, `desktop/bridge/run-tests.sh`, `rig/cargo-tests.sh`, the page tests, lint and typecheck, `t_ringer`, `t_ring`, `t_lock`, `t_lock_ask`, `t_banners`, `t_power`, `t_memory`, and the package test.
- [ ] **Step 2:** Look at the card and both lock pictures, and compare them with the drawings.
- [ ] **Step 3:** A fresh reviewer reads the whole branch against the design. Fix what is real.
- [ ] **Step 4:** Merge `origin/main` in, run step 1 again if anything touched the same files, open the pull request ("Part of #75"), and merge once CI is green.
