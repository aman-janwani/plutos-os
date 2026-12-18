#!/usr/bin/env bash
# The helper's real AT-SPI reader (ZbusAtspi, Task 15) reads the live practice
# sign-in page and sees the same roles and names as tests/fixtures/atspi/
# practice-login.json. The reader uses the accessibility bus only, not Wayland.
# shellcheck disable=SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-atspi.XXXXXX)"
trap 'rig_down; rm -rf "$TMP"' EXIT
export GTK_A11Y=atspi
rig_up

rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page login >"$TMP/login.out" 2>&1
PAGE_PID="$RIG_LAST_PID"
rig_wait "grep -q '^ready' '$TMP/login.out'" 30 || { cat "$TMP/login.out" >&2; echo "login page did not start" >&2; exit 1; }
sleep 1

PIKKO_PRACTICE_PID="$PAGE_PID" cargo test --manifest-path core/Cargo.toml -p pikko-input-helper \
  --test atspi_tree -- --ignored --exact zbus_reader_matches_recorded_shape
# A session's reader beside an app that sends events all the time: after
# idling with a full event queue, a read still works.
rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page chatty >"$TMP/chatty.out" 2>&1
CHATTY_PID="$RIG_LAST_PID"
rig_wait "grep -q '^ready' '$TMP/chatty.out'" 30 || { cat "$TMP/chatty.out" >&2; echo "chatty page did not start" >&2; exit 1; }
sleep 1
PIKKO_CHATTY_PID="$CHATTY_PID" cargo test --manifest-path core/Cargo.toml -p pikko-input-helper \
  --test atspi_tree -- --ignored --exact --nocapture zbus_reader_reads_after_idling_beside_a_chatty_app
echo "atspi reader OK"
