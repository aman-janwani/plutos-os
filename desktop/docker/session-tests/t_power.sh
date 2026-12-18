#!/usr/bin/env bash
# Session test: Shut down, Restart and Log out (Task 29, design 9.5.3 and
# 9.2.8), the restart toast (9.5.2) and "Pikko was updated", against
# logind's mock (with inhibitors held), PackageKit's (later, with an update
# prepared) and labwc with the shipped menus.
# - Everything asks first: "Restart now?" from the command bar (keyboard)
#   takes the keyboard; nothing is asked to close until it is answered,
#   and Esc cancels (the app that would close at once is still open).
# - Shut down from the command bar, keyboard only, with an app that
#   refuses to close (testapp.py --refuse-close): Tab and Enter answer the
#   question; nothing shows for 10 seconds; then the list ("TestApp",
#   "Firefox is downloading"; a sleep-only inhibitor isn't listed) takes
#   the keyboard, and Esc cancels: nothing powered off.
# - Shut down from the menu bar, by pointer: the question, then the list
#   (which doesn't take the keyboard); the menu bar can't answer it, the
#   dialog can't ask for another; "Shut down anyway" gives exactly one
#   PowerOff(true).
# - labwc's root menu's Log out (right-click on the desktop; W-F10 in the
#   rig) runs `pikko-shellctl log-out`: "Log out now?", then the list with
#   "Log out anyway"; asking again puts the keyboard in it, and Esc
#   cancels: no TerminateSession.
# - With an update prepared: "Update and shut down (restarts to install
#   first)" gives PackageKit's Trigger("power-off"), then Reboot(true).
# - /run/reboot-required appearing (a test path: the rig's user can't
#   write /run) shows the restart toast: "Restart to finish updating", Now
#   and Remind me, no Tonight. Now asks "Restart now?" (and the toast goes
#   away for a while); Esc cancels it. Remind me hides it, and it shows
#   again when the snooze ends (4 h, 6 s here: PIKKO_TEST_REMIND_AFTER_MS).
# - The shell's binary replaced on disk (as an upgrade does): "Pikko was
#   updated" shows once, and the shell keeps running (same PID).
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
trap 'rig_down; kill ${APP:-} ${PLAIN:-} ${INH:-} 2>/dev/null || true' EXIT

D="$PWD/desktop/session/data"
TESTAPP="$PWD/desktop/docker/rig/testapp.py"

shell_build
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-shell --bin pikko-shellctl
cargo build -q --manifest-path desktop/Cargo.toml -p rig-probe --bin rig-click
SHELLCTL="$PWD/desktop/target/debug/pikko-shellctl"
CLICK="$PWD/desktop/target/debug/rig-click"

# labwc with the shipped menus; their pikko-shellctl is the one just built.
grep -q '<item label="Log out"><action name="Execute" command="/usr/bin/pikko-shellctl log-out" /></item>' "$D/labwc/menu.xml" ||
  rig_assert_eq "missing" "pikko-shellctl log-out" "the root menu's Log out is the shell's"
LABWC_DIR="$(mktemp -d /tmp/pikko-labwc.XXXXXX)"
cp -R "$D/labwc/." "$LABWC_DIR/"
sed -i "s#command=\"/usr/bin/pikko-shellctl #command=\"$SHELLCTL #" "$LABWC_DIR/rc.xml" "$LABWC_DIR/menu.xml"

rig_up --labwc-config "$LABWC_DIR"
rig_mock_start_file "$PWD/desktop/docker/rig/logind_mock.py" org.freedesktop.login1
CALLS="$RIG_OUT/mock-logind.calls"
PKCALLS="$RIG_OUT/mock-packagekit.calls"

# Two inhibitors, held for the whole test: a download blocking shut down
# (and sleep), and music blocking sleep only.
cat >"$RIG_RUNTIME/inhibit.py" <<'PY'
import time

import dbus

bus = dbus.SystemBus()
m = dbus.Interface(bus.get_object("org.freedesktop.login1", "/org/freedesktop/login1"),
                   "org.freedesktop.login1.Manager")
held = [m.Inhibit("shutdown:sleep", "Firefox", "downloading", "block"),
        m.Inhibit("sleep", "Music", "playing", "block")]
print("held", flush=True)
time.sleep(1200)
PY
python3 "$RIG_RUNTIME/inhibit.py" >"$RIG_OUT/inhibit.log" 2>&1 &
INH=$!
rig_wait 'grep -q held "$RIG_OUT/inhibit.log"' 10 || rig_assert_eq "none" "held" "the inhibitors"

# The shell runs from a copy of its binary, so the test can replace it.
mkdir -p "$RIG_RUNTIME/bin"
cp "$SHELL_BIN" "$RIG_RUNTIME/bin/pikko-shell"
SHELL_BIN="$RIG_RUNTIME/bin/pikko-shell"
export PIKKO_TEST_REBOOT_REQUIRED="$RIG_RUNTIME/reboot-required"
# Remind me's 4 h snooze, shortened (test hooks only).
export PIKKO_TEST_REMIND_AFTER_MS=6000
shell_start
FIRST_PID="$SHELL_PID"

kinds() { shell_json 'sorted(x["kind"] for x in s["surfaces"] if x["visible"])'; }
has_kind() { [[ "$(kinds)" == *"'$1'"* ]]; }
shell_names() {
  rig_atspi_dump | python3 -c '
import json, sys

def walk(n, inside):
    inside = inside or (n["role"] == "application" and "pikko" in n["name"].lower())
    if inside and n["name"]:
        yield n["role"] + ":" + n["name"]
    for c in n.get("children", []):
        yield from walk(c, inside)

print("\n".join(walk(json.load(sys.stdin), False)))'
}
calls_of() { grep -c "CALL $1 " "$CALLS" || true; }
windows() { shell_json 'len(s["toplevels"])'; }
notes() { shell_json 's["notifications"]'; }
# The dialog's going-ahead button on screen (.btn.go: #8FB0FF, a little lighter
# under the pointer, where a click before can have left it; a focus ring has the
# same colour but is 2 px thin, so only points with colour around them count): "x y left top".
go_button() {
  rig_shot go
  python3 - "$RIG_OUT/go.png" <<'PY'
import sys
from PIL import Image

im = Image.open(sys.argv[1]).convert("RGB")
w, h = im.size
GO, HOVER = (0x8F, 0xB0, 0xFF), (0x9C, 0xB9, 0xFF)  # HOVER: 88% of GO, the rest white
px = im.load()
fits = lambda p: any(max(abs(a - b) for a, b in zip(px[p], c)) <= 1 for c in (GO, HOVER))
pts = [(x, y) for x in range(4, w - 4, 2) for y in range(4, h - 4, 2)
       if all(fits(p) for p in ((x, y), (x - 4, y), (x + 4, y), (x, y - 4), (x, y + 4)))]
if len(pts) < 50:
    sys.exit(1)
xs, ys = [p[0] for p in pts], [p[1] for p in pts]
print((min(xs) + max(xs)) // 2, (min(ys) + max(ys)) // 2, min(xs), min(ys))
PY
}

# A dialog's title, then its keyboard state: the host gives the question
# the keyboard; Esc reaches it only then.
dialog_says() { # TEXT TIMEOUT WHAT
  rig_wait 'has_kind power_dialog' "$2" || { tail -30 "$RIG_OUT/shell.log" >&2; rig_assert_eq "$(kinds)" "power_dialog" "$3"; }
  rig_wait "shell_names | grep -qF -- $(printf %q "$1")" 15 || { shell_names >&2 || true; rig_assert_eq "missing" "$1" "$3"; }
}
dialog_gone() { # WHAT
  rig_wait '! has_kind power_dialog' 10 || rig_assert_eq "$(kinds)" "no power_dialog" "$1"
}
# The command bar (Super+Space), a query, then Enter on its first result.
from_command_bar() { # QUERY RESULT
  rig_key super+space
  rig_wait '[[ "$(kinds)" == *command_bar* ]]' 20 || rig_assert_eq "$(kinds)" "command_bar" "Super+Space"
  rig_wait 'shell_names | grep -q "Search"' 30 || rig_assert_eq "missing" "Search" "the search field"
  rig_type "$1"
  rig_wait "shell_names | grep -qF -- $(printf %q "$2")" 20 || { shell_names >&2 || true; rig_assert_eq "missing" "$2" "the command"; }
  sleep 0.5
  rig_key Return
}

# --------------------------------- it asks first (Restart, command bar)
python3 "$TESTAPP" "Closes at once" >"$RIG_OUT/testapp-plain.log" 2>&1 &
PLAIN=$!
rig_wait '[ "$(windows)" = 1 ]' 20 || rig_assert_eq "$(windows)" 1 "a window that closes when asked"
from_command_bar "restart" "Restart the computer (asks first)"
dialog_says "Restart now?" 15 "Restart asks first"
grep -q 'button:Cancel$' < <(shell_names) || rig_assert_eq "missing" "Cancel" "the question's Cancel"
sleep 2
kill -0 "$PLAIN" || rig_assert_eq "closed" "open" "nothing is asked to close before the answer"
rig_assert_eq "$(windows)" 1 "the window is still there"
rig_key Escape # the question has the keyboard
dialog_gone "Esc cancels the question"
sleep 1
kill -0 "$PLAIN" || rig_assert_eq "closed" "open" "no app was asked to close"
rig_assert_eq "$(calls_of Reboot)" 0 "no Reboot"
kill "$PLAIN"
rig_wait '[ "$(windows)" = 0 ]' 10 || true

# ------------------------- Shut down from the command bar, keyboard only
python3 "$TESTAPP" --refuse-close "Unsaved work" >"$RIG_OUT/testapp.log" 2>&1 &
APP=$!
rig_wait '[ "$(windows)" = 1 ]' 20 || rig_assert_eq "$(windows)" 1 "the test app's window"
from_command_bar "shut down" "Turn the computer off (asks first)"
dialog_says "Shut down now?" 15 "Shut down asks first"
sleep 1 # the action arms
rig_key Tab
rig_key Return
start="$(rig_uptime)"
dialog_gone "answered: the question goes, the apps are asked"
sleep 5
has_kind power_dialog && rig_assert_eq "shown" "not yet" "no list before 10 seconds"
kill -0 "$APP" || rig_assert_eq "closed" "open" "the test app refused to close"
rig_assert_eq "$(calls_of PowerOff)" 0 "nothing powered off while apps are asked"
dialog_says "Firefox is downloading" 15 "the list after 10 seconds"
shown=$(($(rig_uptime) - start))
[ "$shown" -ge 9 ] || rig_assert_eq "$shown" ">= 9" "seconds before the list"
names="$(shell_names)"
grep -q ':These apps are still open$' <<<"$names" || rig_assert_eq "missing" "These apps are still open" "the list's title"
grep -q ':TestApp$' <<<"$names" || rig_assert_eq "missing" "TestApp" "the app still open"
grep -q 'Music is playing' <<<"$names" && rig_assert_eq "listed" "not listed" "a sleep-only inhibitor"
grep -q 'button:Shut down anyway$' <<<"$names" || rig_assert_eq "missing" "Shut down anyway" "the button"
# Answered from the keyboard: the list has the keyboard too; Esc cancels.
rig_key Escape
dialog_gone "Esc cancels the list"
sleep 1
rig_assert_eq "$(calls_of PowerOff)" 0 "cancelled: nothing powered off"
kill -0 "$APP" || rig_assert_eq "closed" "open" "the test app is still open"

# ------------------------------ Shut down from the menu bar, by pointer
reply="$(shell_call_as menu_bar '{"id":1,"body":{"call":"power_request","args":{"action":"shut_down"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "Shut down is accepted"
dialog_says "Shut down now?" 15 "the menu bar's Shut down asks first"
sleep 1
read -r bx by _ _ < <(go_button) || rig_assert_eq "none" "the going-ahead button" "Shut down on screen"
"$CLICK" "$bx" "$by"
dialog_gone "answered by pointer"
dialog_says "Shut down anyway" 20 "the list"
rig_assert_eq "$(calls_of PowerOff)" 0 "nothing powered off before the click"
# The menu bar can't answer it; the dialog can't ask for anything.
reply="$(shell_call_as menu_bar '{"id":2,"body":{"call":"power_confirm"}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "That's answered in the shut-down dialog." "the menu bar can't confirm"
reply="$(shell_call_as dialog '{"id":3,"body":{"call":"power_request","args":{"action":"restart"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "That's asked from the menu bar or the command bar." "the dialog surface can't ask"
sleep 1 # the button arms
read -r bx by _ _ < <(go_button) || rig_assert_eq "none" "the going-ahead button" "Shut down anyway on screen"
"$CLICK" "$bx" "$by"
rig_wait 'grep -q "CALL PowerOff /org/freedesktop/login1 true$" "$CALLS"' 10 ||
  rig_assert_eq "$(grep 'CALL PowerOff' "$CALLS" || true)" "CALL PowerOff … true" "Shut down anyway"
sleep 1
rig_assert_eq "$(calls_of PowerOff)" 1 "exactly one PowerOff(true)"
rig_assert_eq "$(calls_of Reboot)" 0 "no Reboot"
dialog_gone "the dialog goes"

# ------------------------------------------- the root menu's Log out
sleep 1
rig_key super+F10 # W-F10: ShowMenu root-menu (labwc-test/rc.xml)
sleep 1
rig_key Down
rig_key Down
rig_key Return
dialog_says "Log out now?" 20 "the root menu's Log out asks first"
sleep 1
read -r bx by _ _ < <(go_button) || rig_assert_eq "none" "the going-ahead button" "Log out on screen"
"$CLICK" "$bx" "$by"
dialog_gone "answered by pointer"
dialog_says "Log out anyway" 20 "the Log out list"
shell_names | grep -q 'Firefox is downloading' && rig_assert_eq "listed" "not listed" "inhibitors don't hold up Log out"
rig_assert_eq "$(calls_of TerminateSession)" 0 "not logged out without asking"
# Answered by pointer: the list didn't take the keyboard. Asking again
# (the root menu once more) puts the keyboard in it; Esc cancels.
"$SHELLCTL" log-out
sleep 0.5
rig_key Escape
dialog_gone "asking again gives the keyboard; Esc cancels"
sleep 1
rig_assert_eq "$(calls_of TerminateSession)" 0 "Cancel: no TerminateSession"
kill -0 "$APP" || rig_assert_eq "closed" "open" "the test app is still open"

# ------------------------------------------- Update and shut down
rig_mock_start_file "$PWD/desktop/docker/rig/packagekit_mock.py" org.freedesktop.PackageKit
from_command_bar "shut down" "Turn the computer off (asks first)"
dialog_says "Shut down now?" 15 "Shut down asks first"
sleep 1
rig_key Tab
rig_key Return
dialog_gone "answered"
dialog_says "Update and shut down (restarts to install first)" 25 "the update is offered"
sleep 1
rig_key Tab # Shut down anyway
rig_key Tab # Update and shut down
rig_key Return
rig_wait 'grep -q "CALL Reboot /org/freedesktop/login1 true$" "$CALLS"' 15 ||
  { cat "$PKCALLS" >&2 || true; rig_assert_eq "$(calls_of Reboot)" 1 "Update and shut down restarts"; }
rig_assert_eq "$(grep -c 'CALL Trigger /org/freedesktop/PackageKit power-off$' "$PKCALLS" || true)" 1 "Trigger(power-off)"
t_trigger="$(grep 'CALL Trigger ' "$PKCALLS" | head -1 | cut -d' ' -f1)"
t_reboot="$(grep 'CALL Reboot ' "$CALLS" | head -1 | cut -d' ' -f1)"
python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) <= float(sys.argv[2]) else 1)' "$t_trigger" "$t_reboot" ||
  rig_assert_eq "$t_trigger > $t_reboot" "Trigger first" "the update is triggered before the restart"
rig_assert_eq "$(grep -c 'CALL Cancel ' "$PKCALLS" || true)" 0 "the restart went: nothing untriggered"
rig_assert_eq "$(calls_of PowerOff)" 1 "no PowerOff for an update"

# ---------------------------------------------- the restart toast
has_kind restart_toast && rig_assert_eq "shown" "not yet" "no toast without a restart needed"
touch "$PIKKO_TEST_REBOOT_REQUIRED"
rig_wait 'has_kind restart_toast' 15 || rig_assert_eq "$(kinds)" "restart_toast" "the restart toast"
rig_wait 'shell_names | grep -q "Restart to finish updating"' 15 ||
  rig_assert_eq "missing" "Restart to finish updating" "the toast's words"
names="$(shell_names)"
grep -q 'button:Now$' <<<"$names" || rig_assert_eq "missing" "Now" "the toast's button"
grep -q 'button:Remind me$' <<<"$names" || rig_assert_eq "missing" "Remind me" "the toast's button"
grep -qi 'tonight' <<<"$names" && rig_assert_eq "Tonight" "none" "no Tonight yet"
sleep 1 # Now arms
reply="$(shell_call_as dialog '{"id":4,"body":{"call":"power_restart_toast","args":{"choice":"now"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "Now"
dialog_says "Restart now?" 15 "Now asks first"
rig_wait '! has_kind restart_toast' 10 || rig_assert_eq "$(kinds)" "no restart_toast" "the toast goes away once asked"
rig_key Escape
dialog_gone "Esc cancels the restart"
rig_assert_eq "$(calls_of Reboot)" 1 "the toast restarts nothing by itself (only the update's Reboot)"
# Remind me: the toast goes, and comes back once the snooze ends (Now
# snoozed it too, so first it comes back from that).
rig_wait 'has_kind restart_toast' 20 || rig_assert_eq "$(kinds)" "restart_toast" "the toast is back after Now's snooze"
reply="$(shell_call_as dialog '{"id":5,"body":{"call":"power_restart_toast","args":{"choice":"remind_me"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "Remind me"
rig_wait '! has_kind restart_toast' 5 || rig_assert_eq "$(kinds)" "no restart_toast" "Remind me hides the toast"
sleep 3
has_kind restart_toast && rig_assert_eq "shown" "hidden" "still snoozed 3 s later"
rig_wait 'has_kind restart_toast' 15 || rig_assert_eq "$(kinds)" "restart_toast" "the toast shows again after the snooze"
rig_wait 'shell_names | grep -q "Restart to finish updating"' 15 ||
  rig_assert_eq "missing" "Restart to finish updating" "the toast's words, again"
rig_assert_eq "$(calls_of Reboot)" 1 "Remind me restarts nothing"

# ------------------------------------------------ Pikko was updated
before="$(notes)"
cp "$SHELL_BIN" "$SHELL_BIN.new"
mv -f "$SHELL_BIN.new" "$SHELL_BIN"
rig_wait '[ "$(notes)" = $((before + 1)) ]' 15 || rig_assert_eq "$(notes)" $((before + 1)) "one notification"
rig_wait 'shell_names | grep -q "Plutos was updated"' 15 || {
  shell_names >&2 || true
  rig_assert_eq "missing" "Plutos was updated" "the updated banner"
}
# (Its body, "Log out and in to finish.", is plain text with no accessible
# name of its own: shell-core's power tests pin the words.)
# Once: another upgrade says nothing more.
cp "$SHELL_BIN" "$SHELL_BIN.new"
mv -f "$SHELL_BIN.new" "$SHELL_BIN"
sleep 3
rig_assert_eq "$(notes)" $((before + 1)) "said once"
rig_assert_eq "$SHELL_PID" "$FIRST_PID" "the same shell"
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell never restarts itself"
grep -q ' (deleted)$' < <(readlink "/proc/$SHELL_PID/exe") || rig_assert_eq "$(readlink "/proc/$SHELL_PID/exe")" "… (deleted)" "it runs the replaced binary"
echo "t_power: OK"
