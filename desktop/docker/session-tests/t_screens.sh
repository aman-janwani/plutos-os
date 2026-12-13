#!/usr/bin/env bash
# Session test: output profiles and per-screen surfaces (Task 25, design
# 9.2.12 part 1), through wlr-output-management on the real socket.
# - At start the one screen is remembered without a card; a menu bar on it
#   and the dock there.
# - Plugging in HEADLESS-2 (never seen) shows the first-plug card on
#   HEADLESS-2, read through AT-SPI: "Extend, mirror or use only the
#   monitor?" with its three buttons.
# - Choosing Extend: two menu bars, one dock (on HEADLESS-1, the main
#   display). The choice is written to ~/.config/pikko/displays.json (0600).
# - DisplaysMakeMain HEADLESS-2 moves the dock to HEADLESS-2;
#   DisplaysSide HEADLESS-2 left puts it left of HEADLESS-1 (the compositor
#   says so). The card's monitor must be one plugged in now, and the one
#   the open card is about.
# - Unplugging HEADLESS-2 brings the dock back to HEADLESS-1; plugging it
#   in again asks nothing and the dock goes back to it (remembered).
# - A corrupt displays.json is ignored: the shell starts and asks again.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
trap rig_down EXIT

SCHEMA_DIR="$(mktemp -d /tmp/pikko-schemas.XXXXXX)"
glib-compile-schemas --strict --targetdir="$SCHEMA_DIR" "$PWD/desktop/session/data/schemas"
export GSETTINGS_SCHEMA_DIR="$SCHEMA_DIR"
export GSETTINGS_BACKEND=keyfile

shell_build
rig_up
export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"
PROFILES="$XDG_CONFIG_HOME/pikko/displays.json"

start() {
  PIKKO_TEST_NO_DISPLAYS=0 PIKKO_TEST_NO_MENUBAR=0 PIKKO_TEST_NO_DOCK=0 shell_start
}

on() { # KIND: the outputs of the visible surfaces of that kind, sorted
  shell_json "sorted(x['output'] for x in s['surfaces'] if x['kind'] == '$1' and x['visible'])"
}
dialogs() { shell_json "len([x for x in s['surfaces'] if x['kind'] == 'dialog'])"; }
expect_on() { # KIND WANT WHAT
  local kind="$1" want="$2"
  rig_wait '[ "$(on '"$kind"')" = "$want" ]' 30 || {
    tail -30 "$RIG_OUT/shell.log" >&2
    rig_assert_eq "$(on "$kind")" "$want" "$3"
  }
}
call() { # JSON body -> the Reply, from the dialog
  shell_call_as dialog "{\"id\":1,\"body\":$1}"
}
err() { json_get "$1" 'j.get("err")'; }

# Names in the shell's own part of the AT-SPI tree.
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
# shellcheck disable=SC2034 # read in rig_wait's eval
QUESTION="Extend, mirror or use only the monitor?"

start
expect_on menu_bar "['HEADLESS-1']" "a menu bar on the one screen"
expect_on dock "['HEADLESS-1']" "the dock on the one screen"
rig_wait '[ -f "$PROFILES" ]' 10 || rig_assert_eq "missing" "written" "the lone screen is remembered at once"
rig_assert_eq "$(dialogs)" 0 "one screen: nothing to ask"

# ------------------------------------------------ first plug: the card
rig_output_add HEADLESS-2
expect_on dialog "['HEADLESS-2']" "the first-plug card shows on the new screen"
if ! rig_wait 'shell_names | grep -qxF "heading:$QUESTION"' 30; then
  shell_names >&2 || true
  rig_shot_output card HEADLESS-2 || true
  tail -30 "$RIG_OUT/shell.log" >&2
  rig_assert_eq "missing" "present" "AT-SPI reads the card's question"
fi
for b in Extend Mirror "Use only the monitor"; do
  rig_assert_eq "$(shell_names | grep -cxF "button:$b" || true)" 1 "the card's $b button"
done
# Extended by default meanwhile: a menu bar on each screen already.
expect_on menu_bar "['HEADLESS-1', 'HEADLESS-2']" "a menu bar on every screen"

# A screen that isn't plugged in can't be chosen.
reply="$(call '{"call":"displays_choose","args":{"head":"HEADLESS-4","choice":"extend"}}')"
rig_assert_eq "$(err "$reply")" "That screen isn't connected any more." "an unknown head is refused"
# Nor one the card isn't about, from the card or from anything else.
reply="$(call '{"call":"displays_make_main","args":{"head":"HEADLESS-1"}}')"
rig_assert_eq "$(err "$reply")" "That card is about another screen." "only the card's own monitor"
reply="$(shell_call_as dialog@HEADLESS-1 '{"id":1,"body":{"call":"displays_side","args":{"head":"HEADLESS-2","side":"left"}}}')"
rig_assert_eq "$(err "$reply")" "That card is closed." "no card on HEADLESS-1: nothing to answer from"

# ------------------------------------------------ Extend
reply="$(call '{"call":"displays_choose","args":{"head":"HEADLESS-2","choice":"extend"}}')"
rig_assert_eq "$(err "$reply")" None "Extend is taken"
expect_on menu_bar "['HEADLESS-1', 'HEADLESS-2']" "Extend: two menu bars"
expect_on dock "['HEADLESS-1']" "Extend: one dock, on the main display"
rig_assert_eq "$(stat -c %a "$PROFILES")" 600 "displays.json is private"
rig_assert_eq "$(python3 -c 'import json,sys; print(len(json.load(open(sys.argv[1]))))' "$PROFILES")" 2 \
  "two sets remembered (one screen, two screens)"

# ------------------------------------------------ make main, left/right
reply="$(call '{"call":"displays_make_main","args":{"head":"HEADLESS-2"}}')"
rig_assert_eq "$(err "$reply")" None "Make monitor the main display"
expect_on dock "['HEADLESS-2']" "the dock moves to the new main display"
expect_on menu_bar "['HEADLESS-1', 'HEADLESS-2']" "still a menu bar on each screen"

pos() { wlr-randr | awk -v o="$1" '$1 == o {on = 1} on && /Position:/ {print $2; exit}'; }
reply="$(call '{"call":"displays_side","args":{"head":"HEADLESS-2","side":"left"}}')"
rig_assert_eq "$(err "$reply")" None "Monitor is on the left"
rig_wait '[ "$(pos HEADLESS-2)" = "0,0" ] && [ "$(pos HEADLESS-1)" = "1440,0" ]' 10 ||
  rig_assert_eq "$(pos HEADLESS-2) $(pos HEADLESS-1)" "0,0 1440,0" "the compositor swapped the screens"

# ------------------------------------------------ unplug and plug again
rig_output_remove HEADLESS-2
expect_on dock "['HEADLESS-1']" "the main display unplugged: the dock comes back"
expect_on menu_bar "['HEADLESS-1']" "its menu bar goes with it"
rig_wait '[ "$(dialogs)" = 0 ]' 10 || rig_assert_eq "$(dialogs)" 0 "no card left behind"
rig_wait '[ "$(pos HEADLESS-1)" = "0,0" ]' 10 ||
  rig_assert_eq "$(pos HEADLESS-1)" "0,0" "the lone screen's own layout"

rig_output_add HEADLESS-2
expect_on dock "['HEADLESS-2']" "plugged in again: remembered as main"
expect_on menu_bar "['HEADLESS-1', 'HEADLESS-2']" "two menu bars again"
sleep 2
rig_assert_eq "$(dialogs)" 0 "re-plugging after remove doesn't ask again"

# ------------------------------------------------ a corrupt file
rig_output_remove HEADLESS-2
kill "$SHELL_PID"
rig_wait '! kill -0 "$SHELL_PID"' 10
printf '{"truncated": {' >"$PROFILES"
start
expect_on dock "['HEADLESS-1']" "a corrupt displays.json doesn't stop the shell"
rig_output_add HEADLESS-2
expect_on dialog "['HEADLESS-2']" "the corrupt file is ignored: asked again"
reply="$(shell_call_as dialog '{"id":2,"body":{"call":"surface_close"}}')"
rig_assert_eq "$(err "$reply")" None "the card closes (Esc keeps the default)"
rig_wait '[ "$(dialogs)" = 0 ]' 10 || rig_assert_eq "$(dialogs)" 0 "the card is gone"
expect_on menu_bar "['HEADLESS-1', 'HEADLESS-2']" "dismissed: extended, the default"
python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$PROFILES" ||
  rig_assert_eq "corrupt" "valid JSON" "the file is written again"
rig_output_remove HEADLESS-2
rig_output_add HEADLESS-2
sleep 2
rig_assert_eq "$(dialogs)" 0 "a dismissed card isn't asked again"

kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"
