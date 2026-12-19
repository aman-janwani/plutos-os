# PAP for GTK apps: what GTK offers today, and which route to take

Status: **route C approved by the founder** · 17 December 2026
Answers: plan Question 5 and Task 41, step 1 (`docs/superpowers/plans/2026-12-15-plutos-agent-protocol.md`).

## The short answer

- GTK 4 has an AccessKit backend, in Ubuntu 26.04's version and in GTK's main
  branch. **Ubuntu builds GTK without it**, so no app on Ubuntu can use it.
- Even when it is built in, GTK on Linux picks AT-SPI first. AccessKit runs
  only when `GTK_A11Y=accesskit` is set.
- On Linux, GTK always creates AccessKit's "unix" adapter, on Wayland and X11
  alike. That adapter speaks AT-SPI over D-Bus and is never told which window
  it belongs to. There is no Wayland adapter to choose.
- GTK's developers have no plan on record to change the Linux default.
- **Recommendation: neither of the plan's two routes. Take a third one: get
  much more out of the accessibility tree GTK apps already publish.** Keep
  `pap-accesskit` ready for the day upstream moves. Don't ship our own GTK.

## What was read

| Source | Version | How it was checked |
|---|---|---|
| Ubuntu 26.04 source package | [`gtk4` 4.22.4+ds-0ubuntu0.2](https://launchpad.net/ubuntu/+source/gtk4/4.22.4+ds-0ubuntu0.2), in resolute-updates since 12 November 2026 | Checksums match its signed `.dsc` |
| Ubuntu 26.04 built package | `libgtk-4-1` 4.22.4+ds-0ubuntu0.2, amd64 | Strings read from the library; nothing was run |
| GTK main | [commit b1bd0fe6](https://gitlab.gnome.org/GNOME/gtk/-/commit/b1bd0fe6d4faef72825064661db0b873c108ebda), 16 December 2026 (4.25.2 in development) | Source read |

## What the sources say

### The backend exists, and Ubuntu leaves it out

- The code is in `gtk/a11y/gtkaccesskitcontext.c` and `gtkaccesskitroot.c`,
  [merged in December 2024](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/8036)
  for GTK 4.18.
- The build option `accesskit` is off by default (`meson.options`). It needs
  the C library `accesskit-c` 0.18, which is written in Rust.
- Ubuntu's `debian/rules` never turns it on, and `debian/control` doesn't list
  `accesskit-c`. We found no `accesskit` or `accesskit-c` package in Ubuntu
  26.04 at all.
- The built library settles it. It holds the line GTK prints only when the
  backend is missing: `accesskit - Disabled during GTK build`.
- Flatpak apps bring their own GTK. GNOME's runtime
  [doesn't turn the option on](https://gitlab.gnome.org/GNOME/gnome-build-meta/-/blob/master/elements/sdk/gtk.bst)
  either (49, 50, 51 and master).

### How GTK picks a backend

`gtk_at_context_create` in `gtk/gtkatcontext.c` walks a fixed list: AT-SPI,
then AccessKit, then a test backend. The first that answers wins.

- `GTK_A11Y` picks one by name. Nothing can be loaded at run time: GTK 4 has
  no accessibility modules.
- If `GTK_A11Y` names a backend this GTK doesn't have, GTK warns and uses the
  **test** backend. The app then publishes nothing to anyone, screen readers
  included. So Plutos must never set `GTK_A11Y` to a new value for the whole
  session: every app with an ordinary GTK would go silent, and the helper
  would hide it whole.

### How the AccessKit adapter is chosen on Wayland

It isn't. `gtk_accesskit_root_constructed` picks at build time: Windows,
macOS, or `accesskit_unix_adapter_new` for "Wayland or X11". That function
[takes only callbacks](https://github.com/AccessKit/accesskit-c/blob/main/include/accesskit.h),
no window or surface. PAP needs the surface, because a tree belongs to one.

So replacing the `accesskit-c` library underneath GTK is not enough. GTK
itself must be patched to hand over the surface, as it already does on Windows
and macOS.

### What upstream plans

- GTK's developers said in February 2026 that they
  ["still default to the AT-SPI backend on Linux"](https://blogs.gnome.org/gtk/2026/02/06/gtk-hackfest-2026-edition/),
  use AccessKit on Windows and macOS, and are worried that nobody is moving
  GTK's AccessKit code forward.
- In May 2026 the platform planning call
  [noted](https://discourse.gnome.org/t/platform-planning-call-minutes-for-2026-05-29/35222)
  that the state of Newton (the Wayland accessibility project) is unknown
  upstream, that the AT-SPI backend has the most coverage, and that funding is
  one idea. We found no later minutes on it.
- The backend still gets small fixes. Main adds one useful thing over Ubuntu's
  version: widgets' own actions
  [show up as custom actions](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/10245).
- An [open issue](https://gitlab.gnome.org/GNOME/gtk/-/issues/8219) wants the
  accessibility code moved out of drawing. That is the code that would tie a
  tree to its picture, so a patch of ours would sit on moving ground.
- What is moving is the link between a window and its AT-SPI tree:
  - GTK 4.22, and so Ubuntu 26.04, already
    [tells the compositor](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/9495)
    which AT-SPI object is which window (`gtk_shell1.set_a11y_properties`).
  - A [shared Wayland protocol](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/merge_requests/493)
    for the same is open, with KDE, GNOME and COSMIC behind it and work for
    Qt and GTK under way.

## The routes

### A. Ship our own patched `gtk4`

Build Ubuntu's GTK with AccessKit on, patch it to pass the surface, and link
`pap-accesskit`.

- **Who gains:** GTK 4 apps installed as Ubuntu packages, and no one else. Not
  Flatpak or Snap apps, which bring their own GTK. Not GTK 3, Qt, Firefox,
  Chromium or LibreOffice.
- **Work:** large. A patch in GTK, a Rust library built offline inside a
  Debian package, and a check that every GTK 4 app still works, because the
  AccessKit backend covers less than the AT-SPI one.
- **Upkeep:** for good. Ubuntu has updated `gtk4` twice since 26.04 came out
  (June and November 2026). Each one means a merge, a build for each kind of
  processor, and a test pass.
- **Security:** the weakest of the three. Plutos's own shell, lock screen and
  greeter run on this library too. When Ubuntu publishes a fix, either ours
  outranks it and people wait for us, or theirs replaces ours and PAP goes
  away until we rebuild. We would also own every bug we add to a library
  nearly every app loads.
- **A cost for others:** an app on the PAP backend publishes nothing to AT-SPI,
  so screen readers lose it unless we keep both going.

### B. Upstream only

Send patches, and wait for Ubuntu to pick them up.

- **Who gains:** in the end everyone, Flatpak apps too.
- **Work:** small for us. Little of it is in our hands.
- **Upkeep and security:** none.
- **When:** unknown. GTK is unlikely to take a backend for one system's
  protocol, and the general one (Newton) is stalled. An Ubuntu release that
  would carry it is at least a year or two away.

### C. Make better use of what GTK apps already publish (recommended)

The helper already reads GTK apps through AT-SPI. It uses it in the slowest
way: it walks the whole tree for each read, and it acts by clicking at a
node's centre. GTK offers more, in the version people already have:

1. **Named actions, with no pointer.** AT-SPI has `Action.DoAction`,
   `EditableText.SetTextContents`, `Value` and `Component.GrabFocus`. GTK 4
   answers `DoAction` for buttons, switches, entries, expanders and any widget
   with actions of its own (`gtkatspiaction.c`). "Press Save" then lands on
   that very button, and the pointer stays where the person left it.
2. **Read once, then follow.** GTK sends a signal for each thing that changes,
   and can hand over all the objects it has published in one call
   (`org.a11y.atspi.Cache`, `gtkatspicache.c`). The first read is still a
   walk: GTK lists only objects somebody has already asked about.
3. **Stable keys for free.** Since 4.22 GTK publishes the id a developer gave
   a widget in its UI file as the `AccessibleId`. The bridge already turns
   that into a PAP key.
4. **The right window, for certain.** `pikko-labwc` can take in GTK's "this
   window is this tree" message, instead of the helper matching titles.

- **Who gains:** every app that publishes an accessibility tree: GTK 4 and
  GTK 3, as packages or as Flatpaks, Qt, LibreOffice, Firefox and Chromium.
- **Work:** medium, all in the helper, plus one small compositor patch for
  point 4. No app and no library changes.
- **Upkeep:** low. AT-SPI is the interface GTK, Qt and the browsers keep
  stable.
- **Security:** nothing new runs inside other people's apps, and Ubuntu's
  fixes arrive untouched. One thing to get right: these actions don't pass
  through the compositor, so the helper itself must check the app's `act`
  right, the lock, the rate limit and the "judged is what is done" rules
  before each one.
- **What it can't give:** a tree tied to the exact picture, app verbs with a
  risk and an undo, and the speed of a push. An AT-SPI "yes" means the app
  took the request, not that it worked, so the helper still has to look.

### Also looked at: a small library loaded into each GTK app

A preloaded library, or a GLib module, can run inside an app and talk PAP from
there. We advise against it.

- GTK has no public way to read a widget's accessible name, states or
  relations. It only has ways to set them. GTK is also linked so that a
  preloaded library can't step in between its own calls (`-Bsymbolic`). The
  library would have to know each kind of widget by hand.
- It can't reach into Flatpak or Snap apps.
- A crash in it is a crash in every app, and it would be our code in every
  app's memory.

A library that an app's **own developer** chooses to link is a different thing
and a good one: it adds the verbs, risks and undo that no toolkit can guess.
It belongs in the contributor projects, after the conformance app exists.

## Side by side

| | A. Our own GTK | B. Upstream only | C. Better use of AT-SPI |
|---|---|---|---|
| GTK 4 apps from Ubuntu | Yes | Some day | Yes |
| Flatpak apps | No | Some day | Yes |
| GTK 3, Qt, browsers, LibreOffice | No | No | Yes |
| Acts by name, pointer stays put | Yes | Some day | Yes |
| Tree tied to the exact picture | Yes | Some day | No |
| App verbs, risk and undo | Only if the app adds them | Only if the app adds them | No |
| Work | Large | Small, but not in our hands | Medium |
| Upkeep | Each Ubuntu GTK update | None | Low |
| Who fixes a GTK hole | We do, after Ubuntu | Ubuntu | Ubuntu |

## Recommendation

Take **C**, and keep **B** open beside it:

1. Change Task 41 to route C. The spec changes first: "Calling an action",
   step 6 says a node read through the AT-SPI bridge has no invoke. It would
   have one when the app offers a matching AT-SPI action, with the same rules
   as any other named action. A change that timed out is never repeated by
   input, and send, delete and spend never fall back.
2. Finish Task 40 (`pap-accesskit`) as planned. Apps that use AccessKit
   directly can link it today, and it is the piece GTK would need later.
3. Look at upstream again when GTK 4.26 comes out, and once the window-to-tree
   protocol is merged. Send a patch that gives AccessKit's Linux adapter the
   surface only if GTK's developers want one.

The gain is expected, not measured. The benchmark harness (Task 7) should run
the practice app before and after.

## What Task 41 becomes

**Files:** modify `core/pikko-input-helper/src/pikko/atspi/proxies.rs`,
`src/pap/{bridge.rs,invoke.rs}`; a patch in `os/pikko-labwc/patches/` for
point 4; the spec first, in its own commit.

**Tests:**
`bridge_press_calls_do_action_not_the_pointer`,
`bridge_set_value_uses_editable_text`,
`bridge_node_without_action_falls_back_as_today`,
`bridge_invoke_needs_act_and_an_unlocked_session`,
`bridge_action_renamed_since_judged_is_refused`,
`bridge_change_that_timed_out_is_never_clicked`,
`bridge_send_never_falls_back`,
`second_read_follows_signals_and_walks_nothing`,
`missed_signal_is_caught_by_a_fresh_walk`,
`gtk_window_is_matched_by_its_own_tree_not_its_title`, and the practice
`mail` task end to end with the pointer never moving.

## What Task 41 measured (18 December 2026)

Built on branch `pap-t41`; every number is from the rig on the home PC
(`tools/remote-test.sh --runner pikko-box`), the scripted model (no tokens),
5 runs of the practice `mail-send` task on the PAP path.

| | Clicks and typing, as the stage 1 script | Named actions (`set_value` To and Subject, `press` Send) |
|---|---|---|
| Success | 5 of 5 | 5 of 5 |
| Input that stood in for a named action | 2 point clicks a run (the script clicks the fields) | none |
| Send | `DoAction`, the pointer still | `DoAction`, the pointer still |
| Steps a minute | 267 | 357 |
| Per step: read, action, settle | 13, 47, 157 ms | 17, 12, 138 ms |
| Bytes a step | 156 | 113 |
| Helper while working | 7.6% of one core, 15.2 MB | 5.5% of one core, 14.5 MB |

- **The pointer never moved** in the live test (`t_pap_bridge_actions.sh`):
  To, Subject and Body set by `EditableText`, Send pressed by `DoAction`, the
  app saw every change and the click, and the pointer stayed at 100,100.
- **Read once, then follow:** on the practice mail window the first read
  asked the bus about 8 objects, the second about 3: the three text fields,
  which are always read afresh (typed text isn't followed). Merged into
  `pap-stage3`, Task 41's follower gave way to stage 3's own keeping (the
  founder's choice, 2026-12-18): the reader keeps what the last read saw
  and its app's events didn't name, reads everything again after lost
  events, a window resize, a switch gap (`note_gap`) and at least every
  `FULL_READ_EVERY`, and keeps Task 41's window matching, actions and
  password memory.
- **Who an app is:** a window whose process is in no app unit is unproven
  (the founder's ruling): never read and never acted on. An app started from
  a terminal runs in the terminal's unit, so it counts as the terminal's app
  and its windows are unproven. A window in a unit that calls itself another
  app id keeps the Task 24 rules: read, marked unproven, and never acted on
  in a session with decided rights. Only a window in no unit is hidden (the
  founder's ruling, 2026-12-18).
- **The right window:** GTK 4.22 in the rig tells pikko-labwc which object
  each window is (`/org/pikkoos/CcPractice/a11y/<uuid>`); the helper matches
  the window to that tree.
- **Before:** there is no before row. The same task on the base code (Task
  17's bridge, every press by input) can't run on this rig: each run gave up
  at its first step on a picture step. The stage 1 numbers (Task 8) stay the
  baseline.
- **Title bars:** with `gtk_shell1`, GTK hands its title-bar gestures to
  pikko-labwc. A double click still toggles maximize. A right click now opens
  labwc's window menu, not GTK's, and only for a real press, never over the
  lock screen or a system prompt. A middle click does nothing (GTK's own
  default).
- **The accessibility switch (R16):** a PAP read or action turns it on, and it
  goes off again 8 seconds after the last one; the next read after that
  reads everything again, since apps may say nothing while it is off.
- **Found on the way:** a GTK entry's only action is `activate`, its Enter
  key. Taken as a press, a click on a field became Enter and the caret never
  moved. A text field's `activate` is no longer a press.
