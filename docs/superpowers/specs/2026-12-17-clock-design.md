# Clock, and the part that makes things ring: design

Status: approved by the founder on 17 December 2026 (Clock as A). The ringing part is built first, the window after it. Issue [#75](https://github.com/plutos-operating-system/plutos-os/issues/75).
Drawings: [Clock](2026-12-17-clock/clock.png), [changing an alarm](2026-12-17-clock/change.png), [stopwatch and world clock](2026-12-17-clock/other-pages.png), [ringing while you use the computer](2026-12-17-clock/ringing.png), [two at once](2026-12-17-clock/ringing-two.png), [ringing on the lock screen](2026-12-17-clock/ringing-locked.png). The other two ways, drawn before: [B, on the home screen](2026-12-17-clock/option-b.png), [C, four pages](2026-12-17-clock/option-c.png).

## Why

Plutos has no way to set an alarm or a timer, and the lock screen already says "Alarms, timers and weather are coming." Calendar ([#74](https://github.com/plutos-operating-system/plutos-os/issues/74)) needs the same missing piece: something that rings when no window is open. This builds it once.

**Decided by the founder, 17 December 2026:** Clock comes first, then Calendar, and each app gets a short design before it is built. Clock is way A below, one quiet page. What it does comes from issue #75. The rest is my call, approved with the design; the calls most worth a second look are listed at the end.

**The first version was turned down.** It was a dark window with four tabs, and the founder said it isn't good. This one follows the clean look they approved the same day: a white page, thin lines, one blue button. How Clock looks and is used is new. How an alarm manages to ring on time is the same.

**Every app follows the founder's design canvas.** They asked for that after the approval, so the drawings were made again with the canvas's own parts: the top of the window, rows, switches, buttons, the bar at the top of the screen and the lock screen. What Clock does didn't change.

## What an alarm runs into today

Checked in the code on `main` (f468d3e3).

| Today | So |
|---|---|
| While the screen is locked, every notification goes to the history without a sound, and unlocking doesn't show it. Focus, presenting and slideshows hold them back too (`desktop/shell-core/src/notify.rs`) | Nothing in Clock can rely on notifications, not even "you missed an alarm" |
| The computer goes to sleep by itself after 30 idle minutes plugged in, 10 on battery (`desktop/shell/src/services/sleep_timer.rs`) | An alarm set at bedtime would never ring |
| The usual way to hold off sleep, a logind idle inhibitor, also keeps the screen on and unlocked (`desktop/shell/src/services/idle.rs`) | Clock needs a narrower way |
| An app's process ends when its window closes | The ringing has to live outside the app |
| The lock screen is a program of its own, and is never sent notification text | It gets a smaller message of its own: what kind, and when |

## Goals

1. An alarm or a timer rings on time with no window open, on a locked screen, and after a restart once you have signed in.
2. One press stops or snoozes it: on the desktop or the lock screen, with the mouse or only the keyboard.
3. Clock never promises a ring that can't happen. It says so where the alarm is set.
4. Nothing leaves the computer, and everything works offline.
5. It stays light: under 10 MB for the ringing part, under 100 MB for the window, like every app.
6. It looks like it belongs to the home screen, and shows nothing that isn't needed now.

**It has failed if** an alarm is silent without a word, if something rings and can't be stopped, if one bad file can take the desktop down, or if clean means people can't find how to set an alarm.

## Not included

- Waking a computer that is asleep or switched off. The issue leaves it out, and Clock says so.
- Ringing when you aren't signed in, or while someone else is using the computer. Clock says this too, and tells you afterwards what you missed.
- Choosing your own sound, alarms on the phone, or a timer in the menu bar or in the list of jobs.
- Ringing from the speakers while headphones are plugged in. It plays where sound plays now.

## What people see

### Clock

The top of the window is the one every app gets: the icon and the name, then the pages **Alarms**, **Stopwatch** and **World clock**, then the three window buttons. Below it is one white page. From top to bottom:

- **The time now,** large, and one sentence about the next alarm.
- **Running timers.** The name, when it is ready, how much is left and a thin line, with Pause and Stop.
- **Every alarm.** The time, the name, the days and a switch. A click opens it in its place: the time, the name, the days (none means once), Save, "Hear it" and Delete. While one is open, the line at the bottom steps aside, so there is one blue button.
- **"New alarm" and "New timer"** open the same way. A timer offers 1, 5, 10, 15, 30 and 60 minutes, or your own up to 24 hours, with a name.
- **A line to type in.** "Wake me at 8 tomorrow", "yoga on Saturdays at 8:30", "10 minutes for rice". It works on this computer, without a model and with the assistant off. The new alarm shows at once, with Undo. If the sentence isn't understood, Clock says so with an example and keeps what was typed. It never guesses.

**Stopwatch** has Start, Stop, Lap and Reset. It keeps counting while the window is closed.

**World clock** has the time here, then your cities: the time there, the day when it differs, and "5 hours 30 minutes behind you". The line at the bottom adds a city.

Times follow the 12 or 24 hour setting. An hour typed without am or pm means that hour on a 24-hour clock. With 12-hour time it means whichever of the two comes next, and after "wake me" always the morning. Deleting an alarm, a timer or a city offers Undo. An app menu has the three pages, New alarm and New timer.

**The sentence under the time** always says whether the next alarm can ring, and follows what is true at that moment:

| When | The sentence |
|---|---|
| A laptop that sleeps when the lid closes | "Next alarm in 9 hours 12 minutes. Keep the lid open." |
| Any other computer | "Next alarm in 9 hours 12 minutes." |
| On battery, and the alarm is more than an hour away | A coral dot and "Plug this computer in, or it may be asleep at 7:00." |
| No alarm is on | "No alarm is on." |
| The ringing part doesn't answer | A coral dot and "Alarms aren't working right now.", with "Try again" |

An open alarm adds "Rings while you're signed in, even when the screen is locked." The words come from the ringing part, so Clock and the assistant always say the same.

### When something rings

- **While you use the computer,** a white bar at the top of the main screen, over everything, full-screen windows too. It has the shape of the bar that shows when the assistant works: the name, the time, "Snooze 10 minutes" and a blue "Stop". A timer has "Add a minute" in place of Snooze.
  - Focus, quiet hours, presenting and slideshows don't hold it back: the person set it for that moment. While presenting or in a slideshow it leaves the name out.
  - It never takes the keyboard from what is being typed. Super+P puts the keyboard in it, with Stop chosen. That key goes to the card about a new screen today; while something rings, it goes to the alarm first. A screen reader says the alarm and that key.
  - Nothing covers it, and it covers nothing that matters: it goes below the assistant's bar and stays there when the bar goes, the question about a restart waits until it is answered, and on a small screen notifications go below it.
  - The assistant can't press it. It joins the list of protected ones (`desktop/shell-core/src/protected.rs`), which a new one isn't on by itself.
- **On the lock screen,** the whole screen turns Plutos blue. The wallpaper's planet, low at the right, rises while the sound grows. There is the time, a large "Stop" and "Snooze 10 minutes", and never the name. A timer says "10 minute timer" where the date is. The password field is white and as wide as the buttons. It stays in its place and keeps the keyboard, and Tab goes to Stop first, every time. The ask line and "While you slept" step aside until it is answered. With Reduce motion on, the planet is simply there.
  - The canvas has a round arrow in the password field. It isn't built here: the field is the lock screen's own and not its page's, so the arrow comes with the new lock screen.
- **The screen turns on** if it was off, and goes off again later as usual. Ringing never keeps the computer open longer: if it was about to lock, it locks first, and then the screen comes on.
- **Two at once:** on the desktop the bar becomes a card with a row for each, on the lock screen one after the other, alarms first. One sound.

### The sound

One soft chime, made by a script in the repository, so there is no licence to check. It starts quiet and grows for 30 seconds.

**An alarm is heard even when the sound is off.** If the sound is off or very low, Plutos turns it up to a middle level while the alarm rings and puts it back after, unless the person changed it meanwhile. When headphones are taken off while it rings, the speakers are turned up the same way. **A timer follows the sound setting** and always shows its card. An alarm that stays silent because the sound was off yesterday makes people oversleep.

### Staying awake

- **Plugged in:** while any alarm or timer is on, Plutos doesn't put itself to sleep. A shorter rule, such as "only the last 12 hours before it", breaks the promise: a computer left alone on Friday evening would be asleep long before Monday's alarm.
- **On battery:** only while something is due within the hour. For anything later, the sentence above says to plug it in.

The screen still turns off and locks as usual, and closing the lid or choosing Sleep still sleeps. If the ringing part doesn't answer three times in a row, the computer sleeps as it does today.

### Late and missed

| What | What happens |
|---|---|
| Up to 10 minutes late (the computer just woke, or someone just signed in) | It rings at once |
| Later than that | It doesn't ring. A quiet line says "Your 7:00 alarm didn't ring. The computer was asleep or off." |
| The clock or the time zone is set past it | It doesn't ring. The line says "Your 7:00 alarm didn't ring. The clock was moved past it." |
| The computer starts with the wrong time, and is put right a minute later | What was said about a time that is still to come is taken back, and what was stopped stays stopped. What it called too late rings then, if by the right time it is at most 10 minutes late |
| Nobody answers an alarm | It rings for 10 minutes, then the line says "You missed the 7:00 alarm." |
| Nobody answers a timer | It rings for 2 minutes, then the line says "Your 10 minute timer ended at 15:20." |
| A one-time alarm that rang or was missed | It is switched off and stays in the list |
| Snooze | 10 minutes, as often as you like. It survives a restart, and Clock shows "Snoozed until 7:10" |
| The time zone changes | An alarm follows the time on the wall. A timer counts real time |
| Summer time skips the alarm's time | It rings at the first minute after the gap |
| The alarm's time comes twice that night | It rings the first time only |
| The computer sleeps during a timer | The timer goes on, so it rings on waking if it ended in the last 10 minutes |

**The quiet line** is the same white bar, or a row in the card, without sound. It stays until "OK", on the lock screen and on the desktop, and shows the latest miss for each alarm, not one per day away. On the lock screen it sits above the password field, has the kind and the time only, and the screen stays dark.

### The assistant

"Set a timer for 10 minutes", "wake me at 7", "stop the alarm" and "what alarms do I have" also work on the home screen, with the same fixed phrases as in Clock, so they work offline.

- Setting one doesn't ask first. The answer is a row in the conversation: "7:00, Monday to Friday", the same sentence as in Clock, and "Change" and "Turn off". Change opens it in Clock.
- To take it back, say "cancel it" or use "Turn off". The assistant switches alarms off and never deletes one. The general Undo doesn't cover this: it knows a fixed list of changes and is off while locked.
- For anything the phrases don't catch, the AI model can set, cancel and stop. It never gets the list, so alarm names stay on the computer.
- **While locked** it can set, stop and snooze, but not list, since a list shows names. The lock screen's line becomes "Locked: you can ask for music, alarms and timers here. Weather is coming."

## How it is built

| Part | What it does |
|---|---|
| The rules: `desktop/apps-core/src/clock.rs` | What is due, late and next, and what a typed sentence means, with the time and the time zone passed in. No disk and no clock of its own, so tests use a pretend time |
| **`pikko-ringer`**, a new small program without GTK, beside `pikko-drafts` | Owns the alarms and timers, waits, plays the sound with `pw-play`, and answers on the session bus as `org.pikkoos.Ringer1`. Nobody else writes its file. It starts with the session and starts again if it stops. It has no network access |
| The shell | Shows the bar, turns the screen on, and asks the ringer whether it has to stay awake before it sleeps, beside the checks `sleep_timer.rs` already makes |
| `pikko-lock` | Shows the blue page and the quiet line, and passes on Stop, Snooze and OK |
| Clock: `pikko-app clock` | The window. It keeps only the stopwatch and the cities |
| agentd | `clock.*` tools that call the ringer, the way `music.play_mix` calls Music. They belong to the group that doesn't ask first, like volume |

- **One place knows the phrases.** Clock's line and the assistant hand the sentence to the ringer. If it doesn't understand it, Clock says so, and the assistant goes on to the model as it does today.
- **The file** is `~/.local/share/pikko/clock/clock.json`: private to the person, written beside and renamed into place. One that can't be read is set aside, never deleted, and Clock says so. At most 100 alarms and 20 timers, names up to 60 characters.
- **What is ringing** is published as an id, a kind and a time. A name is only given to a caller that asks for it, and the lock screen never asks.
- **Time.** It looks at the clock at least once a minute and right after the computer wakes, so a changed clock, zone or summer time is noticed. After a jump of more than a day forward, repeating alarms go on from the new time, and a one-time alarm that was skipped is said to be missed.
- **Sound that must be put back** is written down before it is changed, so a crash can't leave the computer loud.
- **If the shell is down,** the sound still plays and ends by itself.
- **Cities.** A list of Clock's own: the 5,900 cities that have 100,000 people or are a capital, each with its country, time zone and older names, so "Bombay" and "Bangalore" find the city. Where two have the same name in one country, the region is there too. A script makes it from GeoNames (CC BY 4.0, which the notices already credit for Photos). It is under 1 MB. The zone rules come from the system, so they stay right when a country changes them.
- **Colours** come only from the shared tokens. Clock uses the light ones of the home screen from the start, so it isn't drawn twice. The other apps get the clean layout in step 2 of the blue design.
- **The top of the window.** Today the compositor draws the same dark 40 px bar on every app. Clock is the first to draw the new one itself, as a part that every app can use in step 2. Nothing in Plutos does this yet, so it is tried first in the real desktop: moving, resizing, filling the screen, and the keyboard. If it doesn't hold up, Clock keeps the shared bar until step 2, and the founder sees a picture of that before it is merged.
- **Names** start with `org.pikkoos.` like everything else, and join the table in the code-rename design.
- **Calendar** later adds reminders as a third kind. Whether a reminder keeps the computer awake is for its own design.

## Approaches considered

What Clock is:

| | What | Trade-off |
|---|---|---|
| **A, picked by the founder** | One page with everything that will ring, and a line to type in | It looks and works like the home screen. With a dozen alarms you scroll |
| B | No window. You ask on the home screen, and alarms and timers stand beside your jobs | The least to learn. But there is no place to see and change every alarm, and no alarms at all for people who turn the assistant off |
| C | Four pages: Alarms, Timers, Stopwatch, World clock | Familiar from other computers. Timers and alarms are never seen together, and there is more to click |

With A, asking on the home screen works too, so A has most of B in it.

Where the ringing lives:

| | What | Trade-off |
|---|---|---|
| **A, recommended** | A small program of its own | A few MB always in use, and one more part to package. A bug or a bad calendar file can only stop alarms |
| B | Inside the desktop shell | No extra program. But the shell would later read calendar files from outside, and a crash there takes the desktop with it (three in a minute start the safe desktop) |
| C | System timers that start a helper | Nothing runs while waiting. But every alarm becomes a system file, and short timers and snooze fit badly |
| D | Inside the assistant | It has a schedule already. But it stops while the screen is locked, and people can turn the assistant off |

## Three pull requests

1. **The ringing part:** the rules, `pikko-ringer`, the sound, the card, the blue lock screen, staying awake. Nothing new to see until Clock exists.
2. **Clock,** with the line to type in and the city list.
3. **The assistant,** and asking on the lock screen.

Each is merged on its own once CI is green. Two fixes found on the way are merged already: [#87](https://github.com/plutos-operating-system/plutos-os/pull/87), and [#89](https://github.com/plutos-operating-system/plutos-os/pull/89), which brings the sleep times in Settings to life on installed computers.

## Testing

- **The rules,** with a pretend time: every choice of days, both summer-time changes, a time zone change, a clock set forward and back, late, missed, snoozed, and after a restart.
- **Typed sentences:** a table of sentences and what each means in 12 and 24 hour time, and a table of near misses that must be refused rather than guessed.
- **The real `pikko-ringer`** in Docker with a pretend sound player: rings with no window, again after `kill -9`, stops and snoozes, turns the sound up and puts it back, sets a broken file aside.
- **The lock screen:** the kind and the time show, the name is nowhere on the page, Tab reaches the buttons, the password field doesn't move, and the password still works while it rings. With Reduce motion nothing moves. A lock that was due still comes when something rings.
- **Sleep:** none while an alarm is on and it is plugged in, sleep on battery until the last hour, and the screen still turns off and locks meanwhile.
- **The assistant** can't press the card, and a request to the model never carries an alarm's name.
- **Clock:** page tests with the keyboard alone and the accessibility checks, and `t_clock.sh` in the real app, with its own window top. Memory is measured against the goals.

## Calls worth a second look

1. An alarm is heard even when the sound is off.
2. A plugged-in computer stays awake as long as any alarm or timer is on. That uses some electricity, all day for someone with a daily alarm.
3. The lock screen never shows an alarm's name.
4. Clock is white from the start, while the other apps stay dark until step 2 of the blue design.

## Left to the builder

Exact sizes and spacing, how the loudness grows, the exact list of phrases, the names of bus methods, the shape of the file, and small wording within the lines above.
