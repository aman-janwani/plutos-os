#!/usr/bin/env bash
# Pause, resume, Stop, Esc Esc and held banners on a real session (Task 34):
# the real CLI, agentd with a scripted pretend model (--fake-vision-script, with
# --fake-vision-step-delay-ms for a slow one), the real helper (test-hooks
# build, so its pause_latency_ms reaches agentd.log), the real shell and bar,
# and the practice pages, on the trusted layout. The rig has no physical
# device: the test-hook labwc takes `hw key` on PIKKO_LABWC_TEST_SOCK (the call
# the libinput handlers make). It takes no key name, so the second Esc of an
# Esc-Esc is a typed one (rig_key Escape) that reaches the focused bar.
#   user_key_pauses_within_100ms_and_session_does_not_act
#   resume_from_the_bar_continues
#   stop_button_ends_the_session_and_hides_the_bar
#   esc_twice_pauses_then_stops
#   stop_while_a_model_call_is_in_flight
#   banners_are_held_during_a_session_and_released_after
#   virtual_input_does_not_pause_its_own_session
#   latch_breaks_a_long_type
#   hardware_key_during_a_look_is_ignored_and_does_not_leak_into_the_next_session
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

TMP="$(mktemp -d /tmp/cc-stop.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  local f
  for f in "$TMP/agentd.log" "$TMP/shell.log" "$RIG_OUT/shell.log" "$RIG_OUT/labwc.log" "$TMP/events.jsonl" "$TMP/practice.log"; do
    echo "--- $f" >&2
    tail -n 40 "$f" >&2 2>/dev/null || echo "(none)" >&2
  done
  echo "--- bar: $(shell_json 's["cc_bar"]' 2>&1)" >&2
}

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
PRACTICE=org.pikkoos.CcPractice
SCRIPTS=desktop/docker/cc-tests/scripts
END_PHASES="Done HandedOver GaveUp Stopped LimitReached"

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-cli
cargo build --quiet --manifest-path core/Cargo.toml -p agentd --features test-hooks
# The helper last: with test-hooks it prints pause_latency_ms (agentd starts it
# from beside itself and shares its stderr).
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks
PROBE="$PWD/core/target/debug/examples/probe"
PIKKO="$PWD/core/target/debug/pikko"
AGENTD_BIN="$PWD/core/target/debug/agentd"

export PIKKO_LABWC_TEST_SOCK="$TMP/hook.sock"
export GTK_A11Y=atspi
rig_up --trusted --outputs 1
# These tests are of the screenshot loop; the text loop is on by default.
cc_screenshot_loop
rig_wait '[ -S "$PIKKO_LABWC_TEST_SOCK" ]' 10 || { echo "no test socket" >&2; exit 1; }
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
PW_FIXTURE="$TMP/pw-dump.json"
echo '[]' >"$PW_FIXTURE"
export PIKKO_PW_DUMP="$PW_FIXTURE"

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.log"
win_by_title() { jq -c --arg t "$1" 'select(.app_id == "'"$PRACTICE"'" and .title == $t)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }

shell_start
cc_pair_setup

# hw KIND: the compositor's hardware-event hook (what the libinput handlers call).
hw() {
  python3 - "$PIKKO_LABWC_TEST_SOCK" "hw $1" <<'PY'
import socket
import sys

s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall((sys.argv[2] + "\n").encode())
PY
}

LOG="$TMP/practice.log"
EVENTS="$TMP/events.jsonl"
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

start_agentd() {
  [ -z "$AGENTD_PID" ] || { kill "$AGENTD_PID" 2>/dev/null || true; wait "$AGENTD_PID" 2>/dev/null || true; }
  rm -f "$XDG_RUNTIME_DIR/pikko/agentd.sock"
  rig_spawn "$AGENTD_BIN" --fake-system --fake-cloud "$@" >>"$TMP/agentd.log" 2>&1
  AGENTD_PID="$RIG_LAST_PID"
  rig_wait '[ -S "$XDG_RUNTIME_DIR/pikko/agentd.sock" ]' 15 || { echo "agentd did not start" >&2; exit 1; }
}

reset() {
  stop_pages
  [ -z "$CC_WATCH_PID" ] || { kill "$CC_WATCH_PID" 2>/dev/null || true; wait "$CC_WATCH_PID" 2>/dev/null || true; CC_WATCH_PID=""; }
  [ -z "$AGENTD_PID" ] || { kill "$AGENTD_PID" 2>/dev/null || true; wait "$AGENTD_PID" 2>/dev/null || true; AGENTD_PID=""; }
  pkill -f pikko-input-helper 2>/dev/null || true
  cc_call Bar hidden "" >/dev/null 2>&1 || true
  : >"$LOG"
  : >"$TMP/agentd.log"
  rig_wait '[ "$(bar)" = hidden ]' 10 || true
}

# begin SCRIPT GOAL [AGENTD_ARG…]: agentd with that script, a watcher, `pikko do GOAL`, the start yes.
begin() {
  local script="$1" goal="$2"
  shift 2
  start_agentd --fake-vision-script "$SCRIPTS/$script" --fake-vision-text "(pretend description)" "$@"
  rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
  cc_watch "$EVENTS"
  local rc=0
  CC_DO_OUT="$("$PIKKO" "do" "$goal" 2>&1)" || rc=$?
  rig_assert_eq "$rc" 3 "pikko do asks first (exit 3): $CC_DO_OUT"
  cc_answer_start >/dev/null
}

wait_end() {
  rig_wait 'case " $END_PHASES " in *" $(cc_phase "$EVENTS") "*) true ;; *) false ;; esac' "${1:-90}" \
    || { echo "the session never ended; phase: $(cc_phase "$EVENTS")" >&2; exit 1; }
}

bar() { shell_json 's["cc_bar"]'; }
every_bar() { shell_json "len([x for x in s['surfaces'] if x['kind'] == 'ccbar'])"; }
clicks() { { grep -c '^click:Apply$' "$LOG" 2>/dev/null || true; } | head -n 1; }
paused_ever() { jq -e 'select(.type == "session" and .data.phase == "paused")' "$EVENTS" >/dev/null 2>&1; }
# press CALL: the bar's own button, as its page presses it.
press() { PRESS_ID=$((PRESS_ID + 1)); shell_call_as ccbar "{\"id\":$PRESS_ID,\"body\":{\"call\":\"$1\"}}" >/dev/null; }
now_ms() { python3 -c "import time; print(int(time.time()*1000))"; }
# latency: the helper's last pause_latency_ms in agentd.log.
latency() { grep '^pause_latency_ms=' "$TMP/agentd.log" | tail -n 1 | cut -d= -f2; }
# working_with_a_click: the session is working and has made its first click (the bar is armed).
working_with_a_click() {
  rig_wait '[ "$(bar)" = working ]' 30 || { echo "the bar never showed working (bar: $(bar))" >&2; exit 1; }
  rig_wait '[ "$(clicks)" -ge 1 ]' 30 || { echo "the session never clicked" >&2; exit 1; }
  sleep 0.5 # the helper's input watcher has answered
}

"$PIKKO" screen-access on
"$PIKKO" models set cloud_vision_model fake/vision >/dev/null 2>&1 || true

# ---- user_key_pauses_within_100ms_and_session_does_not_act
reset
page_up settings "Practice Settings"
begin slow-clicks.json "Press Apply a few times" --fake-vision-step-delay-ms 3000
working_with_a_click
hw key
rig_wait '[ "$(bar)" = paused ]' 5 || { echo "no paused bar after a hardware key (bar: $(bar))" >&2; exit 1; }
rig_wait '[ -n "$(latency)" ]' 5 || { echo "the helper printed no pause_latency_ms" >&2; exit 1; }
echo "pause_latency_ms=$(latency)"
[ "$(latency)" -le 100 ] || { echo "pause_latency_ms=$(latency), want <= 100" >&2; exit 1; }
rig_wait '[ "$(cc_phase "$EVENTS")" = Paused ]' 10 || { echo "the session did not pause (phase $(cc_phase "$EVENTS"))" >&2; exit 1; }
N="$(clicks)"
sleep 8 # more than two model calls come back while paused
rig_assert_eq "$(clicks)" "$N" "no click while paused"
rig_assert_eq "$(bar)" paused "the bar stays paused"
echo "ok: user_key_pauses_within_100ms_and_session_does_not_act"

# ---- resume_from_the_bar_continues
press cc_resume
rig_wait '[ "$(bar)" = working ]' 10 || { echo "Resume did not bring the bar back (bar: $(bar))" >&2; exit 1; }
rig_wait '[ "$(clicks)" -gt "$N" ]' 30 || { echo "the session did not carry on after Resume" >&2; exit 1; }
echo "ok: resume_from_the_bar_continues"

# ---- stop_button_ends_the_session_and_hides_the_bar
press cc_stop
wait_end 20
rig_assert_eq "$(cc_phase "$EVENTS")" Stopped "Stop ends the session"
rig_wait '[ "$(bar)" = hidden ] && [ "$(every_bar)" = 0 ]' 10 || { echo "the bar is still up after Stop (bar: $(bar))" >&2; exit 1; }
N="$(clicks)"
sleep 4
rig_assert_eq "$(clicks)" "$N" "nothing is clicked after Stop"
echo "ok: stop_button_ends_the_session_and_hides_the_bar"

# ---- esc_twice_pauses_then_stops
reset
page_up settings "Practice Settings"
begin slow-clicks.json "Press Apply a few times" --fake-vision-step-delay-ms 3000
working_with_a_click
hw key # the first Esc: any hardware key pauses (the hook takes no key name)
rig_wait '[ "$(bar)" = paused ]' 5 || { echo "the first key did not pause (bar: $(bar))" >&2; exit 1; }
sleep 1 # the bar has the keyboard now
rig_key Escape # the second Esc: typed, so it reaches the focused bar
wait_end 20
rig_assert_eq "$(cc_phase "$EVENTS")" Stopped "the second Esc stops"
rig_wait '[ "$(bar)" = hidden ]' 10 || { echo "the bar is still up after Esc Esc (bar: $(bar))" >&2; exit 1; }
echo "ok: esc_twice_pauses_then_stops"

# ---- stop_while_a_model_call_is_in_flight
reset
page_up settings "Practice Settings"
begin slow-clicks.json "Press Apply a few times" --fake-vision-step-delay-ms 6000
# The first click is the end of the first model call; the second call (6 s) starts at once.
rig_wait '[ "$(clicks)" -ge 1 ]' 60 || { echo "the session never clicked" >&2; exit 1; }
T0="$(now_ms)"
press cc_stop
wait_end 5
T1="$(now_ms)"
echo "Stop took $((T1 - T0)) ms with the model call 6 s long"
[ "$((T1 - T0))" -lt 3000 ] || { echo "Stop waited for the model call" >&2; exit 1; }
rig_assert_eq "$(cc_phase "$EVENTS")" Stopped "Stop in flight ends Stopped"
rig_wait '[ "$(bar)" = hidden ]' 10 || { echo "the bar is still up (bar: $(bar))" >&2; exit 1; }
rig_assert_eq "$(clicks)" 1 "no click before Stop"
sleep 7 # the late answer must not act
rig_assert_eq "$(clicks)" 1 "the late model answer clicked nothing"
echo "ok: stop_while_a_model_call_is_in_flight"

# ---- banners_are_held_during_a_session_and_released_after
reset
page_up settings "Practice Settings"
begin slow-clicks.json "Press Apply a few times" --fake-vision-step-delay-ms 3000
working_with_a_click
HELD0="$(shell_json 's["held"]')"
NOTES0="$(shell_json 's["notifications"]')"
notify-send -a Mail "Held until later" "Shown after the session"
rig_wait '[ "$(shell_json "s[\"held\"]")" = "$((HELD0 + 1))" ]' 10 || { echo "the notification was not held (held $(shell_json 's["held"]'))" >&2; exit 1; }
rig_assert_eq "$(shell_json 's["banners"]')" 0 "no banner during the session"
sleep 1
rig_assert_eq "$(shell_json 's["banners"]')" 0 "still no banner"
press cc_stop
wait_end 20
# "held" counts notifications that arrived under a hold and are still open: the
# one is in the history (it never showed as a banner), and the hold is gone.
rig_wait '[ "$(shell_json "s[\"notifications\"]")" -gt "$NOTES0" ]' 10 || { echo "the held notification is not in the history" >&2; exit 1; }
rig_assert_eq "$(shell_json 's["banners"]')" 0 "the held one does not pop up late"
notify-send -a Mail "After the session" "Shows as a banner again"
rig_wait '[ "$(shell_json "s[\"banners\"]")" = 1 ]' 10 || { echo "banners are still held after Stop" >&2; exit 1; }
echo "ok: banners_are_held_during_a_session_and_released_after"

# ---- virtual_input_does_not_pause_its_own_session
reset
page_up settings "Practice Settings"
begin click-20.json "Press Apply twenty times"
wait_end 120
rig_assert_eq "$(cc_phase "$EVENTS")" Done "twenty of Plutos's own clicks finish ($(cc_text "$EVENTS"))"
rig_assert_eq "$(clicks)" 20 "all twenty clicks landed"
paused_ever && { echo "the session paused itself" >&2; exit 1; }
echo "ok: virtual_input_does_not_pause_its_own_session"

# ---- latch_breaks_a_long_type
reset
page_up mail "Practice Mail"
# The helper holds each key 2 ms (its test seam), so the 2000 characters take
# several seconds to post whatever the machine's speed: without it the helper
# posts all of them within a few milliseconds and the page, which is what the
# count below reads, is only catching up when the key comes.
PIKKO_HELPER_KEY_HOLD_MS=2 begin long-type.json "Write a long note"
rig_wait '[ "$(bar)" = working ]' 30 || { echo "the bar never showed working (bar: $(bar))" >&2; exit 1; }
body() { { grep -c '^field:Body$' "$LOG" 2>/dev/null || true; } | head -n 1; }
# The whole type takes several seconds (see above): a tight loop sends the key the moment
# 100 characters are in, then counts 0.2 s and 2 s later.
read -r N0 N1 N2 < <(python3 - "$PIKKO_LABWC_TEST_SOCK" "$LOG" <<'PY'
import socket
import sys
import time

sock, log = sys.argv[1:3]


def body():
    try:
        return sum(1 for line in open(log) if line == "field:Body\n")
    except FileNotFoundError:
        return 0


t_end = time.monotonic() + 30
while body() < 100:
    if time.monotonic() > t_end:
        sys.exit("typing never started")
n0 = body()
s = socket.socket(socket.AF_UNIX)
s.connect(sock)
s.sendall(b"hw key\n")
time.sleep(0.2)
n1 = body()
time.sleep(2)
print(n0, n1, body())
PY
)
echo "Body had $N0 characters at the key, $N1 0.2 s after it and $N2 two seconds on"
[ "$N0" -lt 2000 ] || { echo "the whole type was in before the key could come" >&2; exit 1; }
[ "$N2" -lt 2000 ] || { echo "the whole 2000 characters were typed: the key did not cut it" >&2; exit 1; }
[ "$((N2 - N1))" -le 2 ] || { echo "typing went on after the key ($N1 -> $N2)" >&2; exit 1; }
rig_wait '[ "$(bar)" = paused ]' 5 || { echo "the bar is not paused (bar: $(bar))" >&2; exit 1; }
press cc_stop
wait_end 20
echo "ok: latch_breaks_a_long_type"

# ---- hardware_key_during_a_look_is_ignored_and_does_not_leak_into_the_next_session
reset
page_up settings "Practice Settings"
start_agentd --fake-vision-script "$SCRIPTS/bluetooth.json" --fake-vision-text "(pretend description)" --fake-vision-delay-ms 1500
rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
cc_watch "$EVENTS"
LOOK_OUT="$("$PIKKO" look 2>&1)" && LRC=0 || LRC=$?
rig_assert_eq "$LRC" 3 "a look asks first: $LOOK_OUT"
LID="$(printf '%s\n' "$LOOK_OUT" | sed -n 's/^Run: pikko approve \(.*\)$/\1/p' | head -n 1)"
"$PIKKO" approve "$LID" >"$TMP/look.out" 2>&1 &
LOOK_PID=$!
rig_wait '[ "$(bar)" = looking ]' 10 || { wait "$LOOK_PID" || true; echo "the bar never showed looking (bar: $(bar))" >&2; exit 1; }
hw key
sleep 0.3
rig_assert_eq "$(bar)" looking "a hardware key during a look leaves the bar looking"
wait "$LOOK_PID"
rig_assert_eq "$(head -n 1 "$TMP/look.out")" "(pretend description)" "the look completes"
rig_wait '[ "$(bar)" = hidden ]' 10 || { echo "the look left the bar up (bar: $(bar))" >&2; exit 1; }
CC_DO_OUT="$("$PIKKO" "do" "Turn Bluetooth on" 2>&1)" && DRC=0 || DRC=$?
rig_assert_eq "$DRC" 3 "pikko do asks first: $CC_DO_OUT"
cc_answer_start >/dev/null
rig_wait '[ "$(bar)" = working ]' 30 || { echo "the next session did not start working (bar: $(bar))" >&2; exit 1; }
wait_end 60
rig_assert_eq "$(cc_phase "$EVENTS")" Done "the next session finishes ($(cc_text "$EVENTS"))"
paused_ever && { echo "the look's key leaked into the next session" >&2; exit 1; }
echo "ok: hardware_key_during_a_look_is_ignored_and_does_not_leak_into_the_next_session"

echo "cc_stop OK"
