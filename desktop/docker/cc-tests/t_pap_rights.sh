#!/usr/bin/env bash
# The apps' rights end to end (Task 24): the real shell gives the compositor
# the rights, agentd asks on an app's first use in the text loop, and the
# person's answer reaches the compositor through the shell.
#   unknown_app_hidden_until_yes   an app with its own tree (the probe, in its
#                                  own app unit) gets no scene and is read by
#                                  pictures until "Always"; then its tree is read
#                                  and pressed, and the shell has saved the answer
#   rig_practice_app_is_pre_granted  the rig's practice app is never asked about
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=lib.sh
. desktop/docker/cc-tests/lib.sh

TMP="$(mktemp -d /tmp/cc-pap-rights.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  local f
  for f in "$TMP/agentd.log" "$RIG_OUT/shell.log" "$RIG_OUT/labwc.log" "$TMP/events.jsonl" "$TMP/app.out" "$TMP/app.err" "$TMP/steps.jsonl" "$TMP/page.out"; do
    echo "--- $f" >&2
    tail -n 40 "$f" 2>/dev/null | cut -c -1500 >&2 || echo "(none)" >&2
  done
  echo "--- what the model was shown last" >&2
  cat "$TMP/dump/outline.txt" >&2 2>/dev/null || echo "(none)" >&2
  echo "--- pap-rights.toml" >&2
  cat "$RIGHTS" >&2 2>/dev/null || echo "(none)" >&2
}
fail() { echo "$*" >&2; exit 1; }

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
UNKNOWN=org.example.Unknown
QUESTION="Let Plutos see and use Unknown?"
SCRIPTS=desktop/docker/cc-tests/scripts

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-cli
# The test-hook helper reads the app's unit from $CGROUPS (the rig has no
# systemd): a window in no unit is never read (Task 41 ruling).
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
cargo build --quiet --manifest-path core/Cargo.toml -p agentd --features test-hooks
PROBE="$PWD/core/target/debug/examples/probe"
PIKKO="$PWD/core/target/debug/pikko"
AGENTD_BIN="$PWD/core/target/debug/agentd"

# Apps' identities as the test-hook labwc reads them (a file per pid).
CGROUPS="$TMP/cgroups"
mkdir -p "$CGROUPS"
export PIKKO_LABWC_TEST_CGROUP_DIR="$CGROUPS"
as_app() { # UNIT CMD…: CMD as an app in that unit (it execs)
  local unit="$1"
  shift
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/%s\n' "$unit" >"$CGROUPS/$BASHPID"
  exec "$@"
}

export GTK_A11Y=atspi
rig_up --trusted --outputs 1
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
echo '[]' >"$TMP/pw-dump.json"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
RIGHTS="$XDG_CONFIG_HOME/pikko/pap-rights.toml"

# ---- rig_practice_app_is_pre_granted (the file, before anything reads it)
grep -qF '[apps."org.pikkoos.CcPractice"]' "$RIGHTS" || fail "the rig doesn't grant the practice app"
rig_assert_eq "$(grep -c '= true' "$RIGHTS")" 4 "see, see text, act and teach"

shell_start

# The app with a tree of its own, in its own app unit (as the dock starts one).
(as_app "app-pikko-$UNKNOWN@4a4a.service" "$PROBE" pap-tree-provider "$UNKNOWN" "Unknown Mail" "Unknown Mail") \
  >"$TMP/app.out" 2>"$TMP/app.err" &
RIG_PIDS+=("$!")
rig_wait "grep -q '\"mapped\":true' '$TMP/app.out'" 15 || fail "the app's window did not map"

AGENTD_PID=""
start_agentd() { # SCRIPT
  [ -z "$AGENTD_PID" ] || { kill "$AGENTD_PID" 2>/dev/null || true; wait "$AGENTD_PID" 2>/dev/null || true; }
  rm -f "$XDG_RUNTIME_DIR/pikko/agentd.sock"
  mkdir -p "$XDG_RUNTIME_DIR/pikko"
  # agentd --fake-system keeps its config beside its socket.
  printf '[pap]\ntext_loop = true\nsettle_ms = 0\nbench_log = "%s"\n' "$TMP/steps.jsonl" \
    >"$XDG_RUNTIME_DIR/pikko/config.toml"
  : >"$TMP/steps.jsonl"
  rm -rf "$TMP/dump"
  rig_spawn "$AGENTD_BIN" --fake-system --fake-cloud --fake-vision-script "$SCRIPTS/$1" \
    --fake-vision-dump "$TMP/dump" --fake-vision-text "(pretend description)" >>"$TMP/agentd.log" 2>&1
  AGENTD_PID="$RIG_LAST_PID"
  rig_wait '[ -S "$XDG_RUNTIME_DIR/pikko/agentd.sock" ]' 15 || fail "agentd did not start"
  rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
}

EVENTS="$TMP/events.jsonl"
CC_WATCH_PID=""
begin() { # SCRIPT GOAL
  start_agentd "$1"
  [ -z "$CC_WATCH_PID" ] || { kill "$CC_WATCH_PID" 2>/dev/null || true; wait "$CC_WATCH_PID" 2>/dev/null || true; }
  cc_watch "$EVENTS"
  local rc=0
  CC_DO_OUT="$("$PIKKO" "do" "$2" 2>&1)" || rc=$?
  rig_assert_eq "$rc" 3 "pikko do asks first (exit 3): $CC_DO_OUT"
  cc_answer_start >/dev/null
}
wait_end() {
  rig_wait 'case " Done HandedOver GaveUp Stopped LimitReached " in *" $(cc_phase "$EVENTS") "*) true ;; *) false ;; esac' "${1:-120}" \
    || fail "the session never ended; phase: $(cc_phase "$EVENTS")"
}
# Each step's path (screenshot or pap), the calibration call (step 0) aside.
paths() { jq -r 'select(.step > 0) | .path' "$TMP/steps.jsonl" 2>/dev/null || true; }

"$PIKKO" screen-access on
"$PIKKO" models set cloud_vision_model fake/vision >/dev/null 2>&1 || true

# ---- unknown_app_hidden_until_yes
begin pap-rights-unknown.json "Write a new note in the unknown app"
rig_wait '"$PIKKO" pending | grep -qF "$QUESTION"' 60 || { "$PIKKO" pending >&2; fail "no first-use question"; }
ID="$("$PIKKO" pending | grep -F "$QUESTION" | head -n 1 | cut -d' ' -f1)"
"$PIKKO" pending | grep -qF "It will read what Unknown shows and can press its buttons, asking first for anything risky." \
  || fail "the question's words"
# Until the answer: today's screenshot steps, and nothing of its tree.
rig_wait '[ "$(paths | wc -l)" -ge 2 ]' 30 || fail "the session took no steps while asking"
paths | grep -qx screenshot || fail "no screenshot step while the question was open: $(paths | tr '\n' ' ')"
if paths | grep -qx pap; then fail "a text step before the answer: $(paths | tr '\n' ' ')"; fi
if grep -qF "New note" "$TMP/dump/outline.txt" 2>/dev/null; then fail "the app's tree reached the model before the yes"; fi
if grep -qF "$UNKNOWN" "$RIGHTS"; then fail "the app was saved before the answer"; fi
# Asked once.
rig_assert_eq "$("$PIKKO" pending | grep -cF "$QUESTION")" 1 "one question"

"$PIKKO" approve --always "$ID" >/dev/null
rig_wait 'jq -e "select(.type == \"pap_grant\") | .data | select(.app_id == \"$UNKNOWN\" and .until == \"always\" and .rights == 23)" "$EVENTS" >/dev/null' 15 \
  || fail "no pap_grant event"
# The shell saved it, keeping what was there.
rig_wait 'grep -qF "[apps.\"$UNKNOWN\"]" "$RIGHTS"' 15 || fail "the shell didn't save the answer"
grep -qF '[apps."org.pikkoos.CcPractice"]' "$RIGHTS" || fail "the shell lost the practice app's entry"
# The compositor gives the scene: its tree is read, and "New note" pressed by name.
wait_end
rig_assert_eq "$(cc_phase "$EVENTS")" Done "the session reads the app after the yes ($(cc_text "$EVENTS"))"
paths | tail -n 1 | grep -qx pap || fail "the last step wasn't a text step: $(paths | tr '\n' ' ')"
grep -qF '"pressed"' "$TMP/app.out" || fail "the app was never pressed: $(tail -n 5 "$TMP/app.out")"
rig_assert_eq "$("$PIKKO" pending --ids | wc -l)" 0 "nothing left waiting"
echo "ok: unknown_app_hidden_until_yes"

# ---- rig_practice_app_is_pre_granted (and Always outlives its session)
"$PIKKO" stop >/dev/null 2>&1 || true
rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page mail --log "$TMP/practice.log" >"$TMP/page.out" 2>&1
rig_wait 'grep -q "^ready" "$TMP/page.out"' 30 || fail "the practice page did not start"
sleep 1
begin pap-rights-done.json "Look at the practice mail"
wait_end
rig_assert_eq "$(cc_phase "$EVENTS")" Done "the session ends Done ($(cc_text "$EVENTS"))"
if jq -e 'select(.type == "question") | .data.summary | startswith("Let Plutos")' "$EVENTS" >/dev/null 2>&1; then
  fail "a first-use question in the rig: $(jq -c 'select(.type == "question")' "$EVENTS")"
fi
rig_assert_eq "$(paths | tr '\n' ' ')" "pap " "one text step, no picture step"
echo "ok: rig_practice_app_is_pre_granted"

echo "pap_rights OK"
