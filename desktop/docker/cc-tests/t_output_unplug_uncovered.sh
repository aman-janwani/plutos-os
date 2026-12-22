#!/usr/bin/env bash
# An output unplugged while an opaque layer surface on it hides a window:
# labwc must keep running (patches/0014, labwc PR #3701, wlroots issue 4096).
#   unplugging_an_output_that_hides_a_window_keeps_labwc_running
# When HEADLESS-2 goes, labwc's output destroy handler removes the output's
# layer trees. The window they hid is then visible on HEADLESS-2 again, so
# wlroots sends it a surface enter for the output being destroyed; that
# enter's listener misses the destroy signal already under way, and
# wlr_output_finish() aborts on its assert that no bind listener is left.
# The same happens with any surface that a layer surface, the lock screen or
# a fullscreen mirror stops hiding as its output goes.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-unplug.XXXXXX)"
trap 'rc=$?; [ "$rc" -eq 0 ] || { echo "--- shade"; cat "$TMP/shade.out" >&2; echo "--- labwc log"; tail -n 40 "$RIG_OUT/labwc.log" >&2; }; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
APP=org.pikkoos.CcUnplugHidden

# The window maps inside HEADLESS-2 (x=1440 to 2880 once the rig has placed it).
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$APP"><action name="MoveTo" x="1700" y="200"/></windowRule>
  </windowRules>
</labwc_config>
XML

shade_lib="$(find /usr/lib /usr/lib64 -name 'libgtk4-layer-shell.so*' 2>/dev/null | sort | head -n 1)"
[ -n "$shade_lib" ] || { echo "no libgtk4-layer-shell in the rig" >&2; exit 1; }
alive() { kill -0 "$RIG_LABWC_PID" 2>/dev/null && wlr-randr >/dev/null 2>&1; }

for round in 1 2 3; do
  rig_up --trusted --outputs 2 --labwc-config "$TMP/cfg"
  rig_assert_eq "$(rig_output_names | sort | tr '\n' ' ')" "HEADLESS-1 HEADLESS-2 " "two outputs"
  : >"$TMP/win.out"; : >"$TMP/shade.out"
  rig_spawn python3 desktop/docker/rig/ccwin.py --app-id "$APP" --title Hidden --size 400x300 >"$TMP/win.out"
  rig_wait 'grep -q "^ready pid=" "$TMP/win.out"' 20 || { cat "$TMP/win.out" >&2; echo "the window did not map" >&2; exit 1; }
  # Covers all of HEADLESS-2, opaque: the window under it is hidden.
  rig_spawn env LD_PRELOAD="$shade_lib" python3 desktop/docker/rig/ccshade.py --output HEADLESS-2 >"$TMP/shade.out" 2>&1
  rig_wait 'grep -q "^ready pid=" "$TMP/shade.out"' 20 || { echo "the shade did not map" >&2; exit 1; }
  sleep 1
  rig_output_remove HEADLESS-2 || true
  sleep 1
  if ! alive; then
    grep -a -m 3 "Assertion\|wlr_output_finish" "$RIG_OUT/labwc.log" >&2 || true
    rig_assert_eq "gone" "running" "unplugging_an_output_that_hides_a_window_keeps_labwc_running (round $round)"
  fi
  rig_assert_eq "$(rig_output_names | tr '\n' ' ')" "HEADLESS-1 " "HEADLESS-2 is unplugged (round $round)"
  rig_down
done
echo "OUTPUT UNPLUG UNCOVERED OK"
