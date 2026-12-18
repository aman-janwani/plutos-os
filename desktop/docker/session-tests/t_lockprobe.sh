#!/usr/bin/env bash
# Lock-screen spike: ext-session-lock under the rig's labwc, through
# gtk4-session-lock on Ubuntu's libgtk4-layer-shell (see the ruling in the plan).
# Run it through the rig:
#   desktop/docker/rig-run.sh desktop/docker/session-tests/run.sh t_lockprobe
# The probe locks with an ink window per monitor and never unlocks on its own;
# it unlocks when the file in LOCK_PROBE_UNLOCK_FILE appears (the test's way to end a lock). Hotplug checks come
# last: when no route plugs an output while locked, they print SKIP and stop.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

INK="#0E1116"
BLUE="#8FB0FF"

PROFILE="${RIG_PROBE_PROFILE:-debug}"
cargo build --manifest-path desktop/Cargo.toml -p lock-probe --profile "${PROFILE/debug/dev}" >&2 || exit 1
PROBE="$PWD/desktop/target/$PROFILE/lock-probe"

trap rig_down EXIT

PROBE_N=0
PROBE_PID=""
PROBE_LOG=""
# probe_start ARGS…: runs the probe in the background, logging to PROBE_LOG.
probe_start() {
  PROBE_N=$((PROBE_N + 1))
  PROBE_LOG="$RIG_OUT/lockprobe-$PROBE_N.log"
  rm -f "$RIG_OUT/unlock-$PROBE_N"
  LOCK_PROBE_UNLOCK_FILE="$RIG_OUT/unlock-$PROBE_N" rig_spawn "$PROBE" "$@" >"$PROBE_LOG" 2>&1
  PROBE_PID="$RIG_LAST_PID"
}

# probe_wait WORD [SECONDS]: waits until the current probe printed WORD alone on a line.
probe_wait() {
  if ! rig_wait "grep -qx $1 \"$PROBE_LOG\"" "${2:-30}"; then
    cat "$PROBE_LOG" >&2
    rig_assert_eq "no $1" "$1" "the probe prints $1"
  fi
}

# probe_unlock: ends the lock the current probe holds.
probe_unlock() {
  touch "$RIG_OUT/unlock-$PROBE_N"
  probe_wait UNLOCKED 10
}

pixel_of() { # NAME X Y: a fresh whole-screen shot, then that pixel
  rig_shot "$1"
  rig_pixel "$1" "$2" "$3"
}

# Waits up to 1 s for OUTPUT's pixel (100,100) to be ink.
output_is_ink() { # NAME OUTPUT
  rig_wait "rig_shot_output $1 $2 && [ \"\$(rig_pixel $1 100 100)\" = $INK ]" 1
}

# --- control: without a lock an ordinary window shows, so the checks below can tell.
rig_up
probe_start --window
probe_wait WINDOW 30
rig_wait '[ "$(pixel_of ctl 100 100)" = "$BLUE" ]' 10 || true
rig_assert_eq "$(pixel_of ctl 100 100)" "$BLUE" "control: an unlocked window shows blue"
rig_down

# --- lock_succeeds_plain_and_with_webkit
rig_up
for mode in --plain --with-webkit; do
  probe_start "$mode"
  probe_wait LOCKED 60
  rig_wait '[ "$(pixel_of lock 100 100)" = "$INK" ]' 10 || true
  rig_assert_eq "$(pixel_of lock 100 100)" "$INK" "lock_succeeds$mode: the screen is ink"
  rig_assert_eq "$(grep -cx FAILED "$PROBE_LOG")" "0" "lock_succeeds$mode: no FAILED"
  probe_unlock
done
rig_down

# --- killed_locker_keeps_screen_covered
# labwc 0.9.3 paints an abandoned lock black, and the bare rig desktop is black
# too, so black proves nothing. The proof is that what was under the lock (a blue
# window, started first) does not come back, and that no new window shows.
rig_up
probe_start --window
probe_wait WINDOW 30
rig_wait '[ "$(pixel_of under 100 100)" = "$BLUE" ]' 10 || true
rig_assert_eq "$(pixel_of under 100 100)" "$BLUE" "killed_locker: the window under the lock shows before the lock"
probe_start --plain
probe_wait LOCKED 30
rig_wait '[ "$(pixel_of locked 100 100)" = "$INK" ]' 10 || true
rig_assert_eq "$(pixel_of locked 100 100)" "$INK" "killed_locker: the lock covers the window"
LOCKER_PID="$PROBE_PID"
kill -9 "$LOCKER_PID"
wait "$LOCKER_PID" 2>/dev/null || true
sleep 1
AFTER="$(pixel_of killed 100 100)"
if [ "$AFTER" = "$BLUE" ]; then
  rig_assert_eq "$AFTER" "not $BLUE" "killed_locker: the screen unblanked after the locker was killed"
fi
probe_start --window
probe_wait WINDOW 30
sleep 1
WIN="$(pixel_of newwin 100 100)"
if [ "$WIN" = "$BLUE" ]; then
  rig_assert_eq "$WIN" "not $BLUE" "killed_locker: a new window appeared over the lock"
fi

# --- second_locker_takes_over (the abandoned lock is still in force)
probe_start --plain
probe_wait LOCKED 30
rig_wait '[ "$(pixel_of takeover 100 100)" = "$INK" ]' 10 || true
rig_assert_eq "$(pixel_of takeover 100 100)" "$INK" "second_locker: ink after takeover"
rig_type x
if ! rig_wait 'grep -qx "TYPED 1" "$PROBE_LOG"' 10; then
  cat "$PROBE_LOG" >&2
  rig_assert_eq "not typed" "TYPED 1" "second_locker: typed text reaches the new locker"
fi
probe_unlock
rig_down

# --- globals_present
rig_up
GLOBALS="$(wayland-info 2>/dev/null)"
for g in ext_session_lock_manager_v1 ext_idle_notifier_v1 zwlr_output_power_manager_v1; do
  if ! grep -q "interface: '$g'" <<<"$GLOBALS"; then
    rig_assert_eq "missing" "$g" "globals_present: $g is advertised"
  fi
done
rig_down

# --- keybind_works_while_locked (route probe). The result must match RIG_HOTPLUG_LOCKED.
set -a
# shellcheck source=/dev/null
. desktop/docker/rig/rig.env
set +a
ROUTE="${RIG_HOTPLUG_LOCKED:-none}"
rig_up
probe_start --plain
probe_wait LOCKED 30
if rig_output_add HEADLESS-2; then
  ADDED=yes
else
  ADDED=no
fi
case "$ROUTE" in
  keybind | other) rig_assert_eq "$ADDED" yes "keybind_works_while_locked: RIG_HOTPLUG_LOCKED=$ROUTE plugs an output while locked" ;;
  none) rig_assert_eq "$ADDED" no "keybind_works_while_locked: RIG_HOTPLUG_LOCKED=none, but an output plugged while locked: set the route" ;;
  *) rig_assert_eq "$ROUTE" "keybind|other|none" "RIG_HOTPLUG_LOCKED has a known value" ;;
esac

# --- the two hotplug checks (skipped when no route exists)
rig_require_hotplug_locked
if ! output_is_ink s2 HEADLESS-2; then
  rig_assert_eq "$(rig_pixel s2 100 100)" "$INK" "output_added_while_locked_is_covered: HEADLESS-2 is ink within 1 s"
fi
rig_output_remove HEADLESS-2 || rig_assert_eq "stayed" "removed" "HEADLESS-2 unplugs while locked"
rig_assert_eq "$(rig_output_names | tr '\n' ' ')" "HEADLESS-1 " "only HEADLESS-1 is left"
rig_assert_eq "$(pixel_of left 100 100)" "$INK" "output_removed_while_locked: HEADLESS-1 is still ink"
probe_unlock
