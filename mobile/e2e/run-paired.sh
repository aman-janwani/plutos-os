#!/usr/bin/env bash
# Pair the debug app on an emulator (or device) with the real desktop link:
# starts the rig (pikko-linkd + plutos-relay + a pretend agentd), reverses its
# port with adb, runs paired.yaml with the pairing link, and stops the rig.
# Needs: adb, maestro, node and cargo. The app must already be installed, and
# the debug app can only make its approval key on a phone with a screen lock;
# on an emulator, whose Keystore is software only, it also needs
# `adb shell setprop debug.plutos.e2e 1` (e2e/ci-flows.sh does both).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mobile="$(dirname "$here")"
dir="$(mktemp -d)"
rig_pid=""

# shellcheck disable=SC2329 # run by the trap
cleanup() {
  touch "$dir/stop"
  if [ -n "$rig_pid" ]; then
    # Give the rig a moment to stop its children, then stop its whole process
    # group (npx, jest, the relay and the link), not only npx.
    for _ in $(seq 1 20); do kill -0 "$rig_pid" 2>/dev/null || break; sleep 0.5; done
    kill -TERM -- "-$rig_pid" 2>/dev/null || true
  fi
  [ -z "${port:-}" ] || adb reverse --remove "tcp:$port" >/dev/null 2>&1 || true
  rm -rf "$dir"
}
trap cleanup EXIT

cd "$mobile"
# Job control on for this one job: it runs in its own process group (its id is
# rig_pid), so the cleanup can stop everything it started.
set -m
E2E_DIR="$dir" npx jest -c jest.e2e.config.js >"$dir/rig.log" 2>&1 &
rig_pid=$!
set +m

# The first run compiles the relay and the link, so wait a long while.
for _ in $(seq 1 1800); do
  [ -s "$dir/link" ] && break
  if ! kill -0 "$rig_pid" 2>/dev/null; then
    echo "the rig stopped early:" >&2
    cat "$dir/rig.log" >&2
    exit 1
  fi
  sleep 1
done
[ -s "$dir/link" ] || { echo "the rig never printed a link" >&2; cat "$dir/rig.log" >&2; exit 1; }

port="$(cat "$dir/port")"
link="$(cat "$dir/link")"
# Maestro types the link key by key; the rig keeps it to these characters.
case "$link" in
  *[!A-Za-z0-9=\&:/._-]*) echo "the pairing link has characters Maestro can't type" >&2; exit 1 ;;
esac
# The app's debug build only accepts ws://127.0.0.1, so point that at this machine.
adb reverse "tcp:$port" "tcp:$port" >/dev/null

if maestro test -e "LINK=$link" "$here/paired.yaml"; then
  status=0
else
  status=$?
  # rig-steps.log is written as things happen; rig.log is jest's own output,
  # which jest holds back until the rig stops, so it may end at the build.
  echo "--- rig steps and link log ---" >&2
  cat "$dir/rig-steps.log" >&2 2>/dev/null || echo "(none)" >&2
  echo "--- rig output ---" >&2
  cat "$dir/rig.log" >&2
fi
[ -e "$dir/paired" ] || { echo "the pairing was never allowed" >&2; status=1; }
exit "$status"
