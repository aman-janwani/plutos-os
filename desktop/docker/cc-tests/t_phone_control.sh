#!/usr/bin/env bash
# Phone control end to end: the relay and the link service (in the cargo test's
# process), the real agentd on its socket with the real screen helper on the
# trusted display, and a scripted phone (core/pikko-link/tests/rig_e2e.rs).
# The phone pairs with a QR secret and a compare code, sends a task, gets
# Progress, answers a Question, gets a Snapshot, is removed, and its next
# message is refused.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh

TMP="$(mktemp -d /tmp/cc-phone.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in agentd shell labwc e2e; do echo "--- $f log"; tail -n 60 "$TMP/$f.log" "$RIG_OUT/$f.log" 2>/dev/null >&2 || true; done; }; [ -z "${AGENTD_PID:-}" ] || kill "$AGENTD_PID" 2>/dev/null || true; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
SCRIPTS=desktop/docker/cc-tests/scripts

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper -p pikko-cli
cargo build --quiet --manifest-path core/Cargo.toml -p agentd --features test-hooks
# Built first, so the test run below is only the test.
cargo test --quiet --no-run --manifest-path core/Cargo.toml -p pikko-link --test rig_e2e
PIKKO="$PWD/core/target/debug/pikko"
AGENTD_BIN="$PWD/core/target/debug/agentd"

export GTK_A11Y=atspi
rig_up --trusted --outputs 1
# The phone's job runs on the screenshot loop here; the text loop is on by
# default (agentd --fake-system reads its config beside its socket).
mkdir -p "$XDG_RUNTIME_DIR/pikko"
printf '[pap]\ntext_loop = false\n' >"$XDG_RUNTIME_DIR/pikko/config.toml"
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
echo '[]' >"$TMP/pw-dump.json"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"

shell_start

"$PIKKO" screen-access on
"$PIKKO" models set cloud_vision_model fake/vision >/dev/null 2>&1 || true

SOCK="$XDG_RUNTIME_DIR/pikko/agentd.sock"
rm -f "$SOCK"
rig_spawn "$AGENTD_BIN" --fake-system --fake-cloud \
  --fake-vision-script "$SCRIPTS/phone-done.json" --fake-vision-dump "$TMP/dump" \
  --fake-vision-text "(pretend description)" >"$TMP/agentd.log" 2>&1
AGENTD_PID="$RIG_LAST_PID"
rig_wait '[ -S "$SOCK" ]' 15 || { echo "agentd did not start" >&2; exit 1; }

PIKKO_RIG_AGENTD_SOCKET="$SOCK" cargo test --manifest-path core/Cargo.toml -p pikko-link --test rig_e2e \
  -- --ignored --nocapture >"$TMP/e2e.log" 2>&1 || { cat "$TMP/e2e.log" >&2; echo "the phone control test failed" >&2; exit 1; }
cat "$TMP/e2e.log"
grep -q "test result: ok. 1 passed" "$TMP/e2e.log" || { echo "the phone control test did not run" >&2; exit 1; }
echo "ok: phone_control"
