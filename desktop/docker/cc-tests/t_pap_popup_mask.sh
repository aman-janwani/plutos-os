#!/usr/bin/env bash
# The helper's pictures in a session with decided rights (Task 24's black-out,
# KB #71): every surface of an app the session may not see is black, popups
# and tooltips included, and a window that maps and unmaps while the picture
# is taken too. The compositor masks the picture (plutos_agent_capture_v1);
# the helper's window list alone can't, as popups are not in it.
#
# Two apps, each in its own app unit as far as the test-hook labwc can tell:
# Hidden (red, not allowed) and, on top of it and focused, Shown (blue,
# allowed: see and see text). The helper runs under the test driver, copied
# as `agentd`, as only agentd's pikko-input-helper is offered the capture.
#   a_hidden_apps_tooltip_over_a_shown_window_is_black
#   todays_pictures_without_rights_are_unchanged (before, and after pap_end)
#   a_window_that_maps_and_unmaps_during_the_copy_is_black
#   only_the_helper_is_offered_the_capture
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-pap-popup-mask.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 20 "$f" | cut -c -600 >&2; done; }; exec 5>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
HIDDEN=org.pikkoos.Hidden
HIDDEN_TOO=org.pikkoos.HiddenToo # Hidden's second window: the same process, so the same app
SHOWN=org.pikkoos.Shown

cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins --examples
PROBE="$PWD/core/target/debug/examples/probe"

BIN="$TMP/bin"
mkdir -p "$BIN"
cp "$PWD/core/target/debug/examples/drive" "$BIN/agentd"
DRIVE="$BIN/agentd"
export PIKKO_INPUT_HELPER="$PWD/core/target/debug/pikko-input-helper"

CGROUPS="$TMP/cgroups"
mkdir -p "$CGROUPS"
export PIKKO_LABWC_TEST_CGROUP_DIR="$CGROUPS"

fail() { echo "$*" >&2; exit 1; }

# Where each window goes when it maps.
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$HIDDEN"><action name="MoveTo" x="100" y="100"/></windowRule>
    <windowRule identifier="$SHOWN"><action name="MoveTo" x="200" y="150"/></windowRule>
    <windowRule identifier="$HIDDEN_TOO"><action name="MoveTo" x="450" y="250"/></windowRule>
  </windowRules>
</labwc_config>
XML

rig_up --trusted --outputs 1 --labwc-config "$TMP/cfg"
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"

rig_spawn "$PROBE" toplevels >"$TMP/toplevels.out" 2>"$TMP/toplevels.err"
last_win() { jq -c --arg a "$1" 'select(.app_id == $a)' "$TMP/toplevels.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

as_app() { # UNIT CMD…: CMD as an app in that unit (it execs)
  local unit="$1"
  shift
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/%s\n' "$unit" >"$CGROUPS/$BASHPID"
  exec "$@"
}

# Hidden takes commands on fd 5.
mkfifo "$TMP/hidden.in"
exec 5<>"$TMP/hidden.in"
(as_app "app-pikko-$HIDDEN@1.service" "$PROBE" pap-popup "$HIDDEN" FF0000 300x200) \
  <"$TMP/hidden.in" >"$TMP/hidden.out" 2>"$TMP/hidden.err" &
RIG_PIDS+=("$!")
rig_wait "grep -q '\"mapped\":true' '$TMP/hidden.out'" 15 || fail "Hidden did not map"
(as_app "app-pikko-$SHOWN@2.service" "$PROBE" pap-popup "$SHOWN" 0000FF 600x400) \
  </dev/null >"$TMP/shown.out" 2>"$TMP/shown.err" &
RIG_PIDS+=("$!")
rig_wait "grep -q '\"mapped\":true' '$TMP/shown.out'" 15 || fail "Shown did not map"
rig_wait '[ -n "$(last_win "$SHOWN")" ] && [ "$(( $(field "$SHOWN" state) & 1 ))" -eq 1 ]' 15 \
  || fail "Shown never showed up focused: $(cat "$TMP/toplevels.out")"

hidden_says() { # COMMAND: to Hidden, and wait for its answer
  local before
  before="$(grep -c '"done"' "$TMP/hidden.out" || true)"
  echo "$1" >&5
  rig_wait "[ \"\$(grep -c '\"done\"' '$TMP/hidden.out')\" -gt $before ]" 15 || fail "Hidden did not answer '$1'"
}

read -r HX HY < <(echo "$(field "$HIDDEN" x) $(field "$HIDDEN" y)")
read -r SX SY SW SH < <(echo "$(field "$SHOWN" x) $(field "$SHOWN" y) $(field "$SHOWN" width) $(field "$SHOWN" height)")
echo "Hidden at $HX,$HY; Shown at $SX,$SY ${SW}x$SH"
# The tooltip: 80x60 at 250,150 of Hidden's window, all of it over Shown.
TX=$((HX + 250)) TY=$((HY + 150))
[ "$TX" -ge "$SX" ] && [ "$TY" -ge "$SY" ] && [ $((TX + 80)) -le $((SX + SW)) ] && [ $((TY + 60)) -le $((SY + SH)) ] \
  || fail "the tooltip would not lie over Shown; the windows are not where the rules put them"
TIP="$((TX + 40)) $((TY + 30))"    # the tooltip's middle
CORNER="$((SX + SW - 20)) $((SY + SH - 20))" # Shown, away from the tooltip and from Hidden's second window

# stdin: drive's answers. Prints one line per picture: the number of red,
# green, yellow and blue pixels, the colour at each X Y given, and a hash of
# the pixels.
PICS='
import base64, collections, hashlib, io, json, sys
from PIL import Image
pts = [(float(sys.argv[i]), float(sys.argv[i + 1])) for i in range(1, len(sys.argv), 2)]
for line in sys.stdin:
    try:
        ans = json.loads(line)
    except ValueError:
        continue
    if ans.get("kind") != "capture":
        if ans.get("kind") == "error":
            print("ERROR " + json.dumps(ans)[:300])
        continue
    v = ans["value"]
    im = Image.open(io.BytesIO(base64.b64decode(v["png"]))).convert("RGB")
    data = im.tobytes()
    seen = collections.Counter(data[i:i + 3] for i in range(0, len(data), 3))
    out = [str(seen[bytes(c)]) for c in [(255, 0, 0), (0, 255, 0), (255, 255, 0), (0, 0, 255)]]
    for x, y in pts:
        r, g, b = im.getpixel((int((x - v["origin"]["x"]) * v["scale"]), int((y - v["origin"]["y"]) * v["scale"])))
        out.append("#%02X%02X%02X" % (r, g, b))
    out.append(hashlib.sha256(data).hexdigest()[:16])
    print(" ".join(out))
'
RIGHTS='{"op":"pap_rights","rights":{"'"$SHOWN"'":3}}'
CAPTURE='{"op":"capture","window":null}'

failures=()
check() { # WHAT GOT WANT
  if [ "$2" = "$3" ]; then
    echo "ok: $1"
  else
    echo "FAILED: $1: got '$2', want '$3'" >&2
    failures+=("$1")
  fi
}

# ---- a_hidden_apps_tooltip_over_a_shown_window_is_black
hidden_says "popup 250 150 80 60 00FF00"
sleep 1
# shellcheck disable=SC2086
"$DRIVE" "$CAPTURE" "$RIGHTS" "$CAPTURE" '{"op":"pap_end"}' "$CAPTURE" 2>"$TMP/s1.err" \
  | python3 -c "$PICS" $TIP $CORNER >"$TMP/s1.pics"
cat "$TMP/s1.pics"
[ "$(wc -l <"$TMP/s1.pics")" -eq 3 ] || fail "three pictures wanted: $(cat "$TMP/s1.pics")"
read -r R0 G0 _ B0 TIP0 CORNER0 HASH0 < <(sed -n 1p "$TMP/s1.pics")
read -r R1 G1 _ B1 TIP1 CORNER1 _ < <(sed -n 2p "$TMP/s1.pics")
read -r _ _ _ _ TIP2 _ HASH2 < <(sed -n 3p "$TMP/s1.pics")
# Today's picture shows everything, the tooltip included.
[ "$G0" -gt 0 ] && [ "$R0" -gt 0 ] && [ "$B0" -gt 0 ] || fail "the picture without rights should show all three: $(sed -n 1p "$TMP/s1.pics")"
check "todays_pictures_without_rights_are_unchanged (the tooltip is there)" "$TIP0 $CORNER0" "#00FF00 #0000FF"
check "a_hidden_apps_tooltip_over_a_shown_window_is_black (no pixel of it)" "$G1" 0
check "a_hidden_apps_tooltip_over_a_shown_window_is_black (black where it is)" "$TIP1" "#000000"
check "the hidden app's window is black" "$R1" 0
check "the shown window is still there" "$CORNER1 $([ "$B1" -gt 0 ] && echo blue)" "#0000FF blue"
check "todays_pictures_without_rights_are_unchanged (after pap_end, the same picture)" "$TIP2 $HASH2" "$TIP0 $HASH0"
hidden_says "popdown"

# ---- a_window_that_maps_and_unmaps_during_the_copy_is_black
# The helper reads the window list, waits, copies, waits, reads it again. Hidden's
# second window maps in the first wait and unmaps in the second: the two lists
# match, and only the picture ever had it.
sleep 1
(
  export PIKKO_HELPER_DELAY_BEFORE_COPY_MS=3000 PIKKO_HELPER_DELAY_AFTER_COPY_MS=4000
  exec "$DRIVE" "$RIGHTS" "$CAPTURE" >"$TMP/s2.out" 2>"$TMP/s2.err"
) &
DRIVE_PID=$!
rig_wait "grep -q 'capture: waiting before the copy' '$TMP/s2.err'" 30 || fail "the helper never got to its copy"
hidden_says "window $HIDDEN_TOO FFFF00 200x150"
rig_wait "grep -q 'capture: copied' '$TMP/s2.err'" 15 || fail "the helper never copied"
hidden_says "unwindow"
wait "$DRIVE_PID" || fail "drive failed: $(cat "$TMP/s2.err")"
rig_assert_eq "$(grep -c 'capture: copied' "$TMP/s2.err")" 1 \
  "one copy (the lists before and after matched, so the case was the one meant)"
# shellcheck disable=SC2086
python3 -c "$PICS" $CORNER <"$TMP/s2.out" >"$TMP/s2.pics"
cat "$TMP/s2.pics"
[ "$(wc -l <"$TMP/s2.pics")" -eq 1 ] || fail "one picture wanted: $(cat "$TMP/s2.pics")"
read -r _ _ Y3 _ CORNER3 _ < "$TMP/s2.pics"
check "a_window_that_maps_and_unmaps_during_the_copy_is_black (no pixel of it)" "$Y3" 0
check "a_window_that_maps_and_unmaps_during_the_copy_is_black (the shown window is still there)" "$CORNER3" "#0000FF"

# ---- only_the_helper_is_offered_the_capture (the probe is no agentd's helper)
"$PROBE" globals >"$TMP/probe.globals"
grep -qx wl_compositor "$TMP/probe.globals" || fail "probe globals listed nothing"
if grep -qx plutos_agent_capture_v1 "$TMP/probe.globals"; then
  check "only_the_helper_is_offered_the_capture" "offered to the probe" "not offered"
fi

[ "${#failures[@]}" -eq 0 ] || fail "failed: ${failures[*]}"
echo "pap_popup_mask OK"
