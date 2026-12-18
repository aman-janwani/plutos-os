#!/usr/bin/env bash
# Session test: native slots and the password field (SP3 Task 9). The test
# page (PIKKO_TESTPAGE_PROBE=slot) reports a slot rect through
# surface_set_native_slot; the host draws a native GTK password entry there.
# Checks: the entry sits at that rect (the host's own geometry, a pixel inside
# it that is not the page's ink, and the AT-SPI tree: role "password text",
# name "Password"); the page's DOM has no password input; a Lock surface
# calling outside its namespace is NotAllowed; an empty Enter does not submit;
# typed text is gone from the entry after Enter. Then pikko-web-host's GTK
# slot tests (place_clamps_into_window, place_follows_resize and the password
# field's rules) run on the same display.
# The throwaway text typed here is generated per run and never stored.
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

INK="#0E1116"
# The slot rect the test page reports is x=40 y=100 300x40 (desktop/ui/src/surfaces/testpage).

shell_build
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-web-host --tests
rig_up
PIKKO_TESTPAGE_PROBE=slot shell_start
shell_test OpenTestPage

slot_state() { shell_test NativeSlotState test_page; }
slot_rect() {
  json_get "$(slot_state)" 'j["slots"][0]["slot"], j["slots"][0]["x"], j["slots"][0]["y"], j["slots"][0]["width"], j["slots"][0]["height"]'
}
WANT_RECT="('password', 40, 100, 300, 40)"
if ! rig_wait '[ "$(slot_rect 2>/dev/null)" = "$WANT_RECT" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(slot_rect 2>&1)" "$WANT_RECT" "the native entry is at the rect the page reported"
fi
rig_assert_eq "$(json_get "$(slot_state)" 'j["slots"][0]["label"]')" Password "the entry's accessible label"

# Pixels: inside the entry is not the page's ink; outside it still is.
# The test page is 480x320 centred on the 1440x900 output: origin (480, 290).
rig_shot slots
inside="$(rig_pixel slots $((480 + 40 + 150)) $((290 + 100 + 20)))"
outside="$(rig_pixel slots $((480 + 10)) $((290 + 300)))"
[ "$inside" != "$INK" ] || rig_assert_eq "$inside" "not $INK" "a pixel inside the native entry is drawn by GTK"
rig_assert_eq "$outside" "$INK" "a pixel outside the entry is the page"

# AT-SPI: a native password entry named Password.
atspi="$(rig_atspi_dump | python3 -c '
import json, sys

def walk(n):
    yield n["role"] + ":" + n["name"]
    for c in n.get("children", []):
        yield from walk(c)

print("\n".join(walk(json.load(sys.stdin))))
')"
if ! grep -qx 'password text:Password' <<<"$atspi"; then
  printf '%s\n' "$atspi" | grep -i "password\|entry" || true
  rig_assert_eq "absent" "password text:Password" "the AT-SPI tree has the native entry"
fi

# The page never has a password input.
dom="$(shell_test DomInputTypes)"
echo "DomInputTypes: $dom"
rig_assert_eq "$(json_get "$dom" 'j["errors"]')" "[]" "every web view's inputs were read"
rig_assert_eq "$(json_get "$dom" '"password" in j["types"]')" False "the page's DOM has no password input"

# A lock page may call only its own namespace (the agent is the host's business).
reply="$(shell_call_as lock '{"id":4,"body":{"call":"agent_ask","args":{"text":"hi"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "not allowed: agent" "the lock surface may not call the agent"
reply="$(shell_call_as lock '{"id":5,"body":{"call":"surface_ready"}}')"
rig_assert_eq "$(json_get "$reply" 'j["id"]')" 5 "the lock surface may manage its own surface"
for s in lock greeter first_run; do
  reply="$(shell_call_as "$s" '{"id":6,"body":{"call":"apps_list"}}')"
  rig_assert_eq "$(json_get "$reply" 'j["err"]')" "not allowed: apps" "$s may not call apps"
done

# Typing: the entry has the keyboard. Empty Enter does not submit; typed
# text reaches the submit handler and is gone from the entry afterwards.
rig_assert_eq "$(json_get "$(slot_state)" 'j["submits"]')" 0 "nothing submitted yet"
rig_key Return
sleep 1
rig_assert_eq "$(json_get "$(slot_state)" 'j["submits"]')" 0 "an empty Enter does not submit"
FIXTURE="fx-$RANDOM$RANDOM"
rig_type "$FIXTURE"
if ! rig_wait '[ "$(json_get "$(slot_state)" "j[\"entry_len\"]")" = '"${#FIXTURE}"' ]' 15; then
  rig_assert_eq "$(json_get "$(slot_state)" 'j["entry_len"]')" "${#FIXTURE}" "typed text is in the native entry"
fi
rig_key Return
if ! rig_wait '[ "$(json_get "$(slot_state)" "j[\"submits\"]")" = 1 ]' 15; then
  rig_assert_eq "$(json_get "$(slot_state)" 'j["submits"]')" 1 "Enter submits once"
fi
rig_assert_eq "$(json_get "$(slot_state)" 'j["entry_len"]')" 0 "the entry is empty after submit"
rig_assert_eq "$(json_get "$(slot_state)" 'j["last_submit_len"]')" "${#FIXTURE}" "the handler got what was typed"
if grep -qF "$FIXTURE" "$RIG_OUT/shell.log"; then
  rig_assert_eq "logged" "not logged" "the typed text never reaches the shell's log"
fi
reply="$(shell_call_as test_page '{"id":8,"body":{"call":"surface_ready"}}')"
if grep -qF "$FIXTURE" <<<"$reply$(shell_state)"; then
  rig_assert_eq "in state" "not in state" "the typed text is not in any reply or state"
fi

# pikko-web-host's own GTK tests (clamping, resize, the password field).
if ! cargo test -q --manifest-path desktop/Cargo.toml -p pikko-web-host --test slots >"$RIG_OUT/slots-test.log" 2>&1 ||
  ! grep -qx 'SLOTS TESTS PASSED' "$RIG_OUT/slots-test.log"; then
  cat "$RIG_OUT/slots-test.log"
  rig_assert_eq "failed" "passed" "pikko-web-host's slots test"
fi
echo "SLOTS TEST OK"
