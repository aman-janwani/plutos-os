//! The chime and the sound level, with the rig's stand-ins for `pw-play`, `wpctl` and `pw-dump`
//! (`desktop/docker/rig/audio`, python). Linux only, like the programs they stand for.
//!
//! The stand-ins' computer has speakers (57, the default) on a card that headphones can be
//! plugged into, and a screen (61) that comes back as 71 when it is plugged in again.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pikko_ringer::sound::{NOT_REMEMBERED, Sound, Tools, Want};
use serde_json::{Value, json};
use tempfile::TempDir;

const CHIME: &str = "/usr/share/pikko/sounds/chime.wav";
const SPEAKERS: &str = "analog-output-speaker";

/// A computer with its outputs. The stand-ins are links, so each test has its own.
struct Computer(TempDir);

impl Computer {
    fn new(volume: &str, muted: bool) -> Computer {
        let c = Computer(tempfile::tempdir().expect("a folder"));
        let audio = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docker/rig/audio");
        for tool in ["pw-play", "wpctl", "pw-dump"] {
            symlink(
                audio.join(tool).canonicalize().expect("there"),
                c.path(tool),
            )
            .expect("linked");
        }
        c.set_level("", volume, muted);
        c
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).expect("written");
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.path(name)).expect("there");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// `end` is "" for the speakers, ".headphones" or ".61" (the screen, also as 71).
    fn set_level(&self, end: &str, volume: &str, muted: bool) {
        self.write(&format!("wpctl.volume{end}"), volume);
        let mute = format!("wpctl.muted{end}");
        if muted {
            self.write(&mute, "");
        } else if self.path(&mute).exists() {
            self.remove(&mute);
        }
    }

    /// The level of an output: its volume, and "muted" while it is.
    fn level(&self, end: &str) -> String {
        let volume = self.read(&format!("wpctl.volume{end}"));
        let muted = self.path(&format!("wpctl.muted{end}")).exists();
        format!("{}{}", volume.trim(), if muted { " muted" } else { "" })
    }

    fn headphones(&self, plugged: bool) {
        self.write("wpctl.route", if plugged { "headphones" } else { "" });
    }

    fn ringer(&self) -> Sound {
        Sound::start(tools(self.0.path()), self.path("clock"))
    }

    fn note(&self) -> bool {
        self.path("clock/sound.json").exists()
    }

    /// What is noted: the outputs' names and ports, and what each was.
    fn notes(&self) -> Vec<(String, Option<String>, Value)> {
        let text = self.read("clock/sound.json");
        if text.is_empty() {
            return Vec::new();
        }
        let notes: Vec<Value> = serde_json::from_str(&text).expect("a list");
        notes
            .into_iter()
            .map(|n| {
                (
                    n["output"]["name"].as_str().expect("a name").to_owned(),
                    n["output"]["route"].as_str().map(str::to_owned),
                    n["was"].clone(),
                )
            })
            .collect()
    }

    fn write_notes(&self, notes: &Value) {
        fs::create_dir_all(self.path("clock")).expect("made");
        self.write("clock/sound.json", &notes.to_string());
    }

    /// How loud each chime was started.
    fn chimes(&self) -> Vec<f64> {
        self.read("pw-play.calls")
            .lines()
            .map(|l| {
                let args: Vec<String> = serde_json::from_str(l).expect("arguments");
                args[1].parse().expect("a volume")
            })
            .collect()
    }

    fn sets(&self) -> usize {
        self.read("wpctl.calls").matches("\"set-").count()
    }

    fn wait(&self, what: &str, is: impl Fn(&Computer) -> bool) {
        self.wait_for(Duration::from_secs(8), what, is);
    }

    fn wait_for(&self, most: Duration, what: &str, is: impl Fn(&Computer) -> bool) {
        let end = Instant::now() + most;
        while !is(self) {
            assert!(
                Instant::now() < end,
                "waited for: {what}\n{}{}speakers {}, headphones {}, screen {}\nnotes {:?}",
                self.read("wpctl.calls"),
                self.read("pw-play.calls"),
                self.level(""),
                self.level(".headphones"),
                self.level(".61"),
                self.notes(),
            );
            sleep(Duration::from_millis(20));
        }
    }
}

/// The stand-ins linked into `dir`.
fn tools(dir: &Path) -> Tools {
    Tools {
        play: dir.join("pw-play"),
        ctl: dir.join("wpctl"),
        dump: dir.join("pw-dump"),
        chime: PathBuf::from(CHIME),
    }
}

fn level(percent: u8, muted: bool) -> Value {
    json!({"percent": percent, "muted": muted})
}

fn seconds_ago(s: u64) -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
        - s
}

fn note(name: &str, route: Option<&str>, was: Value, at: u64) -> Value {
    json!({
        "output": {"name": name, "route": route},
        "was": was,
        "to": level(50, false),
        "at": at,
    })
}

#[test]
fn an_alarm_turns_a_muted_sound_up_and_puts_it_back() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    c.wait("the first chime", |c| !c.chimes().is_empty());
    assert_eq!(
        c.notes(),
        [(
            "alsa_output.analog".to_owned(),
            Some(SPEAKERS.to_owned()),
            level(40, true)
        )],
        "what it was is written down, for the port that plays"
    );
    let first: Vec<String> =
        serde_json::from_str(c.read("pw-play.calls").lines().next().expect("a chime"))
            .expect("arguments");
    assert_eq!(
        first,
        ["--volume", "0.063", "-P", NOT_REMEMBERED, CHIME],
        "the sound system neither gives the chime a level it remembers nor remembers it"
    );
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// Stopped while it rings, as at logging out: the level is put back, and the note stays for the
/// next start, in case the sound system had no time to write the level down.
#[test]
fn a_low_sound_too_and_also_when_the_ringer_is_stopped() {
    let c = Computer::new("0.10", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    drop(sound);
    assert_eq!(c.level(""), "0.10");
    assert!(c.note(), "kept for the next start");
    let next = c.ringer();
    c.wait("the next start finds it as it was", |c| !c.note());
    assert_eq!(c.level(""), "0.10");
    drop(next);
}

#[test]
fn a_sound_that_is_heard_is_left_alone() {
    let c = Computer::new("0.35", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the first chime", |c| !c.chimes().is_empty());
    drop(sound);
    assert_eq!(c.level(""), "0.35");
    assert_eq!(c.sets(), 0, "nothing was set");
    assert!(!c.note());
}

#[test]
fn a_timer_changes_nothing() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Timer);
    c.wait("the first chime", |c| !c.chimes().is_empty());
    drop(sound);
    assert_eq!(c.level(""), "0.40 muted");
    assert_eq!(c.sets(), 0, "nothing was set");
}

#[test]
fn when_the_alarm_stops_and_a_timer_goes_on_the_level_is_back() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Timer);
    c.wait("the timer's chime", |c| c.chimes().len() == 1);
    sound.want(Want::Alarm(2));
    c.wait("the alarm's chime", |c| c.chimes().len() == 2);
    assert_eq!(c.level(""), "0.50");
    assert!(c.chimes()[1] < 0.07, "the alarm begins quietly");
    sound.want(Want::Timer);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// The first alarm is muted again while it rings. The next one is turned up all the same; and
/// when that one is answered while the first rings on, nothing changes.
#[test]
fn a_later_alarm_is_turned_up_again_and_an_answered_one_changes_nothing() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(3));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    c.wait("the first chime", |c| c.chimes().len() == 1);
    c.set_level("", "0.50", true);
    c.wait("the next chime", |c| c.chimes().len() == 2);
    assert_eq!(c.level(""), "0.50 muted", "the person's mute stays");
    sound.want(Want::Alarm(5));
    c.wait("the second alarm is heard", |c| c.level("") == "0.50");
    c.wait("its first chime", |c| c.chimes().len() == 3);
    assert!(c.chimes()[2] < 0.07, "the second alarm begins quietly");
    c.set_level("", "0.30", false);
    let sets = c.sets();
    sound.want(Want::Alarm(3));
    c.wait("the next chime", |c| c.chimes().len() == 4);
    assert_eq!(
        c.level(""),
        "0.30",
        "the first alarm rings on as the person left it"
    );
    assert_eq!(c.sets(), sets);
    assert!(c.chimes()[3] > c.chimes()[2], "and goes on growing");
    drop(sound);
}

#[test]
fn what_someone_changed_while_it_rang_stays() {
    for (volume, muted, stays) in [("0.55", false, "0.55"), ("0.50", true, "0.50 muted")] {
        let c = Computer::new("0.20", false);
        let sound = c.ringer();
        sound.want(Want::Alarm(1));
        c.wait("the sound is up", |c| c.level("") == "0.50");
        c.wait("the first chime", |c| !c.chimes().is_empty());
        c.set_level("", volume, muted);
        c.wait("the next chime", |c| c.chimes().len() == 2);
        assert_eq!(c.level(""), stays, "it isn't turned up again");
        drop(sound);
        assert_eq!(c.level(""), stays);
        assert!(!c.note(), "nothing to look at again");
    }
}

/// Some sound cards know only steps, so 50% reads as 51% or 48%. Nobody changed it.
#[test]
fn a_level_that_the_sound_card_rounds_is_put_back() {
    for rounded in ["0.51", "0.48"] {
        let c = Computer::new("0.20", false);
        let sound = c.ringer();
        sound.want(Want::Alarm(1));
        c.wait("the sound is up", |c| c.level("") == "0.50" && c.note());
        c.wait("the first chime", |c| !c.chimes().is_empty());
        c.write("wpctl.volume", rounded);
        drop(sound);
        assert_eq!(c.level(""), "0.20", "{rounded}");
    }
}

/// The alarm comes right after the computer starts.
#[test]
fn a_sound_system_that_starts_late_is_turned_up_too() {
    let c = Computer::new("0.40", true);
    c.write("wpctl.down", "");
    c.write("pw-play.fails", "");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("a chime that failed", |c| !c.chimes().is_empty());
    assert_eq!(c.level(""), "0.40 muted");
    c.remove("wpctl.down");
    c.remove("pw-play.fails");
    c.wait("the sound is up", |c| c.level("") == "0.50");
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// A card that refuses a change: it is asked again before each chime, and put back when it
/// takes changes again.
#[test]
fn a_level_that_cant_be_set_is_tried_again_up_and_back() {
    let c = Computer::new("0.40", true);
    c.write("wpctl.stuck", "");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("two chimes", |c| c.chimes().len() == 2);
    assert_eq!(c.level(""), "0.40 muted");
    assert!(c.sets() >= 4, "asked again: {}", c.read("wpctl.calls"));
    assert_eq!(c.notes().len(), 1, "noted before it was asked, once");
    // Taken away while a chime plays: a change is made before a chime, in two steps.
    let n = c.chimes().len();
    c.wait("another chime", |c| c.chimes().len() > n);
    c.remove("wpctl.stuck");
    c.wait("the sound is up", |c| c.level("") == "0.50");
    assert_eq!(
        c.notes()[0].2,
        level(40, true),
        "what it was at first counts"
    );
    c.write("wpctl.stuck", "");
    sound.want(Want::Nothing);
    c.wait("it was asked", |c| {
        c.read("wpctl.calls").contains(r#"["set-mute", "57", "1"]"#)
    });
    assert_eq!(c.level(""), "0.50");
    assert!(c.note(), "kept while it can't be put back");
    c.remove("wpctl.stuck");
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// A raise is two steps, and the card takes the volume and not the mute: the ringer doesn't take
/// what it did itself for someone else's level, and finishes it when it can.
#[test]
fn a_raise_that_took_halfway_is_finished_and_put_back() {
    let c = Computer::new("0.40", true);
    c.write("wpctl.stuck", "set-mute");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("two chimes", |c| c.chimes().len() == 2);
    assert_eq!(
        c.level(""),
        "0.50 muted",
        "the volume took and the mute didn't"
    );
    let n = c.chimes().len();
    c.wait("another chime", |c| c.chimes().len() > n);
    c.remove("wpctl.stuck");
    c.wait("the sound is up", |c| c.level("") == "0.50");
    assert_eq!(
        c.notes()[0].2,
        level(40, true),
        "what it was at first counts"
    );
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// Putting back is two steps too, and the card takes the volume and not the mute: the level
/// stays noted until the mute takes as well.
#[test]
fn a_level_put_back_halfway_is_finished() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    c.write("wpctl.stuck", "set-mute");
    sound.want(Want::Nothing);
    c.wait("halfway", |c| c.level("") == "0.40");
    assert!(c.note(), "kept until it is all back");
    c.remove("wpctl.stuck");
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// A raise takes halfway and is read back so; the next one takes all of it, and reading that back
/// fails: what it asked for is what the level is put back from.
#[test]
fn a_raise_that_cant_be_read_back_is_put_back() {
    let c = Computer::new("0.40", true);
    c.write("wpctl.stuck", "set-mute");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("two chimes", |c| c.chimes().len() == 2);
    assert_eq!(
        c.level(""),
        "0.50 muted",
        "the volume took and the mute didn't"
    );
    c.write("wpctl.unread", "");
    c.remove("wpctl.stuck");
    c.wait("the sound is up", |c| c.level("") == "0.50");
    // A chime begins once the raise was read back.
    let n = c.chimes().len();
    c.wait("the chime after it", |c| c.chimes().len() > n);
    c.remove("wpctl.unread");
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// The first raise takes halfway and isn't read back, as when the time for it runs out between
/// the two steps: the next chime finds the ringer's own doing, and what it was at first counts.
#[test]
fn a_raise_that_took_halfway_unseen_keeps_what_it_was() {
    let c = Computer::new("0.40", true);
    c.write("wpctl.stuck", "set-mute");
    c.write("wpctl.unread", "");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("two chimes", |c| c.chimes().len() == 2);
    assert_eq!(
        c.level(""),
        "0.50 muted",
        "the volume took and the mute didn't"
    );
    assert_eq!(
        c.notes()[0].2,
        level(40, true),
        "what it was at first counts"
    );
    c.remove("wpctl.stuck");
    c.remove("wpctl.unread");
    c.wait("the sound is up", |c| c.level("") == "0.50");
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
}

/// The sound system puts back the level it remembered right after it was turned up, as it may
/// at signing in: once, it is turned up again. A person who turns it down after that keeps it.
#[test]
fn a_level_the_sound_system_puts_back_at_once_is_turned_up_once_more() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    // Each chime begins once the level is seen to: changes are made between chimes.
    c.wait("the first chime", |c| c.chimes().len() == 1);
    assert_eq!(c.level(""), "0.50");
    c.set_level("", "0.40", true);
    c.wait("the next chime", |c| c.chimes().len() == 2);
    assert_eq!(c.level(""), "0.50", "up again");
    c.set_level("", "0.40", true);
    c.wait_for(Duration::from_secs(12), "two more chimes", |c| {
        c.chimes().len() == 4
    });
    assert_eq!(c.level(""), "0.40 muted");
    drop(sound);
    assert_eq!(c.level(""), "0.40 muted");
}

/// The screen takes over while it rings, already loud enough: the speakers are put back at once.
#[test]
fn an_output_left_while_it_rings_is_put_back_at_once() {
    let c = Computer::new("0.40", true);
    c.set_level(".61", "0.50", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    c.wait("the first chime", |c| c.chimes().len() == 1);
    c.write("wpctl.default", "61");
    c.wait("the speakers are back", |c| c.level("") == "0.40 muted");
    c.wait("the next chime", |c| c.chimes().len() == 2);
    assert_eq!(c.level(".61"), "0.50", "the screen is left alone");
    drop(sound);
    assert!(!c.note());
}

/// Or the screen takes over before the next chime: the speakers are put back at the end.
#[test]
fn the_output_that_was_turned_up_is_the_one_put_back() {
    let c = Computer::new("0.40", true);
    c.set_level(".61", "0.50", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    c.write("wpctl.default", "61");
    drop(sound);
    assert_eq!(c.level(""), "0.40 muted");
    assert_eq!(c.level(".61"), "0.50", "the screen is left alone");
}

/// The screen's sound was muted for the night when it takes over.
#[test]
fn an_output_that_takes_over_is_turned_up_too() {
    let c = Computer::new("0.80", false);
    c.set_level(".61", "0.60", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the first chime", |c| !c.chimes().is_empty());
    c.write("wpctl.default", "61");
    c.wait("the screen is up", |c| c.level(".61") == "0.50");
    drop(sound);
    assert_eq!(c.level(".61"), "0.60 muted");
    assert_eq!(c.level(""), "0.80");
}

/// The headphones are taken off, and the speakers of the same card were muted for the night.
#[test]
fn headphones_taken_off_turn_up_the_muted_speakers() {
    let c = Computer::new("0.40", true);
    c.headphones(true);
    c.set_level(".headphones", "0.70", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the first chime", |c| !c.chimes().is_empty());
    assert_eq!(c.sets(), 0, "the headphones are heard");
    c.headphones(false);
    c.wait("the speakers are up", |c| c.level("") == "0.50");
    assert_eq!(
        c.notes(),
        [(
            "alsa_output.analog".to_owned(),
            Some(SPEAKERS.to_owned()),
            level(40, true)
        )]
    );
    sound.want(Want::Nothing);
    c.wait("they are as they were", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
    assert_eq!(c.level(".headphones"), "0.70");
}

/// Headphones are put in while it rings: the speakers' level can't be put back while their port
/// doesn't play. It is when the headphones are taken off.
#[test]
fn headphones_put_in_keep_the_speakers_noted_until_they_play_again() {
    let c = Computer::new("0.40", true);
    c.set_level(".headphones", "0.70", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the speakers are up", |c| c.level("") == "0.50");
    c.wait("the first chime", |c| c.chimes().len() == 1);
    c.headphones(true);
    c.wait("the next chime", |c| c.chimes().len() == 2);
    sound.want(Want::Nothing);
    sleep(Duration::from_secs(1));
    assert_eq!(
        c.level(".headphones"),
        "0.70",
        "the headphones are left alone"
    );
    assert_eq!(c.level(""), "0.50", "the speakers don't play now");
    assert_eq!(c.notes().len(), 1);
    c.headphones(false);
    c.wait("the speakers are as they were", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
    drop(sound);
}

/// The speakers are turned up while pw-dump doesn't answer, so their note doesn't know its port.
/// It learns it at the next chime: headphones put in before the end are left alone, though they
/// are at the level the speakers were turned up to, and the speakers are put back when they play
/// again.
#[test]
fn a_note_made_without_its_port_learns_it() {
    let speakers = |route: Option<&str>| {
        vec![(
            "alsa_output.analog".to_owned(),
            route.map(str::to_owned),
            level(40, true),
        )]
    };
    let c = Computer::new("0.40", true);
    c.set_level(".headphones", "0.50", false);
    c.write("pw-dump.fails", "");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the speakers are up", |c| c.level("") == "0.50");
    c.wait("the first chime", |c| c.chimes().len() == 1);
    assert_eq!(c.notes(), speakers(None), "the port isn't known");
    c.remove("pw-dump.fails");
    c.wait("the next chime", |c| c.chimes().len() == 2);
    c.headphones(true);
    c.wait("the chime after it", |c| c.chimes().len() == 3);
    sound.want(Want::Nothing);
    sleep(Duration::from_secs(1));
    assert_eq!(
        c.level(".headphones"),
        "0.50",
        "the headphones are left alone"
    );
    assert_eq!(c.level(""), "0.50", "the speakers don't play now");
    assert_eq!(c.notes(), speakers(Some(SPEAKERS)), "the port is learned");
    c.headphones(false);
    c.wait("the speakers are as they were", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
    drop(sound);
}

/// The screen is unplugged and plugged in again while it rings: it has another number then, and
/// the sound system gives it the level it remembers for it, the one it was turned up to.
#[test]
fn an_output_that_comes_back_under_another_number_is_put_back() {
    let c = Computer::new("0.80", false);
    c.write("wpctl.default", "61");
    c.set_level(".61", "0.30", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the screen is up", |c| c.level(".61") == "0.50");
    c.wait("the first chime", |c| c.chimes().len() == 1);
    c.write("wpctl.default", "71");
    c.wait("the next chime", |c| c.chimes().len() == 2);
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| {
        c.level(".61") == "0.30 muted" && !c.note()
    });
    assert!(
        c.read("wpctl.calls").contains(r#"["set-mute", "71", "1"]"#),
        "{}",
        c.read("wpctl.calls")
    );
}

/// What was turned up last time is gone: it stays noted, and the next alarm is heard.
#[test]
fn an_output_that_is_gone_doesnt_keep_the_next_alarm_silent() {
    let c = Computer::new("0.40", true);
    c.write_notes(&json!([note(
        "alsa_output.usb",
        None,
        level(20, false),
        seconds_ago(60)
    )]));
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    sound.want(Want::Nothing);
    c.wait("it is as it was", |c| c.level("") == "0.40 muted");
    c.wait("only the one that is gone is left", |c| {
        c.notes().iter().map(|n| n.0.as_str()).collect::<Vec<_>>() == ["alsa_output.usb"]
    });
    drop(sound);
}

#[test]
fn a_level_left_by_a_crash_is_put_back() {
    let c = Computer::new("0.50", false);
    c.write_notes(&json!([note(
        "alsa_output.analog",
        Some(SPEAKERS),
        level(40, true),
        seconds_ago(60)
    )]));
    // The sound system starts a little after the ringer.
    c.write("wpctl.down", "");
    let sound = c.ringer();
    c.wait("it was asked", |c| !c.read("wpctl.calls").is_empty());
    assert!(c.note(), "and the note is kept while it doesn't answer");
    c.remove("wpctl.down");
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
    drop(sound);
}

/// A note from yesterday isn't the ringer's any more; nine are too many.
#[test]
fn an_old_note_is_dropped_and_no_more_than_eight_are_kept() {
    let c = Computer::new("0.50", false);
    c.write_notes(&json!([note(
        "alsa_output.analog",
        Some(SPEAKERS),
        level(40, true),
        seconds_ago(25 * 60 * 60)
    )]));
    let sound = c.ringer();
    c.wait("it is dropped", |c| !c.note());
    assert_eq!(c.level(""), "0.50", "and not put back");
    drop(sound);

    let gone: Vec<Value> = (0..8)
        .map(|i| {
            note(
                &format!("alsa_output.gone{i}"),
                None,
                level(20, false),
                seconds_ago(60),
            )
        })
        .collect();
    c.write_notes(&Value::Array(gone));
    c.set_level("", "0.40", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    let names: Vec<String> = c.notes().into_iter().map(|n| n.0).collect();
    assert_eq!(names.len(), 8, "{names:?}");
    assert_eq!(names[0], "alsa_output.gone1", "the oldest is dropped");
    assert_eq!(names[7], "alsa_output.analog");
    drop(sound);
}

/// And when the alarm is still due after the crash, what it was before is what counts.
#[test]
fn ringing_again_after_a_crash_remembers_the_first_level() {
    let c = Computer::new("0.40", true);
    // A ringer in a process of its own, killed as by `kill -9`: it never puts it back.
    let mut first = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", "a_ringer_to_kill", "--ignored"])
        .env(TO_KILL, c.0.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("started");
    c.wait("the sound is up", |c| c.level("") == "0.50" && c.note());
    first.kill().expect("killed");
    first.wait().expect("ended");
    let again = c.ringer();
    again.want(Want::Alarm(1));
    c.wait("it went down and up again", |c| {
        c.read("wpctl.calls").matches("set-volume").count() >= 3
    });
    c.wait("the sound is up", |c| c.level("") == "0.50" && c.note());
    drop(again);
    assert_eq!(c.level(""), "0.40 muted");
}

/// Where `a_ringer_to_kill` finds its computer.
const TO_KILL: &str = "PIKKO_RINGER_TO_KILL";

/// Started by `ringing_again_after_a_crash_remembers_the_first_level`, which kills it.
#[test]
#[ignore = "a ringer for another test to kill"]
fn a_ringer_to_kill() {
    let Some(dir) = std::env::var_os(TO_KILL).map(PathBuf::from) else {
        return;
    };
    let sound = Sound::start(tools(&dir), dir.join("clock"));
    sound.want(Want::Alarm(1));
    sleep(Duration::from_secs(120));
    drop(sound);
}

/// Put in front of the C library's fsync: a disk that doesn't answer for ten minutes.
const NO_ANSWER: &str = "#include <unistd.h>
int fsync(int fd) { (void)fd; sleep(600); return 0; }
";

/// Where `a_ringer_on_a_disk_that_doesnt_answer` finds its computer.
const ON_NO_DISK: &str = "PIKKO_RINGER_ON_NO_DISK";

/// A process the test started, ended with the test, also when the test fails.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The disk doesn't answer, so the note can't be written: the alarm is heard a moment later all
/// the same, Stop puts the level back, and the ringer ends without waiting for the disk.
#[test]
fn a_disk_that_doesnt_answer_keeps_no_alarm_quiet() {
    let c = Computer::new("0.40", true);
    c.write("no-answer.c", NO_ANSWER);
    let made = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .arg(c.path("no-answer.so"))
        .arg(c.path("no-answer.c"))
        .status()
        .expect("cc");
    assert!(made.success(), "the C library's fsync can be stood in for");
    let began = Instant::now();
    let mut ringer = Started(
        Command::new(std::env::current_exe().expect("this program"))
            .args([
                "--exact",
                "a_ringer_on_a_disk_that_doesnt_answer",
                "--ignored",
            ])
            .env(ON_NO_DISK, c.0.path())
            .env("LD_PRELOAD", c.path("no-answer.so"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("started"),
    );
    c.wait("the sound is up", |c| c.level("") == "0.50");
    // A second for the note, and the stand-ins.
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
    assert!(!c.note(), "the disk doesn't answer");
    c.wait("the first chime", |c| !c.chimes().is_empty());
    c.write("stop", "");
    c.wait_for(Duration::from_secs(2), "Stop puts it back", |c| {
        c.level("") == "0.40 muted"
    });
    c.write("end", "");
    let ending = Instant::now();
    while ringer.0.try_wait().expect("a process").is_none() {
        assert!(
            ending.elapsed() < Duration::from_secs(5),
            "the ringer ends without the disk"
        );
        sleep(Duration::from_millis(20));
    }
}

/// Started by `a_disk_that_doesnt_answer_keeps_no_alarm_quiet`, whose fsync never ends: an alarm
/// rings until "stop" is written beside the stand-ins, and the ringer ends when "end" is.
#[test]
#[ignore = "a ringer for another test, on a disk that doesn't answer"]
fn a_ringer_on_a_disk_that_doesnt_answer() {
    let Some(dir) = std::env::var_os(ON_NO_DISK).map(PathBuf::from) else {
        return;
    };
    let when = |name: &str| {
        let end = Instant::now() + Duration::from_secs(60);
        while !dir.join(name).exists() && Instant::now() < end {
            sleep(Duration::from_millis(5));
        }
    };
    let sound = Sound::start(tools(&dir), dir.join("clock"));
    sound.want(Want::Alarm(1));
    when("stop");
    sound.want(Want::Nothing);
    when("end");
    drop(sound);
}

/// Some cards know only steps and make 50% into 47%: what the card made of it is what the
/// ringer set.
#[test]
fn a_raise_the_card_rounds_is_put_back() {
    let c = Computer::new("0.20", false);
    c.write("wpctl.rounds", "0.47");
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.47" && c.note());
    drop(sound);
    assert_eq!(c.level(""), "0.20");
}

/// A level above 100% is put back as it was, not to 100%.
#[test]
fn a_level_above_all_of_it_is_put_back() {
    let c = Computer::new("1.20", true);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the sound is up", |c| c.level("") == "0.50");
    drop(sound);
    assert_eq!(c.level(""), "1.20 muted");
}

/// A port or a sign-in brings back the level the sound system stored a moment later: a level
/// that isn't the one the ringer set is looked at once more before it counts as someone else's.
#[test]
fn a_level_seen_in_passing_isnt_taken_for_someone_elses() {
    let c = Computer::new("0.40", true);
    c.write_notes(&json!([note(
        "alsa_output.analog",
        Some(SPEAKERS),
        level(40, true),
        seconds_ago(60)
    )]));
    let sound = c.ringer();
    c.wait("it was looked at", |c| {
        c.read("wpctl.calls").contains("get-volume")
    });
    sleep(Duration::from_millis(500));
    c.set_level("", "0.50", false);
    c.wait("it is as it was", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
    drop(sound);
}

#[test]
fn it_grows_and_stops_at_once() {
    let c = Computer::new("0.80", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the second chime", |c| c.chimes().len() == 2);
    let chimes = c.chimes();
    assert!((chimes[0] - 0.063).abs() < 0.002, "{chimes:?}");
    assert!(chimes[1] > chimes[0] * 1.2, "{chimes:?}");
    let began = Instant::now();
    drop(sound);
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "the chime isn't played to its end"
    );
}

#[test]
fn a_player_that_hangs_is_stopped() {
    let c = Computer::new("0.80", false);
    c.write("pw-play.hangs", "");
    let sound = c.ringer();
    sound.want(Want::Timer);
    c.wait("the first chime", |c| c.chimes().len() == 1);
    let began = Instant::now();
    c.wait_for(Duration::from_secs(10), "the next chime", |c| {
        c.chimes().len() == 2
    });
    assert!(
        began.elapsed() > Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    drop(sound);
}

#[test]
fn without_a_sound_card_it_tries_once_a_second() {
    let c = Computer::new("0.80", false);
    c.write("pw-play.fails", "");
    let sound = c.ringer();
    sound.want(Want::Timer);
    sleep(Duration::from_millis(2500));
    drop(sound);
    let n = c.chimes().len();
    assert!((2..=3).contains(&n), "{n} in two and a half seconds");
}

#[test]
fn hear_it_plays_the_chime_once_as_an_alarm_is_heard() {
    let c = Computer::new("0.40", true);
    let sound = c.ringer();
    sound.want(Want::Sample);
    c.wait("the sound is up", |c| c.level("") == "0.50");
    c.wait("the chime", |c| c.chimes() == [1.0]);
    // The ringer says what rings after every look, also while it plays.
    sound.want(Want::Nothing);
    sound.want(Want::Sample);
    c.wait("it ends by itself", |c| {
        c.level("") == "0.40 muted" && !c.note()
    });
    assert_eq!(c.chimes(), [1.0], "once");
    sound.want(Want::Sample);
    c.wait("and again, when asked again", |c| c.chimes().len() == 2);
}

#[test]
fn hear_it_never_gets_in_the_way_of_what_rings() {
    let c = Computer::new("0.60", false);
    let sound = c.ringer();
    sound.want(Want::Alarm(1));
    c.wait("the first chime", |c| !c.chimes().is_empty());
    sound.want(Want::Sample);
    c.wait("the second chime", |c| c.chimes().len() == 2);
    let chimes = c.chimes();
    assert!(
        chimes.iter().all(|gain| *gain < 0.2),
        "the alarm's: {chimes:?}"
    );
    // The other way round, the alarm doesn't wait for the sample to end.
    sound.want(Want::Nothing);
    sound.want(Want::Sample);
    c.wait("the sample", |c| c.chimes().last() == Some(&1.0));
    let sampled = Instant::now();
    sound.want(Want::Alarm(1));
    c.wait("the alarm's chime", |c| {
        c.chimes().last().is_some_and(|gain| *gain < 0.1)
    });
    assert!(sampled.elapsed() < Duration::from_secs(2));
}
