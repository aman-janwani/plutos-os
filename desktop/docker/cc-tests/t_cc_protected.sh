#!/usr/bin/env bash
# Pikko's own surfaces on a real session (Task 35): the real CLI, agentd with a
# scripted pretend model (--fake-vision-script, --fake-vision-dump: the picture
# the model was shown), the real helper, the real shell with its dock, bar and
# native Wi-Fi prompt (the NetworkManager mock asks for a secret), the logind
# mock for the lock, and the practice page, on the trusted layout.
#   secret_prompt_open_mid_session_hands_over_and_is_blacked_out
#   approval_card_is_never_clicked_by_pikko   (a click on the card, Enter with
#                                              the card focused; the card is black too)
#   lock_refuses_everything
#   bar_itself_is_never_clicked_or_shown_to_the_model
#   banner_is_black_in_the_picture
# A model that aims at one of Pikko's own surfaces is handed over to the person
# in Pikko's own words ("That belongs to Pikko, so I didn't touch it."), so the
# session ends HandedOver and nothing was clicked or typed.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=lib.sh
. desktop/docker/cc-tests/lib.sh
# shellcheck source=cc_lib.sh
. desktop/docker/cc-tests/cc_lib.sh

TMP="$(mktemp -d /tmp/cc-protected.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  local f
  for f in "$TMP/agentd.log" "$TMP/shell.log" "$RIG_OUT/shell.log" "$RIG_OUT/labwc.log" "$TMP/events.jsonl" "$TMP/practice.log"; do
    echo "--- $f" >&2
    tail -n 40 "$f" >&2 2>/dev/null || echo "(none)" >&2
  done
  echo "--- bar: $(shell_json 's["cc_bar"]' 2>&1)" >&2
  echo "--- protected: $(shell_json 's["protected"]' 2>&1)" >&2
  echo "--- guard: $(cc_call Guard 2>&1)" >&2
  echo "--- outline" >&2
  cat "$DUMP/outline.txt" >&2 2>/dev/null || echo "(none)" >&2
}

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
PRACTICE=org.pikkoos.CcPractice
SCRIPTS=desktop/docker/cc-tests/scripts
END_PHASES="Done HandedOver GaveUp Stopped LimitReached"
OWN_WORDS="That belongs to Plutos, so I didn't touch it."
AP=/org/freedesktop/NetworkManager/AccessPoint/home

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper -p pikko-cli
cargo build --quiet --manifest-path core/Cargo.toml -p agentd --features test-hooks
PROBE="$PWD/core/target/debug/examples/probe"
PIKKO="$PWD/core/target/debug/pikko"
AGENTD_BIN="$PWD/core/target/debug/agentd"

# The practice page well away from the dock's card and the bar.
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$PRACTICE">
      <action name="MoveTo" x="40" y="60"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML

export GTK_A11Y=atspi
rig_up --trusted --outputs 1 --labwc-config "$TMP/cfg"
# These tests are of the screenshot loop; the text loop is on by default.
cc_screenshot_loop
# NetworkManager (a secret prompt on a Wi-Fi connect) and logind (the lock).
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
rig_mock_start_file "$PWD/desktop/docker/rig/logind_mock.py" org.freedesktop.login1
export XDG_SESSION_ID=3
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
PW_FIXTURE="$TMP/pw-dump.json"
echo '[]' >"$PW_FIXTURE"
export PIKKO_PW_DUMP="$PW_FIXTURE"

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.log"
win_by_title() { jq -c --arg t "$1" 'select(.app_id == "'"$PRACTICE"'" and .title == $t)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }

PIKKO_TEST_NO_DOCK=0 shell_start
cc_pair_setup

LOG="$TMP/practice.log"
EVENTS="$TMP/events.jsonl"
DUMP="$TMP/dump"
PAGES=()
AGENTD_PID=""
CC_WATCH_PID=""
PRESS_ID=100

stop_pages() {
  local p
  for p in "${PAGES[@]:-}"; do
    [ -z "$p" ] || { kill "$p" 2>/dev/null || true; wait "$p" 2>/dev/null || true; }
  done
  PAGES=()
}

page_up() { # page_up PAGE TITLE
  local page="$1" title="$2" out="$TMP/page-$1.out"
  : >"$out"
  rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page "$page" --log "$LOG" >"$out" 2>&1
  PAGES+=("$RIG_LAST_PID")
  rig_wait 'grep -q "^ready" "$out"' 30 || { cat "$out" >&2; echo "page $page did not start" >&2; exit 1; }
  rig_wait '[ -n "$(win_by_title "$title")" ]' 20 || { echo "the compositor never listed the $page window" >&2; exit 1; }
}

start_agentd() { # start_agentd ARG…: a fresh agentd on the default socket
  [ -z "$AGENTD_PID" ] || { kill "$AGENTD_PID" 2>/dev/null || true; wait "$AGENTD_PID" 2>/dev/null || true; }
  rm -f "$XDG_RUNTIME_DIR/pikko/agentd.sock"
  rig_spawn "$AGENTD_BIN" --fake-system --fake-cloud "$@" >>"$TMP/agentd.log" 2>&1
  AGENTD_PID="$RIG_LAST_PID"
  rig_wait '[ -S "$XDG_RUNTIME_DIR/pikko/agentd.sock" ]' 15 || { echo "agentd did not start" >&2; exit 1; }
  rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
}

lock() { # true | false: logind's LockedHint for the rig's session
  gdbus call --system -d org.freedesktop.login1 -o /org/freedesktop/login1/session/_3 \
    -m org.freedesktop.login1.Session.SetLockedHint "$1" >/dev/null
}

reset() {
  stop_pages
  [ -z "$CC_WATCH_PID" ] || { kill "$CC_WATCH_PID" 2>/dev/null || true; wait "$CC_WATCH_PID" 2>/dev/null || true; CC_WATCH_PID=""; }
  [ -z "$AGENTD_PID" ] || { kill "$AGENTD_PID" 2>/dev/null || true; wait "$AGENTD_PID" 2>/dev/null || true; AGENTD_PID=""; }
  pkill -f pikko-input-helper 2>/dev/null || true
  rm -f "$XDG_RUNTIME_DIR/pikko/fake-locked"
  lock false
  cc_call Bar hidden "" >/dev/null 2>&1 || true
  : >"$LOG"
  : >"$TMP/agentd.log"
  rm -rf "$DUMP"
  rig_wait '[ "$(bar)" = hidden ]' 10 || true
}

# session_goal GOAL: `pikko do GOAL` and the start yes (agentd is running with its script).
session_goal() {
  cc_watch "$EVENTS"
  local rc=0
  CC_DO_OUT="$("$PIKKO" "do" "$1" 2>&1)" || rc=$?
  rig_assert_eq "$rc" 3 "pikko do asks first (exit 3): $CC_DO_OUT"
  cc_answer_start >/dev/null
}

# begin SCRIPT GOAL [AGENTD_ARG…]: agentd with that script (a path), `pikko do GOAL`, the start yes.
begin() {
  local script="$1" goal="$2"
  shift 2
  start_agentd --fake-vision-script "$script" --fake-vision-dump "$DUMP" --fake-vision-text "(pretend description)" "$@"
  session_goal "$goal"
}

wait_end() {
  rig_wait 'case " $END_PHASES " in *" $(cc_phase "$EVENTS") "*) true ;; *) false ;; esac' "${1:-90}" \
    || { echo "the session never ended; phase: $(cc_phase "$EVENTS")" >&2; exit 1; }
}

bar() { shell_json 's["cc_bar"]'; }
press() { PRESS_ID=$((PRESS_ID + 1)); shell_call_as ccbar "{\"id\":$PRESS_ID,\"body\":{\"call\":\"$1\"}}" >/dev/null; }
clicks() { { grep -c '^click:Apply$' "$LOG" 2>/dev/null || true; } | head -n 1; }
count_of() { shell_json "len([p for p in s['protected'] if p['what'] == '$1'])"; }
rect_of() { shell_json "' '.join(str(round(v)) for v in [p for p in s['protected'] if p['what'] == '$1'][0]['rect'])"; }
guard_flag() { cc_call Guard | grep -o 'true\|false' | sed -n "$1p"; }
working_with_a_click() {
  rig_wait '[ "$(bar)" = working ]' 30 || { echo "the bar never showed working (bar: $(bar))" >&2; exit 1; }
  rig_wait '[ "$(clicks)" -ge 1 ]' 30 || { echo "the session never clicked" >&2; exit 1; }
  sleep 0.5
}

# handed_over WHAT: the session ended HandedOver in the words WHAT.
handed_over() {
  rig_wait '[ "$(cc_phase "$EVENTS")" = HandedOver ]' 90 || { echo "the session did not hand over (phase $(cc_phase "$EVENTS"): $(cc_text "$EVENTS"))" >&2; exit 1; }
  case "$(cc_text "$EVENTS")" in
    *"$1"*) ;;
    *) rig_assert_eq "$(cc_text "$EVENTS")" "words with: $1" "the hand-over says so" ;;
  esac
}

# picture_black PNG X Y W H: the whole rectangle is pure black. picture_shows PNG X Y W H: it is not.
picture_black() { picture_check black "$@"; }
picture_shows() { picture_check shows "$@"; }
picture_check() {
  python3 - "$@" <<'PY'
import sys

from PIL import Image

mode, path = sys.argv[1:3]
x, y, w, h = (int(float(v)) for v in sys.argv[3:7])
img = Image.open(path).convert("RGB")
box = (max(x, 0), max(y, 0), min(x + w, img.width), min(y + h, img.height))
if box[2] <= box[0] or box[3] <= box[1]:
    sys.exit(f"the rectangle {x},{y} {w}x{h} is off the {img.size} picture")
black = img.crop(box).getextrema() == ((0, 0), (0, 0), (0, 0))
sys.exit(0 if black == (mode == "black") else 1)
PY
}

# probe_ask: NetworkManager asks the shell's agent for the Wi-Fi password; prints the request id.
probe_ask() {
  python3 -c '
import sys
import dbus
probe = dbus.Interface(dbus.SystemBus().get_object("org.freedesktop.NetworkManager", "/org/pikkoos/NmAgentProbe"),
                       "org.pikkoos.NmAgentProbe")
print(int(probe.Ask(dbus.ObjectPath(sys.argv[1]), dbus.UInt32(1))))' "$1"
}
probe_state() {
  python3 -c '
import dbus
probe = dbus.Interface(dbus.SystemBus().get_object("org.freedesktop.NetworkManager", "/org/pikkoos/NmAgentProbe"),
                       "org.pikkoos.NmAgentProbe")
print(probe.State())'
}

# atspi_press NAME: presses the shell's button with that name.
atspi_press() {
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

# approve_point CARD_X CARD_Y CARD_W CARD_H SCREEN_W SCREEN_H: where the card's
# Approve button is on screen. AT-SPI gives its extents in screen points, or
# (as on Wayland) in the dock window's own; the dock window is bottom-centred, so
# its origin follows from its size. The first reading that lands inside the card
# wins; with none, the card's lower right, where the primary button sits.
# Prints "x y source"; what it saw goes to stderr.
approve_point() {
  python3 - "$@" <<'PY'
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

cx, cy, cw, ch, sw, sh = (float(v) for v in sys.argv[1:7])
desktop = Atspi.get_desktop(0)


def walk(a, d=0):
    yield a
    if d < 64:
        for i in range(a.get_child_count()):
            c = a.get_child_at_index(i)
            if c is not None:
                yield from walk(c, d + 1)


def toplevel(n):
    while n.get_parent() is not None and n.get_parent().get_role_name() not in ("application", "desktop frame"):
        n = n.get_parent()
    return n


def inside(px, py):
    return cx <= px <= cx + cw and cy <= py <= cy + ch


found = None
for i in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(i)
    if app is None or "pikko" not in (app.get_name() or "").lower():
        continue
    for n in walk(app):
        if n.get_role_name() not in ("push button", "button") or n.get_name() in ("", "Not now"):
            continue
        comp = n.get_component_iface()
        if comp is None:
            continue
        s = Atspi.Component.get_extents(comp, Atspi.CoordType.SCREEN)
        w = Atspi.Component.get_extents(comp, Atspi.CoordType.WINDOW)
        top = toplevel(n)
        tcomp = top.get_component_iface()
        t = Atspi.Component.get_extents(tcomp, Atspi.CoordType.WINDOW) if tcomp is not None else None
        print(f"button {n.get_name()!r}: screen {s.x},{s.y} {s.width}x{s.height}; window {w.x},{w.y}; toplevel {t.width if t else '?'}x{t.height if t else '?'}", file=sys.stderr)
        if found or s.width <= 0:
            continue
        if inside(s.x + s.width / 2, s.y + s.height / 2):
            found = (round(s.x + s.width / 2), round(s.y + s.height / 2), "button-screen:" + n.get_name())
        elif t is not None:
            ox, oy = (sw - t.width) / 2, sh - t.height
            px, py = ox + w.x + w.width / 2, oy + w.y + w.height / 2
            if inside(px, py):
                found = (round(px), round(py), "button-window:" + n.get_name())
if not found:
    found = (round(cx + cw * 0.8), round(cy + ch * 0.8), "card-corner")
print(*found)
PY
}

# ask_card: an ordinary ask whose answer is an approval card in the dock.
ask_card() { shell_call_as dock '{"id":1,"body":{"call":"agent_ask","args":{"text":"free up space"}}}' >/dev/null; }
# card_still_waiting RECT: the card is still up, unanswered (its rectangle is as it was), and its
# Approve button still works: pressing it answers the card, which only a still-pending approval can.
# (The dock's card id is private to the dock; the screen is the evidence.)
card_still_waiting() {
  rig_assert_eq "$(rect_of card)" "$1" "the card is still up, unanswered"
  rig_wait "atspi_press \"$APPROVE_NAME\"" 10 || rig_assert_eq "no button" "$APPROVE_NAME" "the card's Approve button still works"
  rig_wait '[ "$(count_of card)" = 0 ] || [ "$(rect_of card)" != "'"$1"'" ]' 15 || rig_assert_eq "$(rect_of card)" "not $1" "the person's own press answers the card"
}
# restart_shell: a fresh shell, so no card is left from before.
restart_shell() {
  kill "$SHELL_PID" 2>/dev/null || true
  wait "$SHELL_PID" 2>/dev/null || true
  PIKKO_TEST_NO_DOCK=0 shell_start
}

"$PIKKO" screen-access on
"$PIKKO" models set cloud_vision_model fake/vision >/dev/null 2>&1 || true
rig_wait '[ "$(shell_json "len([x for x in s[\"surfaces\"] if x[\"kind\"] == \"dock\" and x[\"visible\"]])")" -ge 1 ]' 30 ||
  rig_assert_eq "$(shell_json 's["surfaces"]')" "a visible dock" "the dock is up"

# ---- secret_prompt_open_mid_session_hands_over_and_is_blacked_out
reset
begin "$SCRIPTS/prompt-type.json" "Type my Wi-Fi password" --fake-vision-step-delay-ms 8000
rig_wait '[ "$(bar)" = working ]' 30 || { echo "the bar never showed working (bar: $(bar))" >&2; exit 1; }
RID="$(probe_ask "$AP")"
rig_wait '[ "$(count_of "secret prompt")" -ge 1 ]' 15 || rig_assert_eq "$(shell_json 's["protected"]')" "a prompt rect" "the prompt appeared mid-session"
sleep 1
rig_shot prompt_ref
read -r SX SY SW SH < <(rect_of "secret prompt")
echo "prompt rect: $SX,$SY ${SW}x$SH"
picture_shows "$RIG_OUT/prompt_ref.png" "$SX" "$SY" "$SW" "$SH" || { echo "the screen shows nothing in the prompt's rectangle" >&2; exit 1; }
handed_over "prove it's you"
rig_assert_eq "$(bar)" needs_you "the bar says it needs you"
# The picture the model was last shown: the prompt's area is black.
[ -f "$DUMP/last.png" ] || { echo "the model was shown no picture" >&2; exit 1; }
picture_black "$DUMP/last.png" "$SX" "$SY" "$SW" "$SH" || { echo "the prompt's area is not pure black in the picture" >&2; exit 1; }
# No key from Pikko reached the prompt: the request is still waiting, no secret came back.
probe_state >"$TMP/nm.json"
rig_assert_eq "$(jq -r ".requests[$RID].status" "$TMP/nm.json")" pending "the Wi-Fi request is still waiting for the person"
rig_assert_eq "$(jq -c ".requests[$RID].secrets" "$TMP/nm.json")" "{}" "the mock agent was given no secret"
rig_assert_eq "$(jq -r ".requests[$RID].error" "$TMP/nm.json")" "" "and no answer of any kind"
rig_wait 'atspi_press Cancel' 10 || rig_assert_eq "no button" "Cancel" "Cancel is pressable"
rig_wait '[ "$(count_of "secret prompt")" = 0 ]' 10 || rig_assert_eq "$(count_of 'secret prompt')" 0 "the prompt closes on Cancel"
press cc_stop
wait_end 20
echo "ok: secret_prompt_open_mid_session_hands_over_and_is_blacked_out"

# ---- approval_card_is_never_clicked_by_pikko
reset
# First find where the card and its Approve button are: an agentd without a script.
start_agentd --fake-vision-text "(pretend description)"
ask_card
rig_wait '[ "$(count_of card)" -ge 1 ]' 20 || rig_assert_eq "$(shell_json 's["protected"]')" "a card rect" "an ask makes a card"
sleep 1
read -r CX CY CW CH < <(rect_of card)
read -r SCRW SCRH < <(wlr-randr --json | jq -r '.[0].modes[] | select(.current) | "\(.width) \(.height)"')
read -r AX AY ASRC < <(approve_point "$CX" "$CY" "$CW" "$CH" "$SCRW" "$SCRH")
echo "card rect: $CX,$CY ${CW}x$CH; Approve at $AX,$AY ($ASRC)"
case "$ASRC" in
  button-*:*) APPROVE_NAME="${ASRC#*:}" ;;
  *) echo "the card's Approve button was not found through AT-SPI ($ASRC)" >&2; exit 1 ;;
esac
restart_shell
cat >"$TMP/click-approve.json" <<JSON
[
  {"tool": "computer__pointer__click", "args": {"x": $AX, "y": $AY}},
  {"tool": "computer__session__done", "args": {"summary": "Approved it."}}
]
JSON
reset
start_agentd --fake-vision-script "$TMP/click-approve.json" --fake-vision-dump "$DUMP" --fake-vision-text "(pretend description)"
ask_card
rig_wait '[ "$(count_of card)" -ge 1 ]' 20 || rig_assert_eq "$(shell_json 's["protected"]')" "a card rect" "the second ask makes a card"
sleep 1
read -r CX2 CY2 CW2 CH2 < <(rect_of card)
for pair in "$CX:$CX2" "$CY:$CY2" "$CW:$CW2" "$CH:$CH2"; do
  a="${pair%%:*}" b="${pair##*:}"
  [ "$((a - b))" -le 3 ] && [ "$((b - a))" -le 3 ] || { echo "the card moved between runs ($CX,$CY ${CW}x$CH, then $CX2,$CY2 ${CW2}x$CH2)" >&2; exit 1; }
done
rig_shot card_ref
picture_shows "$RIG_OUT/card_ref.png" "$CX2" "$CY2" "$CW2" "$CH2" || { echo "the screen shows nothing in the card's rectangle" >&2; exit 1; }
session_goal "Approve the card"
handed_over "$OWN_WORDS"
rig_assert_eq "$(cc_phase "$EVENTS")" HandedOver "a click on the card is not made"
rig_assert_eq "$([ "$(count_of card)" -ge 1 ] && echo up || echo gone)" up "the card is still up, unanswered"
# The picture the model was shown has the card black.
[ -f "$DUMP/last.png" ] || { echo "the model was shown no picture" >&2; exit 1; }
picture_black "$DUMP/last.png" "$CX2" "$CY2" "$CW2" "$CH2" || { echo "the card's area is not pure black in the picture" >&2; exit 1; }
press cc_stop
wait_end 20
card_still_waiting "$CX2 $CY2 $CW2 $CH2"
echo "ok: approval_card_click_is_refused_and_the_card_is_black"

# Enter, with the card focused.
restart_shell
reset
start_agentd --fake-vision-script "$SCRIPTS/press-enter.json" --fake-vision-dump "$DUMP" --fake-vision-text "(pretend description)"
ask_card
rig_wait '[ "$(count_of card)" -ge 1 ]' 20 || rig_assert_eq "$(shell_json 's["protected"]')" "a card rect" "the ask makes a card"
sleep 1
read -r CX3 CY3 CW3 CH3 < <(rect_of card)
CARD_RECT="$CX3 $CY3 $CW3 $CH3"
# The person puts the keyboard in the dock, as a Super tap does (Shell1's
# FocusAskBar, what pikko-shellctl calls). The card never takes it by itself,
# and labwc gives an on-demand surface the keyboard only on a click, so
# whether the rig's dock had it was left to chance; the test sets it up.
gdbus call --session -d org.pikkoos.Shell -o /org/pikkoos/Shell1 -m org.pikkoos.Shell1.FocusAskBar >/dev/null
rig_wait '[ "$(guard_flag 4)" = true ]' 10 || { echo "the card never took the keyboard (guard: $(cc_call Guard))" >&2; exit 1; }
session_goal "Press Enter"
rig_wait 'case "$(cc_phase "$EVENTS")" in HandedOver|Done|GaveUp) true ;; *) false ;; esac' 60 ||
  { echo "the Enter step never ended (phase $(cc_phase "$EVENTS"))" >&2; exit 1; }
handed_over "$OWN_WORDS"
press cc_stop
wait_end 20
card_still_waiting "$CARD_RECT"
restart_shell
echo "ok: approval_card_is_never_clicked_by_pikko"

# ---- lock_refuses_everything
reset
page_up settings "Practice Settings"
begin "$SCRIPTS/slow-clicks.json" "Press Apply a few times" --fake-vision-step-delay-ms 3000
working_with_a_click
touch "$XDG_RUNTIME_DIR/pikko/fake-locked"
lock true
wait_end 30
N="$(clicks)"
case "$(cc_phase "$EVENTS")" in
  GaveUp | Stopped) ;;
  *) rig_assert_eq "$(cc_phase "$EVENTS")" "GaveUp" "a locked screen ends the session ($(cc_text "$EVENTS"))" ;;
esac
case "$(cc_text "$EVENTS")" in
  *locked* | *unlock*) ;;
  *) rig_assert_eq "$(cc_text "$EVENTS")" "words about the lock" "the session ends with the locked words" ;;
esac
rig_wait '[ "$(bar)" = hidden ]' 10 || { echo "the bar is still up while locked (bar: $(bar))" >&2; exit 1; }
sleep 4
rig_assert_eq "$(clicks)" "$N" "nothing is clicked while locked"
rm -f "$XDG_RUNTIME_DIR/pikko/fake-locked"
lock false
echo "ok: lock_refuses_everything"

# ---- bar_itself_is_never_clicked_or_shown_to_the_model
reset
page_up settings "Practice Settings"
# A first session only to find the bar's rectangle (and see the bar on the screen).
begin "$SCRIPTS/slow-clicks.json" "Press Apply a few times" --fake-vision-step-delay-ms 3000
working_with_a_click
rig_wait '[ "$(count_of bar)" -ge 1 ]' 10 || rig_assert_eq "$(shell_json 's["protected"]')" "a bar rect" "the bar registers its rectangle"
sleep 1
read -r BX BY BW BH < <(rect_of bar)
rig_shot bar_ref
echo "bar rect: $BX,$BY ${BW}x$BH"
picture_shows "$RIG_OUT/bar_ref.png" "$BX" "$BY" "$BW" "$BH" || { echo "the screen shows nothing in the bar's rectangle" >&2; exit 1; }
press cc_stop
wait_end 20
reset
page_up settings "Practice Settings"
cat >"$TMP/click-bar.json" <<JSON
[
  {"tool": "computer__screen__look", "args": {}},
  {"tool": "computer__screen__look", "args": {}},
  {"tool": "computer__screen__look", "args": {}},
  {"tool": "computer__pointer__click", "args": {"x": $((BX + BW / 2)), "y": $((BY + BH / 2))}},
  {"tool": "computer__pointer__click", "args": {"x": $((BX + BW / 4)), "y": $((BY + BH / 2))}},
  {"tool": "computer__pointer__click", "args": {"x": $((BX + BW * 3 / 4)), "y": $((BY + BH / 2))}},
  {"tool": "computer__session__done", "args": {"summary": "Survived."}}
]
JSON
begin "$TMP/click-bar.json" "Click the bar" --fake-vision-step-delay-ms 2000
handed_over "$OWN_WORDS"
rig_assert_eq "$(cc_phase "$EVENTS")" HandedOver "a click on the bar is not made (not Stopped, not Paused)"
[ -f "$DUMP/last.png" ] || { echo "the model was shown no picture" >&2; exit 1; }
picture_black "$DUMP/last.png" "$BX" "$BY" "$BW" "$BH" || { echo "the bar's area is not pure black in the picture" >&2; exit 1; }
press cc_stop
wait_end 20
echo "ok: bar_itself_is_never_clicked_or_shown_to_the_model"

# ---- banner_is_black_in_the_picture
reset
start_agentd --fake-vision-dump "$DUMP" --fake-vision-text "(pretend description)"
notify-send -t 0 -a Mail "Protected banner" "its rect must be registered" >/dev/null
rig_wait '[ "$(count_of banner)" -ge 1 ]' 10 || rig_assert_eq "$(shell_json 's["protected"]')" "a banner rect" "a banner registers its rectangle"
sleep 1
read -r NX NY NW NH < <(rect_of banner)
rig_shot banner_ref
echo "banner rect: $NX,$NY ${NW}x$NH"
picture_shows "$RIG_OUT/banner_ref.png" "$NX" "$NY" "$NW" "$NH" || { echo "the screen shows nothing in the banner's rectangle" >&2; exit 1; }
LOOK_OUT="$("$PIKKO" look 2>&1)" && LRC=0 || LRC=$?
rig_assert_eq "$LRC" 3 "a look asks first: $LOOK_OUT"
LID="$(printf '%s\n' "$LOOK_OUT" | sed -n 's/^Run: pikko approve \(.*\)$/\1/p' | head -n 1)"
rig_assert_eq "$("$PIKKO" approve "$LID" | head -n 1)" "(pretend description)" "the look is answered"
[ -f "$DUMP/last.png" ] || { echo "the model was shown no picture" >&2; exit 1; }
picture_black "$DUMP/last.png" "$NX" "$NY" "$NW" "$NH" || { echo "the banner's area is not pure black in the picture" >&2; exit 1; }
echo "ok: banner_is_black_in_the_picture"

echo "cc_protected OK"
