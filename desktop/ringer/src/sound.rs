//! The chime, and turning the sound up for an alarm that nobody would hear.
//!
//! A thread of its own runs three programs, with fixed arguments and never through a shell:
//!
//! - `pw-play --volume <gain> -P <props> <chime>`, started anew for each chime, a little louder
//!   each time, so it plays wherever sound plays at that moment. The props ask WirePlumber not to
//!   give the chime a level it remembers, and not to remember the chime's: otherwise the next
//!   music would begin as quietly as the first chime;
//! - `wpctl inspect @DEFAULT_AUDIO_SINK@ | <number>`, for which output that is: its number, its
//!   name (which stays when the number changes) and its sound card, and
//!   `wpctl get-volume | set-volume | set-mute <number>`;
//! - `pw-dump <card>`, for the port the card plays through. Speakers and headphones are often one
//!   output with two ports, and each port keeps a level of its own.
//!
//! Before each chime of an alarm it looks which output and port that is. One it hasn't heard yet
//! is turned up once if nobody would hear it, so headphones that are taken off don't leave the
//! alarm to a muted speaker; what a person then does to the level is theirs.
//!
//! What a level was is written to `sound.json` before it is changed. It is put back when the alarm
//! ends, or later when its output or port comes back, unless someone has changed it since. A
//! ringer that dies in the middle finds the note when it starts again. A note made while `pw-dump`
//! didn't answer doesn't know its port: it learns it the next time the output is looked at, so it
//! isn't taken for the output's other ports.
//!
//! The notes are written by a thread of their own, in the order they come. A disk can take
//! seconds, or not answer at all: a new note is waited for a second at most, and then the level is
//! changed all the same, since an alarm nobody hears is worse than a level that a crash leaves up.
//! Nothing else waits for the disk, and the end of the ringer waits for it two seconds at most.
//!
//! A change takes two steps, the volume and the mute: one that took halfway is the ringer's own,
//! and finished later, also when it wasn't read back. A change that can't be read back counts as
//! made: the level it asked for is the one it is put back from. A level that isn't the one the
//! ringer set is looked at once more a moment later before it counts as someone else's, since a
//! port or a sign-in brings back a stored level in steps.
//!
//! "Hear it" in Clock plays one chime, all of it, and turns the sound up as an alarm does. What
//! really rings comes first.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pikko_apps_core::private;
use serde::{Deserialize, Serialize};

use crate::store::read_private;

const GROWS_MS: u64 = 30_000;
const QUIETEST_DB: f64 = -24.0;
/// Below this an alarm isn't heard, and this is what it is turned up to.
const TOO_LOW: u8 = 35;
const MIDDLE: u8 = 50;
/// Some sound cards know only steps: a level that is this close to the one it was set to is that.
const STEP: u8 = 2;
/// A card with few steps sets a level near the one asked for, and that is what it reads back.
const ROUNDS: u8 = 8;
const DEFAULT_OUTPUT: &str = "@DEFAULT_AUDIO_SINK@";
/// What WirePlumber is told about the chime (`pw-play -P`): neither give it a level or an output
/// it remembers, nor remember its own.
pub const NOT_REMEMBERED: &str =
    r#"{"state.restore-props":"false","state.restore-target":"false"}"#;
const NOTE: &str = "sound.json";
const NOTE_BYTES: u64 = 64 * 1024;
const MOST_NOTES: usize = 8;
/// A level that couldn't be put back in a day isn't the ringer's any more.
const KEEP_NOTE_S: u64 = 24 * 60 * 60;
/// A new note is waited for this long at most before the level is changed.
const NOTE_WAITS: Duration = Duration::from_secs(1);
/// When the ringer ends, the notes still to be written are waited for this long at most.
const LAST_NOTES_WAIT: Duration = Duration::from_secs(2);

/// How often it looks whether the chime has ended, while something rings.
const TICK: Duration = Duration::from_millis(50);
/// A player that fails at once isn't started more often than this.
const START_EVERY: Duration = Duration::from_secs(1);
/// The chime lasts three seconds: a player that takes this long is stuck.
const PLAY_TAKES: Duration = Duration::from_secs(6);
const TOOL_TAKES: Duration = Duration::from_secs(2);
/// All that is asked before one chime, or to put levels back, takes at most this long.
const BUSY_AT_MOST: Duration = Duration::from_secs(4);
/// What `wpctl` says is short; one card with all its ports and profiles can be some hundred KB.
const CTL_SAYS: u64 = 64 * 1024;
const DUMP_SAYS: u64 = 2 * 1024 * 1024;
/// The sound system may start after the ringer, and an output may come back later: how often a
/// level that is still to be put back is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(5);
const TRIES: u32 = 12;
const TRY_LATER: Duration = Duration::from_secs(60);

/// What rings. An alarm by its ring: a later one is turned up again, even when the person turned
/// the first one down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Nothing,
    Timer,
    Alarm(u32),
    /// One chime, to hear what an alarm is like. It ends by itself.
    Sample,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    pub percent: u8,
    pub muted: bool,
}

/// How loud the chime is this long after it began: from a whisper to all of it.
pub fn gain(elapsed_ms: u64) -> f64 {
    let grown = elapsed_ms.min(GROWS_MS) as f64 / GROWS_MS as f64;
    10f64.powf(QUIETEST_DB * (1.0 - grown) / 20.0)
}

/// What the sound is turned to for an alarm; `None` when it is heard as it is.
pub fn raised(now: Level) -> Option<Level> {
    (now.muted || now.percent < TOO_LOW).then_some(Level {
        percent: MIDDLE,
        muted: false,
    })
}

/// Whether a level that was set to `to` is still that.
fn same(now: Level, to: Level) -> bool {
    now.muted == to.muted && now.percent.abs_diff(to.percent) <= STEP
}

/// Whether `now` is made of `from` and `to` alone: a change of two steps, the volume and the
/// mute, that took halfway, all or not at all.
fn between(now: Level, from: Level, to: Level) -> bool {
    let near = |l: Level| now.percent.abs_diff(l.percent) <= STEP;
    (near(from) || near(to)) && (now.muted == from.muted || now.muted == to.muted)
}

/// The level in what `wpctl get-volume` says ("Volume: 0.40 [MUTED]").
fn level_in(said: &str) -> Option<Level> {
    let mut words = said.trim().strip_prefix("Volume:")?.split_whitespace();
    let part: f64 = words.next()?.parse().ok()?;
    if !part.is_finite() || part < 0.0 {
        return None;
    }
    Some(Level {
        percent: (part * 100.0).round().min(250.0) as u8,
        muted: words.any(|w| w == "[MUTED]"),
    })
}

/// The number in the first line of `wpctl inspect` ("id 57, type PipeWire:Interface:Node").
fn number_in(said: &str) -> Option<String> {
    let rest = said.trim_start().strip_prefix("id ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

/// An output as it stays: its name, and the port of its card that plays, when it has one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    name: String,
    route: Option<String>,
}

impl Output {
    /// Whether `now` is this one: the same name, through the same port when that was known.
    fn is(&self, now: &Output) -> bool {
        self.name == now.name && (self.route.is_none() || self.route == now.route)
    }

    fn alike(&self, other: &Output) -> bool {
        self.is(other) || other.is(self)
    }
}

/// What `wpctl inspect` says about an output.
#[derive(Debug, PartialEq, Eq)]
struct Inspected {
    number: String,
    name: String,
    /// Its card's number, and which of the card's devices it is.
    card: Option<(String, i64)>,
}

/// Lines after the first are `  * key = "value"` (`*` for some keys, a space for others).
fn inspected(said: &str) -> Option<Inspected> {
    let number = number_in(said)?;
    let (mut name, mut card, mut device) = (None, None, None);
    for line in said.lines().skip(1) {
        let line = line.trim_start().trim_start_matches('*').trim_start();
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let Some(value) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
            continue;
        };
        match key {
            "node.name" if !value.is_empty() => name = Some(value.to_owned()),
            "device.id" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                card = Some(value.to_owned());
            }
            "card.profile.device" => device = value.parse::<i64>().ok(),
            _ => {}
        }
    }
    Some(Inspected {
        number,
        name: name?,
        card: card.zip(device),
    })
}

/// One object in what `pw-dump` says, with nothing but what tells the port.
#[derive(Deserialize)]
struct Found {
    id: u64,
    #[serde(rename = "type")]
    kind: Option<String>,
    info: Option<FoundInfo>,
}

#[derive(Deserialize)]
struct FoundInfo {
    params: Option<FoundParams>,
}

#[derive(Deserialize)]
struct FoundParams {
    #[serde(rename = "Route", default)]
    route: Vec<RouteParam>,
}

#[derive(Deserialize)]
struct RouteParam {
    direction: Option<String>,
    device: Option<i64>,
    name: Option<String>,
}

/// The port that plays for `card`'s device, in what `pw-dump <card>` says: `None` when the card
/// isn't in it, `Some(None)` when it has no port that plays.
fn route_in(dump: &[u8], card: &(String, i64)) -> Option<Option<String>> {
    let id: u64 = card.0.parse().ok()?;
    // Objects whose serial or name is that number come too.
    let found: Vec<Found> = serde_json::from_slice(dump).ok()?;
    let card_found = found
        .into_iter()
        .find(|o| o.id == id && o.kind.as_deref() == Some("PipeWire:Interface:Device"))?;
    let routes = card_found
        .info
        .and_then(|i| i.params)
        .map(|p| p.route)
        .unwrap_or_default();
    Some(
        routes
            .into_iter()
            .find(|r| r.direction.as_deref() == Some("Output") && r.device == Some(card.1))
            .and_then(|r| r.name),
    )
}

/// The programs and the sound file.
#[derive(Debug, Clone)]
pub struct Tools {
    pub play: PathBuf,
    pub ctl: PathBuf,
    pub dump: PathBuf,
    pub chime: PathBuf,
}

/// A level that was changed and has to be put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    output: Output,
    was: Level,
    /// What it was turned up to, as the card has it.
    to: Level,
    /// When, in seconds since 1970.
    at: u64,
    /// Its number while this ringer runs: after that a number may be another output's.
    #[serde(skip)]
    number: Option<String>,
    /// Seen once at another level than `to`: looked at again before that counts as someone
    /// else's, since a port or a sign-in brings back a stored level a moment later.
    #[serde(skip)]
    differs: bool,
}

/// What became of a level that was to be put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Back {
    /// Its output or its port isn't there now, or the sound system doesn't answer.
    Later,
    /// It is back.
    Set,
    /// It was so already, or someone changed it since: that is theirs.
    Left,
}

/// The output an alarm is heard from: nothing more is done to its level.
struct Heard {
    number: String,
    output: Output,
    /// Turned up just now: the sound system may still put back the level it remembered.
    check: bool,
}

/// The thread that makes the sound. Dropping it stops the sound and puts the levels back; it
/// waits for the disk two seconds at most.
pub struct Sound {
    tell: Option<Sender<Want>>,
    thread: Option<JoinHandle<()>>,
}

impl Sound {
    /// `dir` is where the notes are kept.
    pub fn start(tools: Tools, dir: PathBuf) -> Sound {
        let (tell, told) = channel();
        let player = Player {
            tools,
            notes: read_notes(&dir),
            writer: Writer::start(dir),
            tried: None,
            tries: 0,
            heard: None,
            playing: None,
            started: None,
            until: Instant::now(),
        };
        let thread = thread::Builder::new()
            .name("ringer-sound".to_owned())
            .spawn(move || player.run(&told))
            .map_err(|e| eprintln!("pikko-ringer: no sound: {e}"))
            .ok();
        Sound {
            tell: Some(tell),
            thread,
        }
    }

    pub fn want(&self, want: Want) {
        if let Some(tell) = &self.tell {
            let _ = tell.send(want);
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.tell = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Player {
    tools: Tools,
    /// Oldest first.
    notes: Vec<Note>,
    writer: Writer,
    /// When putting levels back last left some, and how often in a row.
    tried: Option<Instant>,
    tries: u32,
    heard: Option<Heard>,
    playing: Option<Child>,
    started: Option<Instant>,
    /// Until when the programs asked now may take.
    until: Instant,
}

impl Player {
    fn run(mut self, told: &Receiver<Want>) {
        let mut want = Want::Nothing;
        // When the chime began to grow: at the first chime, once the sound is seen to.
        let mut since: Option<Instant> = None;
        // A ringer that died while it rang left the sound up; one that ended checks it was put back.
        self.put_back_all(None, false);
        loop {
            let next = match (want, self.retry_in()) {
                (Want::Alarm(_) | Want::Sample, _) => told.recv_timeout(TICK),
                (Want::Timer, retry) => told.recv_timeout(retry.map_or(TICK, |r| r.min(TICK))),
                (Want::Nothing, Some(retry)) => told.recv_timeout(retry),
                (Want::Nothing, None) => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match next {
                Ok(new) if new == want => {}
                // What really rings comes first, and a sample plays to its end: the ringer says
                // what rings after every look.
                Ok(Want::Sample) if want != Want::Nothing => {}
                Ok(Want::Nothing) if want == Want::Sample => {}
                Ok(new) => {
                    self.tries = 0;
                    match (want, new) {
                        // The newest alarm was answered and an older one rings on.
                        (Want::Alarm(was), Want::Alarm(now)) if now < was => {}
                        // An alarm begins quietly, also after a timer, another alarm or a sample,
                        // and is turned up even when an earlier one was turned down again. A
                        // sample is turned up as an alarm is.
                        (_, Want::Alarm(_) | Want::Sample) => {
                            since = None;
                            self.hush();
                            self.heard = None;
                        }
                        (Want::Nothing, Want::Timer) => {
                            since = None;
                            self.hush();
                        }
                        // A timer begins quietly after a sample too, which leaves no level up.
                        (Want::Sample, Want::Timer) => {
                            since = None;
                            self.hush();
                            self.put_back_all(None, false);
                        }
                        (_, Want::Timer) => self.put_back_all(None, false),
                        (_, Want::Nothing) => {
                            self.hush();
                            self.put_back_all(None, false);
                        }
                    }
                    want = new;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.hush();
                    self.put_back_all(None, true);
                    // Dropping the writer gives the notes still to be written their moment.
                    return;
                }
            }
            if !matches!(want, Want::Alarm(_) | Want::Sample)
                && self.retry_in() == Some(Duration::ZERO)
            {
                self.put_back_all(None, false);
            }
            if want != Want::Nothing && !self.keep_playing(want, &mut since) {
                // The sample has played.
                self.hush();
                self.put_back_all(None, false);
                want = Want::Nothing;
            }
        }
    }

    /// How long until levels are to be put back again; `None` when there are none.
    fn retry_in(&self) -> Option<Duration> {
        if self.notes.is_empty() {
            return None;
        }
        let every = if self.tries < TRIES {
            TRY_AGAIN
        } else {
            TRY_LATER
        };
        Some(
            self.tried
                .map_or(Duration::ZERO, |t| every.saturating_sub(t.elapsed())),
        )
    }

    /// Starts the chime when none is playing. False when that was all: a sample has played.
    fn keep_playing(&mut self, want: Want, since: &mut Option<Instant>) -> bool {
        if let Some(child) = &mut self.playing {
            let stuck = self.started.is_some_and(|t| t.elapsed() >= PLAY_TAKES);
            if matches!(child.try_wait(), Ok(None)) && !stuck {
                return true;
            }
            self.stop_player();
        }
        if want == Want::Sample && self.started.is_some() {
            return false;
        }
        if self.started.is_some_and(|t| t.elapsed() < START_EVERY) {
            return true;
        }
        if matches!(want, Want::Alarm(_) | Want::Sample) {
            self.turn_up();
        }
        self.started = Some(Instant::now());
        // Turning the sound up takes a moment first, and the first chime is still the quietest. A
        // sample is as loud as an alarm gets.
        let begun = *since.get_or_insert_with(Instant::now);
        let gain = match want {
            Want::Sample => 1.0,
            _ => gain(begun.elapsed().as_millis() as u64),
        };
        self.playing = Command::new(&self.tools.play)
            .arg("--volume")
            .arg(format!("{gain:.3}"))
            .arg("-P")
            .arg(NOT_REMEMBERED)
            .arg(&self.tools.chime)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| eprintln!("pikko-ringer: the chime can't be played: {e}"))
            .ok();
        true
    }

    fn hush(&mut self) {
        self.stop_player();
        self.started = None;
    }

    fn stop_player(&mut self) {
        if let Some(mut child) = self.playing.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Turns the sound up when an alarm wouldn't be heard, and notes what it was.
    fn turn_up(&mut self) {
        self.until = Instant::now() + BUSY_AT_MOST;
        let Some((number, output)) = self.output(DEFAULT_OUTPUT) else {
            return; // The sound system doesn't answer yet.
        };
        // A note for this output learns its number: the output may come back under another one.
        // One made while pw-dump didn't answer learns its port, so that it isn't taken for the
        // output's other ports.
        let mut learned = false;
        for note in self.notes.iter_mut().filter(|n| n.output.is(&output)) {
            note.number = Some(number.clone());
            if note.output.route.is_none() && output.route.is_some() {
                note.output.route.clone_from(&output.route);
                learned = true;
            }
        }
        if learned {
            self.write_notes();
        }
        let again = match &mut self.heard {
            Some(h) if h.number == number && h.output.alike(&output) => {
                if !std::mem::take(&mut h.check) {
                    return;
                }
                true
            }
            _ => false,
        };
        if !again {
            self.heard = None;
            // What was turned up elsewhere isn't heard any more.
            self.put_back_all(Some((number.as_str(), &output)), false);
        }
        let Some(now) = self.level(&number) else {
            return;
        };
        let Some(to) = raised(now) else {
            if !again {
                self.heard = Some(Heard {
                    number,
                    output,
                    check: false,
                });
            }
            return;
        };
        let noted = self.notes.iter().position(|n| n.output.is(&output));
        // As it was, or as the ringer left it when its change took halfway.
        let as_it_was =
            noted.is_some_and(|i| same(now, self.notes[i].was) || same(now, self.notes[i].to));
        if again && !as_it_was {
            return; // Someone turned it down again: that is theirs.
        }
        // Before it is heard, a level that is part what it was and part what it was turned up to
        // is the ringer's too: a change that took halfway and wasn't read back.
        let ours = as_it_was
            || (!again && noted.is_some_and(|i| between(now, self.notes[i].was, self.notes[i].to)));
        let i = match noted {
            // Not turned up yet (it didn't take, or the ringer died): what it was before counts.
            Some(i) if ours => {
                self.notes[i].number = Some(number.clone());
                i
            }
            noted => {
                if let Some(i) = noted {
                    self.notes.remove(i);
                }
                self.notes.push(Note {
                    output: output.clone(),
                    was: now,
                    to,
                    at: seconds_now(),
                    number: Some(number.clone()),
                    differs: false,
                });
                if self.notes.len() > MOST_NOTES {
                    self.notes.remove(0);
                }
                // Without the note a crash leaves the sound up. An alarm nobody hears is worse: a
                // disk that is slow gets a moment, and then the level is changed all the same.
                let note = self.write_notes();
                let left = self.until.saturating_duration_since(Instant::now());
                self.writer.wait(note, NOTE_WAITS.min(left));
                self.notes.len() - 1
            }
        };
        self.set(&number, to);
        self.notes[i].differs = false;
        let Some(after) = self.level(&number) else {
            // It may have taken, all of it: what was asked for is what it is put back from. Tried
            // again before the next chime.
            if self.notes[i].to != to {
                self.notes[i].to = to;
                self.write_notes();
            }
            return;
        };
        // What the card made of it, or of a change that took halfway (the volume and not the
        // mute, or the other way round): the ringer's doing. Far from both, it is someone else's
        // level: not put back then.
        let rounded = after.muted == to.muted && after.percent.abs_diff(to.percent) <= ROUNDS;
        if (rounded || between(after, self.notes[i].was, to)) && self.notes[i].to != after {
            self.notes[i].to = after;
            self.write_notes();
        }
        if raised(after).is_some() {
            return; // Tried again before the next chime.
        }
        self.heard = Some(Heard {
            number,
            output,
            check: !again,
        });
    }

    /// Puts levels back, unless someone has changed them since. `during` is the output an alarm
    /// rings on now, with its number: its level stays up. When the ringer ends (`last`), what was
    /// just put back stays noted, for the next start to look again: the sound system writes down
    /// the level a moment later, and the session may end first.
    fn put_back_all(&mut self, during: Option<(&str, &Output)>, last: bool) {
        let now_s = seconds_now();
        let before = self.notes.len();
        self.notes
            .retain(|n| now_s.saturating_sub(n.at) < KEEP_NOTE_S);
        let mut changed = self.notes.len() != before;
        if !self.notes.is_empty() {
            if during.is_none() {
                self.until = Instant::now() + BUSY_AT_MOST;
            }
            let mut default = during.map(|(n, o)| Some((n.to_owned(), o.clone())));
            let mut kept = Vec::new();
            for mut note in std::mem::take(&mut self.notes) {
                if during.is_some_and(|(_, o)| note.output.is(o)) {
                    kept.push(note);
                    continue;
                }
                let to = note.to;
                match self.put_back(&mut note, &mut default, last) {
                    Back::Later => {
                        changed |= note.to != to;
                        kept.push(note);
                    }
                    Back::Set if last => kept.push(note),
                    Back::Set | Back::Left => changed = true,
                }
            }
            self.notes = kept;
        }
        if changed {
            self.write_notes();
        }
        if self.notes.is_empty() {
            self.tries = 0;
            self.tried = None;
        } else {
            self.tries = self.tries.saturating_add(1);
            self.tried = Some(Instant::now());
        }
    }

    /// `default` is the output that plays now, asked once for all the notes. `last`: the ringer
    /// ends, and doesn't look again.
    fn put_back(
        &self,
        note: &mut Note,
        default: &mut Option<Option<(String, Output)>>,
        last: bool,
    ) -> Back {
        let Some((number, output)) = default.get_or_insert_with(|| self.output(DEFAULT_OUTPUT))
        else {
            return Back::Later; // Without a sound system nothing is known.
        };
        let number = if note.output.is(output) {
            number.clone()
        } else {
            match note.number.clone() {
                Some(n) if self.output(&n).is_some_and(|(_, o)| note.output.is(&o)) => n,
                _ => return Back::Later,
            }
        };
        note.number = Some(number.clone());
        let Some(now) = self.level(&number) else {
            return Back::Later;
        };
        if !same(now, note.to) {
            if last || std::mem::replace(&mut note.differs, true) {
                return Back::Left;
            }
            return Back::Later;
        }
        note.differs = false;
        self.set(&number, note.was);
        match self.level(&number) {
            Some(after) if same(after, note.was) => Back::Set,
            // Not at all, or halfway: still the ringer's doing, finished later.
            Some(after) if between(after, note.was, note.to) => {
                note.to = after;
                Back::Later
            }
            _ => Back::Later,
        }
    }

    /// Which output `which` is (`@DEFAULT_AUDIO_SINK@` or a number): its number, and what stays.
    fn output(&self, which: &str) -> Option<(String, Output)> {
        let found = inspected(&self.ctl(&["inspect", which])?)?;
        // Which port plays. Unknown when pw-dump can't tell: an alarm is turned up all the same,
        // and only a note that doesn't know its port either is this output's.
        let route = found.card.as_ref().and_then(|card| {
            let dump = run(
                &self.tools.dump,
                &[card.0.as_str()],
                DUMP_SAYS,
                self.deadline(),
            )?;
            route_in(&dump, card)?
        });
        Some((
            found.number,
            Output {
                name: found.name,
                route,
            },
        ))
    }

    fn level(&self, number: &str) -> Option<Level> {
        level_in(&self.ctl(&["get-volume", number])?)
    }

    fn set(&self, number: &str, to: Level) {
        let percent = format!("{}%", to.percent);
        // No limit: a level above 100% is put back as it was.
        let volume = ["set-volume", number, percent.as_str()];
        let mute = ["set-mute", number, if to.muted { "1" } else { "0" }];
        // Never louder than meant, not even for a moment.
        if to.muted {
            self.ctl(&mute);
            self.ctl(&volume);
        } else {
            self.ctl(&volume);
            self.ctl(&mute);
        }
    }

    /// What `wpctl` says; `None` when it fails or takes too long.
    fn ctl(&self, args: &[&str]) -> Option<String> {
        String::from_utf8(run(&self.tools.ctl, args, CTL_SAYS, self.deadline())?).ok()
    }

    fn deadline(&self) -> Instant {
        self.until.min(Instant::now() + TOOL_TAKES)
    }

    /// Has the notes written down, or the file taken away when there are none: the number to
    /// wait for.
    fn write_notes(&mut self) -> u64 {
        self.writer.write(&self.notes)
    }
}

/// Writes the notes on a thread of its own, in the order they come, so that a disk that is slow or
/// doesn't answer keeps no chime and no Stop waiting. Notes that are already old when the disk is
/// free again are skipped: each holds all of them.
struct Writer {
    dir: PathBuf,
    /// What is to be written, and the bell rung when notes come, when they are written and at the
    /// end.
    shared: Arc<(Mutex<Queue>, Condvar)>,
    thread: Option<JoinHandle<()>>,
    /// The number of the notes given last.
    given: u64,
}

#[derive(Default)]
struct Queue {
    /// The newest notes that aren't written yet, with their number: as JSON, or `None` when the
    /// file goes.
    next: Option<(u64, Option<Vec<u8>>)>,
    /// The number of the notes written last, or tried.
    written: u64,
    /// The ringer ends: no more come.
    end: bool,
}

impl Writer {
    fn start(dir: PathBuf) -> Writer {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (theirs, at) = (shared.clone(), dir.clone());
        let thread = thread::Builder::new()
            .name("ringer-notes".to_owned())
            .spawn(move || keep_writing(&theirs, &at))
            .map_err(|e| eprintln!("pikko-ringer: the sound notes wait for the disk: {e}"))
            .ok();
        Writer {
            dir,
            shared,
            thread,
            given: 0,
        }
    }

    /// Has `notes` written, after those given before: the number to wait for.
    fn write(&mut self, notes: &[Note]) -> u64 {
        let text = if notes.is_empty() {
            None
        } else {
            match serde_json::to_vec(notes) {
                Ok(text) => Some(text),
                Err(e) => {
                    eprintln!("pikko-ringer: the sound level can't be noted: {e}");
                    return self.given;
                }
            }
        };
        self.given += 1;
        let (queue, bell) = &*self.shared;
        let mut queue = lock(queue);
        if self.thread.is_some() {
            queue.next = Some((self.given, text));
            bell.notify_all();
        } else {
            // Without a thread of its own, here and now.
            put_down(&self.dir, text.as_deref());
            queue.written = self.given;
        }
        self.given
    }

    /// Waits until the notes numbered `number`, or newer ones, are written, for `most` at most.
    /// Whether they are.
    fn wait(&self, number: u64, most: Duration) -> bool {
        let (queue, bell) = &*self.shared;
        let (queue, _) = bell
            .wait_timeout_while(lock(queue), most, |q| q.written < number)
            .unwrap_or_else(PoisonError::into_inner);
        queue.written >= number
    }
}

impl Drop for Writer {
    /// What is left is written, if the disk answers within `LAST_NOTES_WAIT`: one that doesn't
    /// doesn't keep the ringer from ending.
    fn drop(&mut self) {
        lock(&self.shared.0).end = true;
        self.shared.1.notify_all();
        if self.wait(self.given, LAST_NOTES_WAIT)
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The writer's thread: the newest notes, one after the other, until the ringer ends.
fn keep_writing(shared: &(Mutex<Queue>, Condvar), dir: &Path) {
    let (queue, bell) = shared;
    let mut q = lock(queue);
    loop {
        if let Some((number, text)) = q.next.take() {
            drop(q);
            put_down(dir, text.as_deref());
            q = lock(queue);
            q.written = number;
            bell.notify_all();
        } else if q.end {
            return;
        } else {
            q = bell.wait(q).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Writes the notes down, or takes the file away when there are none.
fn put_down(dir: &Path, text: Option<&[u8]>) {
    let written = match text {
        Some(text) => private::write(&dir.join(NOTE), text),
        None => match fs::remove_file(dir.join(NOTE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    };
    if let Err(e) = written {
        eprintln!("pikko-ringer: the sound level can't be noted: {e}");
    }
}

/// What a program says when it ends well, read while it runs: `None` when it fails, says more than
/// `most` bytes, or is still running at `until`.
fn run(program: &Path, args: &[&str], most: u64, until: Instant) -> Option<Vec<u8>> {
    if Instant::now() >= until {
        return None;
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (give, said) = channel();
    let reading = child.stdout.take().and_then(|out| {
        thread::Builder::new()
            .name("ringer-read".to_owned())
            .stack_size(64 * 1024)
            .spawn(move || {
                let mut text = Vec::new();
                // Past `most` the pipe is closed, and the program ends.
                let read = out.take(most + 1).read_to_end(&mut text);
                let _ = give.send(read.map(|_| text));
            })
            .ok()
    });
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if reading.is_some() && Instant::now() < until => {
                thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if !ended {
        return None;
    }
    // Something it left running may hold the pipe open: that isn't waited for.
    let wait = until.saturating_duration_since(Instant::now());
    let text = said
        .recv_timeout(wait.max(Duration::from_millis(100)))
        .ok()?
        .ok()?;
    (text.len() as u64 <= most).then_some(text)
}

fn read_notes(dir: &Path) -> Vec<Note> {
    let file = dir.join(NOTE);
    let text = match read_private(&file, NOTE_BYTES) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            eprintln!("pikko-ringer: {}: {e}", file.display());
            return Vec::new();
        }
    };
    match serde_json::from_slice::<Vec<Note>>(&text) {
        // The newest, when someone wrote more.
        Ok(mut notes) => notes.split_off(notes.len().saturating_sub(MOST_NOTES)),
        Err(e) => {
            eprintln!("pikko-ringer: the sound levels noted can't be read: {e}");
            Vec::new()
        }
    }
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_that_took_halfway_is_told_from_someone_elses() {
        let level = |percent, muted| Level { percent, muted };
        let (was, to) = (level(40, true), level(50, false));
        for ours in [was, to, level(50, true), level(40, false), level(51, false)] {
            assert!(between(ours, was, to), "{ours:?}");
        }
        for theirs in [level(30, false), level(45, true), level(70, false)] {
            assert!(!between(theirs, was, to), "{theirs:?}");
        }
    }

    #[test]
    fn it_grows_for_thirty_seconds() {
        for (ms, loud) in [(0, 0.063), (15_000, 0.251), (30_000, 1.0), (600_000, 1.0)] {
            assert!((gain(ms) - loud).abs() < 0.001, "{ms}: {}", gain(ms));
        }
    }

    #[test]
    fn only_a_sound_nobody_hears_is_turned_up() {
        let level = |percent, muted| Level { percent, muted };
        let middle = Some(level(50, false));
        for (now, to) in [
            (level(40, true), middle),
            (level(100, true), middle),
            (level(34, false), middle),
            (level(0, false), middle),
            (level(35, false), None),
            (level(80, false), None),
        ] {
            assert_eq!(raised(now), to, "{now:?}");
        }
    }

    #[test]
    fn what_wpctl_says_is_understood() {
        let level = |percent, muted| Some(Level { percent, muted });
        assert_eq!(level_in("Volume: 0.40\n"), level(40, false));
        assert_eq!(level_in("Volume: 0.35 [MUTED]\n"), level(35, true));
        assert_eq!(level_in("Volume: 1.20\n"), level(120, false));
        for odd in [
            "",
            "0.40",
            "Volume:",
            "Volume: loud",
            "Volume: NaN",
            "Volume: -1",
        ] {
            assert_eq!(level_in(odd), None, "{odd:?}");
        }
        assert_eq!(
            number_in("id 57, type PipeWire:Interface:Node\n    alsa.card = \"0\"\n").as_deref(),
            Some("57")
        );
        for odd in [
            "",
            "id , type",
            "Object '@DEFAULT_AUDIO_SINK@' not found",
            "57",
        ] {
            assert_eq!(number_in(odd), None, "{odd:?}");
        }
    }

    /// As wpctl 0.5 prints it: `*` before the keys the sound system itself gave.
    const SPEAKERS: &str = "id 57, type PipeWire:Interface:Node\n    \
        api.alsa.pcm.card = \"0\"\n    \
        card.profile.device = \"6\"\n  * \
        client.id = \"34\"\n  * \
        device.id = \"45\"\n  * \
        media.class = \"Audio/Sink\"\n  * \
        node.description = \"Built-in Audio Analog Stereo = \\\"x\\\"\"\n  * \
        node.name = \"alsa_output.pci-0000_00_1f.3.analog-stereo\"\n  * \
        object.serial = \"58\"\n";

    #[test]
    fn which_output_and_card_wpctl_names() {
        assert_eq!(
            inspected(SPEAKERS),
            Some(Inspected {
                number: "57".to_owned(),
                name: "alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned(),
                card: Some(("45".to_owned(), 6)),
            })
        );
        let no_card = "id 61, type PipeWire:Interface:Node\n  * node.name = \"bluez_output.1\"\n";
        assert_eq!(inspected(no_card).and_then(|i| i.card), None);
        for odd in [
            SPEAKERS.replace("\"45\"", "\"4 5\""),
            SPEAKERS.replace("card.profile.device", "card.profile"),
        ] {
            assert_eq!(inspected(&odd).map(|i| i.card), Some(None), "{odd}");
        }
        assert_eq!(inspected(&SPEAKERS.replace("node.name", "node.nick")), None);
        assert_eq!(inspected("Object '61' not found\n"), None);
    }

    fn dump(routes: &str) -> String {
        format!(
            r#"[
  {{ "id": 99, "type": "PipeWire:Interface:Node", "info": {{ "props": {{ "object.serial": 45 }},
     "params": {{ "Props": [ {{ "volume": 1.0 }} ] }} }} }},
  {{ "id": 45, "type": "PipeWire:Interface:Device", "info": {{ "change-mask": [ "props", "params" ],
     "props": {{ "device.name": "alsa_card.pci-0000_00_1f.3" }},
     "params": {{ "EnumRoute": [ {{ "index": 0, "direction": "Output", "name": "analog-output-speaker", "devices": [ 6 ] }} ],
                 "Route": [ {routes} ] }} }} }}
]"#
        )
    }

    #[test]
    fn which_port_plays_in_what_pw_dump_says() {
        let card = ("45".to_owned(), 6);
        let input = r#"{ "index": 1, "direction": "Input", "device": 6, "name": "analog-input-mic", "save": true }"#;
        let output = r#"{ "index": 3, "direction": "Output", "device": 6, "name": "analog-output-headphones",
            "props": { "mute": false, "channelVolumes": [ 0.4, 0.4 ] }, "save": true, "devices": [ 6 ] }"#;
        let other =
            r#"{ "index": 4, "direction": "Output", "device": 3, "name": "hdmi-output-0" }"#;
        assert_eq!(
            route_in(
                dump(&format!("{input}, {other}, {output}")).as_bytes(),
                &card
            ),
            Some(Some("analog-output-headphones".to_owned()))
        );
        assert_eq!(
            route_in(dump(&format!("{input}, {other}")).as_bytes(), &card),
            Some(None),
            "no port plays"
        );
        assert_eq!(route_in(b"[]", &card), None, "the card is gone");
        assert_eq!(
            route_in(dump(output).as_bytes(), &("99".to_owned(), 6)),
            None,
            "a node isn't a card"
        );
        assert_eq!(route_in(b"[{\"id\": 45", &card), None);
    }

    #[test]
    fn speakers_and_headphones_are_told_apart() {
        let output = |route: Option<&str>| Output {
            name: "alsa_output.analog".to_owned(),
            route: route.map(str::to_owned),
        };
        let speakers = output(Some("analog-output-speaker"));
        let headphones = output(Some("analog-output-headphones"));
        assert!(speakers.is(&speakers));
        assert!(!speakers.is(&headphones));
        assert!(!speakers.is(&output(None)), "a port that isn't known now");
        assert!(output(None).is(&speakers), "a port that wasn't known then");
        assert!(speakers.alike(&output(None)) && output(None).alike(&speakers));
        assert!(!speakers.is(&Output {
            name: "alsa_output.hdmi".to_owned(),
            route: Some("analog-output-speaker".to_owned()),
        }));
    }

    #[test]
    fn a_program_is_read_while_it_runs_and_not_for_ever() {
        let sh = Path::new("/bin/sh");
        let soon = || Instant::now() + Duration::from_secs(5);
        let big = run(sh, &["-c", "head -c 300000 /dev/zero"], 400_000, soon());
        assert_eq!(
            big.map(|b| b.len()),
            Some(300_000),
            "more than a pipe holds"
        );
        assert_eq!(
            run(sh, &["-c", "head -c 300000 /dev/zero"], 100_000, soon()),
            None,
            "more than it may say"
        );
        assert_eq!(run(sh, &["-c", "echo no; exit 1"], 100, soon()), None);
        let began = Instant::now();
        let hangs = run(
            sh,
            &["-c", "exec sleep 30"],
            100,
            Instant::now() + Duration::from_millis(300),
        );
        assert_eq!(hangs, None);
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(run(Path::new("/nowhere"), &[], 100, soon()), None);
    }

    #[test]
    fn the_chime_can_be_played_again_and_again() {
        let wav = include_bytes!("../data/chime.wav");
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        let u16_at = |i: usize| u16::from_le_bytes([wav[i], wav[i + 1]]);
        assert_eq!(u16_at(22), 1, "one channel");
        assert_eq!(u16_at(24), 24_000, "samples a second");
        assert_eq!(u16_at(34), 16, "bits");
        let samples: Vec<i16> = wav[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(samples.len(), 72_000, "three seconds");
        let peak = samples.iter().map(|s| s.unsigned_abs()).max();
        assert!(
            peak.is_some_and(|p| (20_000..=29_490).contains(&p)),
            "{peak:?}"
        );
        assert!(samples[..2].iter().all(|s| s.abs() < 10), "no click");
        assert!(samples[69_600..].iter().all(|s| *s == 0), "ends in silence");
    }
}
