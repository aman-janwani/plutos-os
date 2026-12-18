#!/usr/bin/env bash
# The teach layer (PAP Task 31): the marks the shell draws over everything to
# show a person where to click, on the real shell with its test hooks, the
# real input helper (let in by the shell's caller check the way agentd starts
# it) and the practice mail page, on the trusted layout.
#   teach_marks_show_and_clear          TeachMarks opens one teach surface per
#                                       screen and draws; an empty list closes them
#   clicks_pass_through_teach_layer     a click on the practice page's Send under
#                                       an arrow and a highlight logs click:Send
#   teach_layer_not_protected           `perform` at a point under a mark is not
#                                       refused, and the layer is in no protected list
#   teach_layer_absent_from_capture     a screenshot of the screen shows the marks;
#                                       the helper's picture of it never does, and
#                                       the marks are back right after it (TeachShow)
#   teach_marks_refused_in_words        bad JSON is refused in plain words
#   teach_marks_need_a_session          marks with no bar (no session, no look) are
#                                       refused (review fix 2)
#   second_hide_while_hidden            a second TeachHide pushes the end back; the
#                                       marks come back after both (review fix 5)
#   hide_while_the_page_loads           TeachHide right after the first marks, while
#                                       the page still loads: nothing shows during
#                                       the hold, the marks after it (review fix 5)
#   prompt_is_never_covered             a system prompt (the Wi-Fi password card)
#                                       opened under marks: the teach layer is off
#                                       screen while it is up, back after Cancel
#                                       (review fix 1)
#   share_picker_is_never_covered       a screen-share request (the real picker) opened
#                                       under marks: the teach layer is off screen
#                                       while it is up, back after Cancel, and back
#                                       when a picker dies (re-review)
#   marks_go_with_the_helper            the helper goes quiet: the watchdog takes the
#                                       bar and the marks with it, a look's marks too
#                                       (review fix 2)
#   arrow_tracks_save_after_scroll      (PAP Task 32) an arrow the helper pins to a
#                                       button of an app's own tree follows it when
#                                       the app scrolls, goes when it scrolls out of
#                                       the window, and comes back with it
# TeachMarks is called as the helper pair of cc_lib.sh.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=cc_lib.sh
. desktop/docker/cc-tests/cc_lib.sh

TMP="$(mktemp -d /tmp/cc-teach.XXXXXX)"
SESS_PID=""
# shellcheck disable=SC2154
trap 'rc=$?; [ -z "${KEEP_PID:-}" ] || kill "$KEEP_PID" 2>/dev/null || true; [ "$rc" -eq 0 ] || diagnostics; exec 7>&- 8<&- 2>/dev/null; [ -z "$SESS_PID" ] || kill "$SESS_PID" 2>/dev/null || true; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  local f
  for f in "$TMP/sess.err" "$RIG_OUT/shell.log" "$RIG_OUT/labwc.log" "$TMP/practice.log" "$TMP/drive.out" "$TMP/drive.err" "$TMP/tree.err"; do
    echo "--- $f" >&2
    tail -n 40 "$f" >&2 2>/dev/null || echo "(none)" >&2
  done
  echo "--- surfaces: $(shell_json 's["surfaces"]' 2>&1)" >&2
  echo "--- protected: $(shell_json 's["protected"]' 2>&1)" >&2
}

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
PRACTICE=org.pikkoos.CcPractice
GREEN=org.pikkoos.CcWinGreen

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins --examples
PROBE="$PWD/core/target/debug/examples/probe"
HELPER="$PWD/core/target/debug/pikko-input-helper"
# The helper's test driver, as agentd starts the helper (the compositor gives
# the apps' trees only to agentd's pikko-input-helper).
mkdir -p "$TMP/drv"
cp "$PWD/core/target/debug/examples/drive" "$TMP/drv/agentd"

# An app with its own tree (PAP Task 32), its identity read by the test-hook
# labwc from a file per pid.
TREE=org.pikkoos.CcTeachTree
CGROUPS="$TMP/cgroups"
mkdir -p "$CGROUPS"
export PIKKO_LABWC_TEST_CGROUP_DIR="$CGROUPS"
as_app() { # UNIT CMD…: CMD as an app in that unit (it execs)
  local unit="$1"
  shift
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/%s\n' "$unit" >"$CGROUPS/$BASHPID"
  exec "$@"
}

# The practice page on the left, a plain green window on the right.
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$PRACTICE">
      <action name="MoveTo" x="60" y="80"/>
    </windowRule>
    <windowRule identifier="$GREEN">
      <action name="MoveTo" x="900" y="200"/>
    </windowRule>
    <windowRule identifier="$TREE">
      <action name="MoveTo" x="500" y="500"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML

export GTK_A11Y=atspi
rig_up --trusted --labwc-config "$TMP/cfg"
# The tree app may be seen and taught (the shell gives the compositor the
# table when it starts).
cat >>"$XDG_CONFIG_HOME/pikko/pap-rights.toml" <<TOML

[apps."$TREE"]
see = true
see_text = true
teach = true
TOML
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
echo '[]' >"$PIKKO_PW_DUMP"
# NetworkManager's mock, so the shell can be asked for a Wi-Fi password.
rig_mock_start networkmanager
gdbus call --system -d org.freedesktop.NetworkManager -o /org/freedesktop \
  -m org.freedesktop.DBus.Mock.AddTemplate "$PWD/desktop/docker/rig/nm_agent_probe.py" '@a{sv} {}' >/dev/null
python3 - <<'PY'
import dbus

mock = dbus.Interface(
    dbus.SystemBus().get_object("org.freedesktop.NetworkManager", "/org/freedesktop"),
    "org.freedesktop.DBus.Mock",
)
dev = mock.AddWiFiDevice("wlan0", "wlan0", dbus.Int32(30))
mock.AddAccessPoint(dev, "home", "Home-5G", "00:11:22:33:44:55", dbus.UInt32(2),
                    dbus.UInt32(5180), dbus.UInt32(54000), dbus.Byte(74), dbus.UInt32(0x100))
PY
shell_start
cc_pair_setup

# A session as the helper keeps one: the bar, and a call at least every
# half second (the watchdog hides a bar after two silent seconds).
KEEP_PID=""
session_on() {
  cc_call Bar working "Teaching" >/dev/null
  ( while :; do cc_call TakeEvents >/dev/null 2>&1; sleep 0.5; done ) &
  KEEP_PID=$!
}
session_quiet() { [ -z "$KEEP_PID" ] || { kill "$KEEP_PID" 2>/dev/null || true; wait "$KEEP_PID" 2>/dev/null || true; KEEP_PID=""; }; }
bar_state() { shell_json 's["cc_bar"]'; }

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.err"
last_win() { jq -c --arg a "$1" 'select(.app_id == $a)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

LOG="$TMP/practice.log"
rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page mail --log "$LOG" >"$TMP/mail.out" 2>&1
rig_wait 'grep -q "^ready" "$TMP/mail.out"' 30 || { cat "$TMP/mail.out" >&2; echo "the mail page did not start" >&2; exit 1; }
rig_wait '[ -n "$(last_win "$PRACTICE")" ]' 20 || { echo "the compositor never listed the mail page" >&2; exit 1; }
rig_spawn python3 desktop/docker/rig/ccwin.py --app-id "$GREEN" --title CcGreen --colour 00C000 --size 400x300 >"$TMP/green.out"
rig_wait 'grep -q "^ready pid=" "$TMP/green.out"' 20 || { cat "$TMP/green.out" >&2; echo "the green window did not start" >&2; exit 1; }
rig_wait '[ -n "$(last_win "$GREEN")" ] && [ "$(field "$GREEN" x)" -ge 900 ]' 20 || { echo "the green window never showed up" >&2; exit 1; }
sleep 1

# The real helper, started the way agentd starts it: its parent is called
# agentd (a link to python3), so the shell's caller check lets it in.
mkdir -p "$TMP/bin"
ln -s "$(command -v python3)" "$TMP/bin/agentd"
cp "$PWD/desktop/docker/rig/helper_session.py" "$TMP/bin/helper_session.py"
mkfifo "$TMP/sess.in" "$TMP/sess.out"
"$TMP/bin/agentd" "$TMP/bin/helper_session.py" "$HELPER" <"$TMP/sess.in" >"$TMP/sess.out" 2>"$TMP/sess.err" &
SESS_PID=$!
exec 7>"$TMP/sess.in" 8<"$TMP/sess.out"
ask() { printf '%s\n' "$1" >&7; IFS= read -r -t 60 ANSWER <&8; }
answer_kind() { printf '%s' "$ANSWER" | jq -r .kind; }

teach_shown() { shell_json "len([x for x in s['surfaces'] if x['kind'] == 'teach' and x['visible']])"; }
teach_any() { shell_json "len([x for x in s['surfaces'] if x['kind'] == 'teach'])"; }
teach() { cc_call TeachMarks "$1"; }

# Pixels of the green window's middle (a 200x140 box inside its client area)
# that are not its green, in a PNG of the screen whose origin is 0,0.
GX="$(field "$GREEN" x)"; GY="$(field "$GREEN" y)"
BOX_X=$((GX + 100)); BOX_Y=$((GY + 80))
not_green() { # PNG -> count
  python3 - "$1" "$BOX_X" "$BOX_Y" <<'PY'
import sys
from PIL import Image

im = Image.open(sys.argv[1]).convert("RGB")
x0, y0 = int(sys.argv[2]), int(sys.argv[3])
n = 0
for y in range(y0 - 20, y0 + 160):
    for x in range(x0 - 20, x0 + 220):
        r, g, b = im.getpixel((x, y))
        if not (r < 24 and g > 168 and b < 24):
            n += 1
print(n)
PY
}
helper_png() { # FILE: the helper's picture of the screen, decoded
  ask '{"op":"capture","window":null}'
  rig_assert_eq "$(answer_kind)" capture "the helper captured (it said: ${ANSWER:0:300})"
  printf '%s' "$ANSWER" | jq -r .value.png | base64 -d >"$1"
  rig_assert_eq "$(printf '%s' "$ANSWER" | jq -r '"\(.value.origin.x|floor) \(.value.origin.y|floor) \(.value.scale|floor)"')" "0 0 1" "one screen at the origin"
}

# ---- teach_marks_refused_in_words
OUT="$(teach '{"marks":"nope"}' || true)"
case "$OUT" in *"Error"*) ;; *) rig_assert_eq "$OUT" "an error" "a list that isn't a list is refused" ;; esac
case "$OUT" in *"marks"*) ;; *) rig_assert_eq "$OUT" "words about the marks" "in plain words" ;; esac
OUT="$(teach 'not json' || true)"
case "$OUT" in *"Error"*) ;; *) rig_assert_eq "$OUT" "an error" "text that isn't JSON is refused" ;; esac
rig_assert_eq "$(teach_any)" 0 "nothing is drawn after a refusal"
echo "ok: teach_marks_refused_in_words"

# ---- teach_marks_need_a_session
ONE='{"marks":[{"kind":"highlight","rect":{"x":100,"y":300,"w":50,"h":20}}]}'
OUT="$(teach "$ONE" || true)"
case "$OUT" in *"session"*) ;; *) rig_assert_eq "$OUT" "refused: no session" "marks with no bar are refused" ;; esac
rig_assert_eq "$(teach_any)" 0 "and nothing is drawn"
# A clear is always taken.
teach '{"marks":[]}' >/dev/null || rig_assert_eq "refused" "taken" "a clear needs no session"
session_on
echo "ok: teach_marks_need_a_session"

# ---- teach_marks_show_and_clear
# The Send button, where the accessibility tree says it is.
ask '{"op":"elements"}'
rig_assert_eq "$(answer_kind)" elements "the helper listed the elements (it said: ${ANSWER:0:300})"
read -r SX SY SW SH < <(printf '%s' "$ANSWER" | jq -r '[.value[] | select(.name == "Send")][0].frame | "\(.x|floor) \(.y|floor) \(.width|floor) \(.height|floor)"')
echo "Send at $SX,$SY ${SW}x$SH"
[ "$SW" -gt 0 ] && [ "$SH" -gt 0 ] || rig_assert_eq "$SW x $SH" "a size" "the Send button was found"
MARKS="$(jq -cn --argjson x "$SX" --argjson y "$SY" --argjson w "$SW" --argjson h "$SH" \
  --argjson gx "$BOX_X" --argjson gy "$BOX_Y" '{marks: [
    {kind: "arrow", rect: {x: $x, y: $y, w: $w, h: $h}, text: "", n: 0},
    {kind: "highlight", rect: {x: $x, y: $y, w: $w, h: $h}, text: "", n: 0},
    {kind: "note", rect: {x: $x, y: $y, w: $w, h: $h}, text: "Press Send", n: 0},
    {kind: "highlight", rect: {x: $gx, y: $gy, w: 200, h: 140}, text: "", n: 0},
    {kind: "steps", rect: {x: ($gx + 20), y: ($gy + 20), w: 40, h: 30}, text: "", n: 1}
  ]}')"
teach "$MARKS" >/dev/null
rig_wait '[ "$(teach_shown)" = 1 ]' 20 || rig_assert_eq "$(teach_shown)" 1 "one teach surface on the one screen"
# Drawn: the screen (grim, not the helper) shows the marks over the green.
rig_wait 'rig_shot teach-on && [ "$(not_green "$RIG_OUT/teach-on.png")" -gt 200 ]' 20 ||
  rig_assert_eq "$(not_green "$RIG_OUT/teach-on.png")" "more than 200" "the marks are drawn over the green window"
echo "ok: teach_marks_show_and_clear (shown)"

# ---- teach_layer_not_protected
rig_assert_eq "$(shell_json "len([p for p in s['protected'] if 'teach' in p['surface']])")" 0 "the teach layer is in no protected list"
case "$(cc_call Guard)" in *"teach"*) rig_assert_eq "$(cc_call Guard)" "no teach rectangle" "the guard's answer names no teach rectangle" ;; esac
: >"$LOG"
CX=$((SX + SW / 2)); CY=$((SY + SH / 2))
ask "{\"op\":\"perform\",\"action\":{\"kind\":\"click\",\"target\":{\"point\":{\"x\":$CX,\"y\":$CY}},\"button\":\"left\",\"count\":1}}"
rig_assert_eq "$(answer_kind)" "done" "perform under a mark is not refused (helper said: $ANSWER)"
echo "ok: teach_layer_not_protected"

# ---- clicks_pass_through_teach_layer
rig_assert_eq "$(teach_shown)" 1 "the marks were on screen during the click"
rig_wait 'grep -q "^click:Send$" "$LOG"' 10 || { cat "$LOG" >&2; rig_assert_eq "no click" "click:Send" "the click went through the marks to Send"; }
echo "ok: clicks_pass_through_teach_layer"

# ---- teach_layer_absent_from_capture
helper_png "$TMP/helper.png"
# Back as soon as the picture is taken (TeachShow), well before the shell's
# longest hold (one second) ends.
T0="$(date +%s%N)"
until [ "$(teach_shown)" = 1 ]; do
  [ $((($(date +%s%N) - T0) / 1000000)) -lt 700 ] || rig_assert_eq "$(teach_shown)" 1 "the marks are back right after the picture"
  sleep 0.05
done
echo "marks back $((($(date +%s%N) - T0) / 1000000)) ms after the picture's answer"
rig_assert_eq "$(not_green "$TMP/helper.png")" 0 "the helper's picture has no marks in it"
# They come back by themselves.
rig_wait '[ "$(teach_shown)" = 1 ] && rig_shot teach-back && [ "$(not_green "$RIG_OUT/teach-back.png")" -gt 200 ]' 10 ||
  rig_assert_eq "$(teach_shown)" 1 "the marks come back after the picture"
# Twice in a row, and with a mark list sent in the middle: still none.
helper_png "$TMP/helper2.png"
teach "$MARKS" >/dev/null
helper_png "$TMP/helper3.png"
rig_assert_eq "$(not_green "$TMP/helper2.png") $(not_green "$TMP/helper3.png")" "0 0" "no marks in later pictures either"
echo "ok: teach_layer_absent_from_capture"

# ---- second_hide_while_hidden
until_of() { cc_call TeachHide | grep -o '[0-9][0-9]*' | tail -n 1; }
U1="$(until_of)"
U2="$(until_of)"
[ "$U1" -gt 0 ] && [ "$U2" -ge "$U1" ] || rig_assert_eq "$U1 then $U2" "growing" "a second hide pushes the end back"
rig_assert_eq "$(teach_shown)" 0 "hidden during the hold"
rig_wait '[ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(teach_shown)" 1 "the marks come back after both"
echo "ok: second_hide_while_hidden"

# ---- prompt_is_never_covered
guard_flag() { cc_call Guard | grep -o 'true\|false' | sed -n "$1p"; }
press() {
  python3 - "$1" <<'PY'
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

desktop = Atspi.get_desktop(0)


def walk(a, d=0):
    yield a
    if d < 64:
        for i in range(a.get_child_count()):
            c = a.get_child_at_index(i)
            if c is not None:
                yield from walk(c, d + 1)


for i in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(i)
    if app is not None and "pikko" in (app.get_name() or "").lower():
        for n in walk(app):
            if n.get_role_name() in ("push button", "button") and n.get_name() == sys.argv[1]:
                act = n.get_action_iface()
                if act is not None and Atspi.Action.do_action(act, 0):
                    sys.exit(0)
sys.exit(1)
PY
}
# A mark where the card will be (the middle of the screen) and the others.
CENTRE="$(printf '%s' "$MARKS" | jq -c '.marks += [{kind: "highlight", rect: {x: 570, y: 350, w: 300, h: 200}, text: "", n: 0}]')"
teach "$CENTRE" >/dev/null
rig_wait '[ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(teach_shown)" 1 "marks up before the prompt"
python3 -c '
import dbus
probe = dbus.Interface(dbus.SystemBus().get_object("org.freedesktop.NetworkManager", "/org/pikkoos/NmAgentProbe"),
                       "org.pikkoos.NmAgentProbe")
probe.Ask(dbus.ObjectPath("/org/freedesktop/NetworkManager/AccessPoint/home"), dbus.UInt32(1))' >/dev/null 2>&1 &
ASK_PID=$!
rig_wait '[ "$(guard_flag 3)" = true ]' 15 || rig_assert_eq "$(cc_call Guard)" "system_prompt true" "the Wi-Fi card is up"
rig_wait '[ "$(teach_shown)" = 0 ]' 5 || rig_assert_eq "$(teach_shown)" 0 "no teach layer on screen while a prompt is up"
# Marks sent while it is up stay off screen too.
teach "$CENTRE" >/dev/null
sleep 1
rig_assert_eq "$(teach_shown)" 0 "new marks wait for the prompt to go"
rig_wait 'press Cancel' 10 || rig_assert_eq "no button" "Cancel" "Cancel is pressable"
rig_wait '[ "$(guard_flag 3)" = false ]' 10 || rig_assert_eq "$(cc_call Guard)" "system_prompt false" "the card went"
kill "$ASK_PID" 2>/dev/null || true
rig_wait '[ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(teach_shown)" 1 "the marks are back after the prompt"
echo "ok: prompt_is_never_covered"

# ---- share_picker_is_never_covered
PICKER="$PWD/desktop/target/debug/pikko-share-picker"
picker_up() {
  printf 'Monitor: HEADLESS-1\n' | "$PICKER" >"$TMP/picker.out" 2>"$TMP/picker.err" &
  PICKER_PID=$!
}
rig_assert_eq "$(teach_shown)" 1 "marks up before the share request"
picker_up
rig_wait '[ "$(teach_shown)" = 0 ]' 10 || rig_assert_eq "$(teach_shown)" 0 "no teach layer on screen while the share card is up"
teach "$CENTRE" >/dev/null
sleep 1
rig_assert_eq "$(teach_shown)" 0 "new marks wait for the share card to go"
rig_wait 'press Cancel' 10 || rig_assert_eq "no button" "Cancel" "the share card's Cancel is pressable"
wait "$PICKER_PID" 2>/dev/null || true
rig_wait '[ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(teach_shown)" 1 "the marks are back after Cancel"
# A picker that dies without a word: the shell sees its name go.
picker_up
rig_wait '[ "$(teach_shown)" = 0 ]' 10 || rig_assert_eq "$(teach_shown)" 0 "off screen for the second card"
kill -9 "$PICKER_PID" 2>/dev/null || true
wait "$PICKER_PID" 2>/dev/null || true
rig_wait '[ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(teach_shown)" 1 "the marks are back when the picker died"
echo "ok: share_picker_is_never_covered"

# ---- hide_while_the_page_loads
teach '{"marks":[]}' >/dev/null
rig_wait '[ "$(teach_any)" = 0 ]' 10 || rig_assert_eq "$(teach_any)" 0 "cleared"
teach "$MARKS" >/dev/null
U="$(until_of)"
[ "$U" -gt 0 ] || rig_assert_eq "$U" "a time" "the hide answers while the page loads"
rig_assert_eq "$(teach_shown)" 0 "nothing shows during the hold"
rig_wait '[ "$(teach_shown)" = 1 ]' 15 || rig_assert_eq "$(teach_shown)" 1 "the marks show after the hold"
rig_wait 'rig_shot teach-loaded && [ "$(not_green "$RIG_OUT/teach-loaded.png")" -gt 200 ]' 10 ||
  rig_assert_eq "$(not_green "$RIG_OUT/teach-loaded.png")" "more than 200" "and are drawn"
echo "ok: hide_while_the_page_loads"

# ---- marks_go_with_the_helper
session_quiet
rig_wait '[ "$(bar_state)" = hidden ] && [ "$(teach_any)" = 0 ]' 15 ||
  rig_assert_eq "$(bar_state) $(teach_any)" "hidden 0" "a quiet helper takes the bar and the marks"
# A look: no bar, only the dot; the helper's name goes when it exits.
cc_call Bar looking "" >/dev/null
teach "$MARKS" >/dev/null || rig_assert_eq "refused" "taken" "marks during a look"
rig_wait '[ "$(teach_any)" = 0 ]' 15 || rig_assert_eq "$(teach_any)" 0 "the look's marks go with its helper"
echo "ok: marks_go_with_the_helper"
session_on

# ---- clear
teach '{"marks":[]}' >/dev/null
rig_wait '[ "$(teach_any)" = 0 ]' 10 || rig_assert_eq "$(teach_any)" 0 "an empty list closes the teach surface"
rig_shot teach-off
rig_assert_eq "$(not_green "$RIG_OUT/teach-off.png")" 0 "nothing is drawn after clear"
echo "ok: teach_marks_show_and_clear (cleared)"

# ---- arrow_tracks_save_after_scroll
# The app's "New note" button (key notes.new) stands for Save. The real
# helper pins an arrow to it (PapTeach, through the driver) and places it
# again on every frame the app sends: the app scrolls with no read between.
mkfifo "$TMP/tree.in"
exec 6<>"$TMP/tree.in"
(as_app "app-pikko-$TREE@7e7e.service" "$PROBE" pap-tree-provider "$TREE" "Teach Tree" "Teach Tree") \
  <"$TMP/tree.in" >"$TMP/tree.out" 2>"$TMP/tree.err" &
RIG_PIDS+=("$!")
rig_wait "grep -q '\"mapped\":true' '$TMP/tree.out'" 15 || { cat "$TMP/tree.err" >&2; rig_assert_eq "not mapped" "mapped" "the tree app's window"; }
rig_wait '[ -n "$(last_win "$TREE")" ]' 20 || rig_assert_eq "not listed" "listed" "the compositor lists the tree app"
PIKKO_INPUT_HELPER="$HELPER" "$TMP/drv/agentd" \
  "{\"PapTeach\":{\"app_id\":\"$TREE\",\"key\":\"notes.new\",\"kind\":\"arrow\"}}" "wait:$TMP/teach-done" \
  >"$TMP/drive.out" 2>"$TMP/drive.err" &
DRIVE_PID=$!
RIG_PIDS+=("$DRIVE_PID")
rig_wait 'grep -q "\"kind\":\"done\"" "$TMP/drive.out"' 30 || {
  cat "$TMP/drive.out" "$TMP/drive.err" >&2
  rig_assert_eq "no answer" "done" "the helper took the mark"
}
read -r NX NY NW NH < <(jq -r 'select(.teach_node) | .teach_node.bounds | "\(.[0]) \(.[1]) \(.[2]) \(.[3])"' "$TMP/drive.out")
echo "the button at $NX,$NY ${NW}x$NH"
[ "$NW" -gt 0 ] && [ "$NH" -gt 0 ] || rig_assert_eq "$NW x $NH" "a size" "the button has bounds"
# The arrows the shell holds, as x,y,w,h.
arrows() { shell_json "' '.join('%d,%d,%d,%d' % (m['rect']['x'], m['rect']['y'], m['rect']['w'], m['rect']['h']) for m in s['teach_marks'] if m['kind'] == 'arrow')"; }
AT="$NX,$NY,$NW,$NH"
rig_wait '[ "$(arrows)" = "$AT" ] && [ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(arrows) $(teach_shown)" "$AT 1" "the arrow is drawn on the button"
# The app scrolls its content down 40 points: the arrow follows.
echo "scroll -40" >&6
DOWN="$NX,$((NY + 40)),$NW,$NH"
rig_wait '[ "$(arrows)" = "$DOWN" ]' 10 || rig_assert_eq "$(arrows)" "$DOWN" "the arrow followed the button"
# Scrolled out of its window: the arrow goes, and nothing is drawn.
echo "scroll 140" >&6
rig_wait '[ -z "$(arrows)" ] && [ "$(teach_any)" = 0 ]' 10 || rig_assert_eq "$(arrows) $(teach_any)" " 0" "the arrow went with the button"
# Back in view: the same button, the arrow again.
echo "scroll -140" >&6
rig_wait '[ "$(arrows)" = "$DOWN" ] && [ "$(teach_shown)" = 1 ]' 10 || rig_assert_eq "$(arrows) $(teach_shown)" "$DOWN 1" "the arrow came back with the button"
touch "$TMP/teach-done"
wait "$DRIVE_PID" 2>/dev/null || true
teach '{"marks":[]}' >/dev/null
rig_wait '[ "$(teach_any)" = 0 ]' 10 || rig_assert_eq "$(teach_any)" 0 "cleared at the end"
echo "ok: arrow_tracks_save_after_scroll"

session_quiet
echo "teach_layer OK"
