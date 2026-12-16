#!/usr/bin/env bash
# Runs inside the emulator in CI: install the debug app, serve its JavaScript
# from Metro, then run both Maestro flows. Needs adb, maestro, node and cargo.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mobile="$(dirname "$here")"
cd "$mobile"

metro_pid=""
# Metro runs in its own process group (see set -m below): stop all of it, not only npx.
# shellcheck disable=SC2329 # run by the trap
stop_metro() { [ -z "$metro_pid" ] || kill -TERM -- "-$metro_pid" 2>/dev/null || true; }
trap stop_metro EXIT

adb wait-for-device
# A cold CI emulator's own launcher sometimes stops responding for a while, and
# its "isn't responding" dialog then covers the app. Hide those system dialogs.
adb shell settings put global hide_error_dialogs 1
adb install -r android/app/build/outputs/apk/debug/app-debug.apk

# The debug app loads its JavaScript from Metro at 127.0.0.1:8081.
set -m
npx react-native start --port 8081 >metro.log 2>&1 &
metro_pid=$!
set +m
adb reverse tcp:8081 tcp:8081
for _ in $(seq 1 120); do
  curl -fs http://127.0.0.1:8081/status 2>/dev/null | grep -q running && break
  sleep 1
done
# Build the bundle once now, so the app's first launch is not the slow one.
curl -fs --max-time 900 -o /dev/null "http://127.0.0.1:8081/index.bundle?platform=android&dev=true&minify=false"

maestro test e2e/demo.yaml

# Pairing makes the approval key, which needs a screen lock. The emulator's
# Keystore is software only, which the app refuses except in a debug build with
# this property set (ApprovalKeyModule.allowSoftwareKeyForE2e). Keep the screen
# on so the new lock never engages. The flow stops at the question, before any
# prompt for the PIN.
adb shell svc power stayon true
adb shell locksettings set-pin 1111
adb shell setprop debug.plutos.e2e 1
e2e/run-paired.sh
