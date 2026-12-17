#!/usr/bin/env bash
# The pause latch (Task 22, R6): a real key or the mouse pauses a running
# session within 100 ms, a look is never paused, and Pikko's own virtual input
# never counts. The rig has no physical device, so the test-hook labwc takes
# `hw key|motion|button` on PIKKO_LABWC_TEST_SOCK (the same call the libinput
# handlers make).
#   hardware_event_sets_bar_paused_within_100ms
#   hardware_event_during_look_does_nothing
#   virtual_input_does_not_pause
#   a_wait_ends_at_once_on_input_stop_or_lock (Task 28's live watch)
#   a_wait_for_the_students_press_doesnt_pause (Task 29)
#
# The shell's ComputerControl1 service is Task 20, not built yet, so the helper
# runs with `--fake-guard FILE` in the shell's place; every `Bar` it sends is
# appended to FILE.bars (state and text). Once Task 20 exists this test can
# read the shell's `State().cc_bar` instead; the helper side is the same.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-pause.XXXXXX)"
SESS_PID=""
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { echo "--- helper stderr"; tail -n 40 "$TMP/sess.err" >&2 2>/dev/null; echo "--- bars"; cat "$TMP/guard.json.bars" >&2 2>/dev/null; echo "--- labwc log"; tail -n 30 "$RIG_OUT/labwc.log" >&2; }; exec 7>&- 8<&- 2>/dev/null; [ -z "$SESS_PID" ] || kill "$SESS_PID" 2>/dev/null || true; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
APP=org.pikkoos.CcWin

cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
PROBE="$PWD/core/target/debug/examples/probe"
HELPER="$PWD/core/target/debug/pikko-input-helper"

export PIKKO_LABWC_TEST_SOCK="$TMP/hook.sock"
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$APP">
      <action name="MoveTo" x="100" y="120"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML
rig_up --trusted --labwc-config "$TMP/cfg"
rig_wait '[ -S "$PIKKO_LABWC_TEST_SOCK" ]' 10 || { echo "no test socket" >&2; exit 1; }
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"

# hw KIND: sends `hw KIND` to the compositor's test hook, prints nothing.
hw() {
  python3 - "$PIKKO_LABWC_TEST_SOCK" "hw $1" <<'PY'
import socket
import sys

s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall((sys.argv[2] + "\n").encode())
PY
}

# hw_timed KIND: sends `hw KIND`, prints the ms until FILE.bars has one more
# `paused` line; fails after 2 s.
hw_timed() {
  python3 - "$PIKKO_LABWC_TEST_SOCK" "$1" "$TMP/guard.json.bars" <<'PY'
import socket
import sys
import time

sock, kind, path = sys.argv[1:4]


def paused():
    try:
        return sum(1 for line in open(path) if line.startswith("paused"))
    except FileNotFoundError:
        return 0


before = paused()
s = socket.socket(socket.AF_UNIX)
s.connect(sock)
t0 = time.monotonic()
s.sendall(f"hw {kind}\n".encode())
while time.monotonic() - t0 < 2:
    if paused() > before:
        print(int((time.monotonic() - t0) * 1000))
        sys.exit(0)
    time.sleep(0.001)
sys.exit(1)
PY
}

paused_bars() { { grep -c '^paused' "$TMP/guard.json.bars" 2>/dev/null || true; } | head -n 1; }

echo '{}' >"$TMP/guard.json"
mkfifo "$TMP/sess.in" "$TMP/sess.out"
python3 desktop/docker/rig/helper_session.py "$HELPER" --fake-guard "$TMP/guard.json" <"$TMP/sess.in" >"$TMP/sess.out" 2>"$TMP/sess.err" &
SESS_PID=$!
exec 7>"$TMP/sess.in" 8<"$TMP/sess.out"
ask() { printf '%s\n' "$1" >&7; IFS= read -r -t 30 ANSWER <&8; }
bar() { ask "{\"op\":\"bar\",\"state\":{\"state\":\"$1\"}}"; rig_assert_eq "$(printf "%s" "$ANSWER" | jq -r .kind)" "done" "Bar $1 (helper said: $ANSWER)"; }
events() { ask '{"op":"events"}'; printf '%s' "$ANSWER" | jq -c '.value'; }

# ---- hardware_event_sets_bar_paused_within_100ms
bar working
sleep 0.3 # the watcher is connected and has answered get_last
ms="$(hw_timed key)" || { echo "no Bar(paused) within 2 s of a hardware key" >&2; exit 1; }
echo "hardware key -> Bar(paused) after ${ms} ms (seen from outside)"
[ "$ms" -le 100 ] || { echo "Bar(paused) took ${ms} ms, want <= 100" >&2; exit 1; }
rig_assert_eq "$(grep '^paused' "$TMP/guard.json.bars" | tail -n 1)" "paused Paused: you used the keyboard or mouse." "the bar's words"
rig_wait 'grep -q "^pause_latency_ms=" "$TMP/sess.err"' 3 || { echo "no pause_latency_ms line from the helper" >&2; exit 1; }
LAT="$(grep '^pause_latency_ms=' "$TMP/sess.err" | tail -n 1 | cut -d= -f2)"
echo "helper says pause_latency_ms=$LAT"
[ "$LAT" -le 100 ] || { echo "pause_latency_ms=$LAT, want <= 100" >&2; exit 1; }
rig_assert_eq "$(events)" '["pause"]' "one Pause is queued for the daemon"
rig_assert_eq "$(events)" '[]' "and it is taken once"
hw key; hw motion; sleep 0.3
rig_assert_eq "$(paused_bars)" 1 "more input while paused does not tell the shell again"
rig_assert_eq "$(events)" '[]' "nor queue another Pause"
echo "hardware_event_sets_bar_paused_within_100ms OK"

# ---- hardware_event_during_look_does_nothing
bar looking
hw key; sleep 0.3
rig_assert_eq "$(paused_bars)" 1 "a key during a look does not pause"
rig_assert_eq "$(events)" '[]' "and queues nothing"
bar hidden
bar working
sleep 0.2
rig_assert_eq "$(events)" '[]' "after hidden and working the latch is clear: no Pause"
rig_assert_eq "$(paused_bars)" 1 "nothing was latched by the look"
bar hidden
hw key; sleep 0.3
rig_assert_eq "$(paused_bars)" 1 "a key while hidden does not pause"
echo "hardware_event_during_look_does_nothing OK"

# ---- virtual_input_does_not_pause
bar working
sleep 0.2
"$PROBE" vptr-move 300 300
"$PROBE" vptr-hold clean 100 >/dev/null
sleep 0.5
rig_assert_eq "$(paused_bars)" 1 "Plutos's own virtual pointer does not pause"
rig_assert_eq "$(events)" '[]' "and queues nothing"
echo "virtual_input_does_not_pause OK"

# ---- a_wait_ends_at_once_on_input_stop_or_lock
# A wait (Task 28) is one request; the test sends it, acts, then reads the
# answer. The fake guard's Stop and Pause are lines in FILE.events.
wait_send() { printf '{"op":"pap_wait","cond":"%s","timeout_ms":%s}\n' "$1" "$2" >&7; }
wait_answer() { IFS= read -r -t 30 ANSWER <&8; printf '%s' "$ANSWER"; }
now_ms() { date +%s%3N; }

# The first wait that needs the screen settled starts the accessibility bus
# (the bridge's first look): timed here, then waits are measured warm.
bar working
sleep 0.2
t0="$(now_ms)"
wait_send "settled 100" 3000
got="$(wait_answer)"
echo "first settle wait (cold): $(( $(now_ms) - t0 )) ms: $got"
events >/dev/null
t0="$(now_ms)"
wait_send "settled 1000" 3000
sleep 0.2
hw motion
got="$(wait_answer)"
took=$(( $(now_ms) - t0 ))
rig_assert_eq "$(printf '%s' "$got" | jq -c .value.outcome)" '"interrupted"' "input ends a settle wait (helper said: $got)"
[ "$took" -le 700 ] || { echo "the wait took ${took} ms after input at 200 ms, want it at once" >&2; exit 1; }
rig_assert_eq "$(events)" '["pause"]' "the latch's Pause still reaches the daemon, once"
rig_assert_eq "$(events)" '[]' "and only once"
echo "input during a wait: interrupted after ${took} ms"

bar working
sleep 0.2
wait_send "settled 1000" 3000
sleep 0.2
echo stop >>"$TMP/guard.json.events"
got="$(wait_answer)"
rig_assert_eq "$(printf '%s' "$got" | jq -c .value.outcome)" '"stopped"' "a Stop ends the wait (helper said: $got)"
rig_assert_eq "$(events)" '["stop"]' "the Stop is kept for the daemon"
rig_assert_eq "$(events)" '[]' "and given once"

bar working
sleep 0.2
wait_send "settled 1000" 3000
sleep 0.2
echo '{"locked":true}' >"$TMP/guard.json"
got="$(wait_answer)"
rig_assert_eq "$(printf '%s' "$got" | jq -r .kind)" "error" "a lock mid-wait is refused (helper said: $got)"
case "$got" in *locked*) ;; *) echo "the refusal doesn't say locked: $got" >&2; exit 1 ;; esac
echo '{}' >"$TMP/guard.json"
echo "a_wait_ends_at_once_on_input_stop_or_lock OK"

# ---- a_wait_for_the_students_press_doesnt_pause
# A wait for the student's own press: their key is what it waits for, so it
# neither pauses the session nor ends the wait. Nothing here sends trees, so
# the press is never counted and the wait times out.
bar working
sleep 0.2
events >/dev/null
before="$(paused_bars)"
wait_send "pressed save" 800
sleep 0.2
hw key
got="$(wait_answer)"
rig_assert_eq "$(printf '%s' "$got" | jq -c .value.outcome)" '"timed_out"' "the student's key doesn't end a pressed wait (helper said: $got)"
rig_assert_eq "$(paused_bars)" "$before" "nor pause the session"
rig_assert_eq "$(events)" '[]' "nor queue a Pause"
hw key; sleep 0.3
rig_assert_eq "$(events)" '["pause"]' "after the wait, a key pauses again"
echo "a_wait_for_the_students_press_doesnt_pause OK"

echo "pause_latch OK"
