#!/usr/bin/env bash
# A canvas pictured on its own (PAP Task 35): agentd's helper copies only the
# canvas, through the same mask and black-out as a picture of the screen,
# only for an app decided with see, see text and pixels; it copies again only
# once something on the screen changed, and then says which tiles did.
#
# Two apps, each in its own app unit as far as the test-hook labwc can tell:
# Hidden (red, not allowed) and, on top of it and focused, Shown (blue). Shown
# is a plain Wayland window with no tree, so with `pixels` it is one window
# node with one canvas covering it (Task 34). Hidden shows a green tooltip
# over Shown. The helper runs under the test driver, copied as `agentd`, as
# only agentd's pikko-input-helper is offered the compositor's mask.
#   the_compositor_offers_no_toplevel_source (Step 1's check, recorded)
#   crop_holds_only_the_canvas
#   idle_canvas_is_not_copied_again
#   a_change_on_the_canvas_sends_only_its_tiles
#   canvas_without_pixels_right_gets_no_source
#   a_stale_picture_is_never_sent_as_current (fix round 1: two canvases
#     share their screen's copy session; one's copy never hides from the
#     other what changed)
#   a_kept_picture_follows_focus_to_a_hidden_app (fix round 1: nothing on
#     the canvas changes, but focus moves to an app that isn't allowed, so
#     the picture is black whole, as a picture of the screen would be)
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-pap-canvas.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 30 "$f" | cut -c -600 >&2; done; }; exec 5>&-; rig_down; rm -rf "$TMP"' EXIT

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
# The rig has no shell to ask whether the screen may be read: the driver
# stands one in that says yes (nothing locked, shared or prompting).
echo '{}' >"$TMP/guard.json"
GUARD=(--fake-guard "$TMP/guard.json")

CGROUPS="$TMP/cgroups"
mkdir -p "$CGROUPS"
export PIKKO_LABWC_TEST_CGROUP_DIR="$CGROUPS"

fail() { echo "$*" >&2; exit 1; }

as_app() { # UNIT CMD…: CMD as an app in that unit (it execs)
  local unit="$1"
  shift
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/%s\n' "$unit" >"$CGROUPS/$BASHPID"
  exec "$@"
}

last_win() { jq -c --arg a "$1" 'select(.app_id == $a)' "$TMP/toplevels.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

hidden_says() { # COMMAND: to Hidden, and wait for its answer
  local before
  before="$(grep -c '"done"' "$TMP/hidden.out" || true)"
  echo "$1" >&5
  rig_wait "[ \"\$(grep -c '\"done\"' '$TMP/hidden.out')\" -gt $before ]" 15 || fail "Hidden did not answer '$1'"
}

mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$HIDDEN"><action name="MoveTo" x="100" y="100"/></windowRule>
    <windowRule identifier="$SHOWN"><action name="MoveTo" x="200" y="150"/></windowRule>
    <windowRule identifier="$HIDDEN_TOO"><action name="MoveTo" x="1000" y="600"/></windowRule>
  </windowRules>
</labwc_config>
XML
rig_up --trusted --labwc-config "$TMP/cfg" --outputs 1
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"

: >"$TMP/toplevels.out"
rig_spawn "$PROBE" toplevels >"$TMP/toplevels.out" 2>"$TMP/toplevels.err"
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

read -r HX HY < <(echo "$(field "$HIDDEN" x) $(field "$HIDDEN" y)")
read -r SX SY SW SH < <(echo "$(field "$SHOWN" x) $(field "$SHOWN" y) $(field "$SHOWN" width) $(field "$SHOWN" height)")
echo "Hidden at $HX,$HY; Shown at $SX,$SY ${SW}x$SH"
# The tooltip: 80x60 at 250,150 of Hidden's window, all of it over Shown.
TX=$((HX + 250)) TY=$((HY + 150))
[ "$TX" -ge "$SX" ] && [ "$TY" -ge "$SY" ] && [ $((TX + 80)) -le $((SX + SW)) ] && [ $((TY + 60)) -le $((SY + SH)) ] \
  || fail "the tooltip would not lie over Shown; the windows are not where the rules put them"
# A point of the tooltip outside Hidden's own window: Hidden is hidden
# whole in the tree, so its window's rectangle is black in any picture of
# the session, even where Shown covers it (as agentd's redaction does).
TIP="$((TX + 65)) $((TY + 30))"
[ "$((TX + 65))" -ge "$((HX + 300))" ] || fail "the tooltip point would lie in Hidden's window"
CORNER="$((SX + SW - 20)) $((SY + SH - 20))"

# stdin: drive's answers. Prints one line per answer: for a canvas node
# `NODE X Y W H`; for a picture `PIC` and its size, origin, scale, the number
# of red, green and blue pixels, the colour at each X Y given (screen
# points), and a hash of its pixels; for an error `ERROR` and its words.
PICS='
import base64, collections, hashlib, io, json, sys
from PIL import Image
pts = [(float(sys.argv[i]), float(sys.argv[i + 1])) for i in range(1, len(sys.argv), 2)]
for line in sys.stdin:
    try:
        ans = json.loads(line)
    except ValueError:
        continue
    if "canvas_node" in ans:
        n = ans["canvas_node"]
        print("NODE none" if n is None else "NODE %d %d %d %d %d" % tuple([n["id"]] + n["bounds"]))
        continue
    if ans.get("kind") == "error":
        print("ERROR " + json.dumps(ans.get("value"))[:300])
        continue
    if ans.get("kind") != "capture":
        continue
    v = ans["value"]
    im = Image.open(io.BytesIO(base64.b64decode(v["png"]))).convert("RGB")
    data = im.tobytes()
    seen = collections.Counter(data[i:i + 3] for i in range(0, len(data), 3))
    out = ["PIC", "%dx%d" % im.size, "%g,%g" % (v["origin"]["x"], v["origin"]["y"]), "%g" % v["scale"]]
    out += [str(seen[bytes(c)]) for c in [(255, 0, 0), (0, 255, 0), (0, 0, 255)]]
    for x, y in pts:
        px = (int((x - v["origin"]["x"]) * v["scale"]), int((y - v["origin"]["y"]) * v["scale"]))
        if 0 <= px[0] < im.size[0] and 0 <= px[1] < im.size[1]:
            out.append("#%02X%02X%02X" % im.getpixel(px))
        else:
            out.append("outside")
    out.append(hashlib.sha256(data).hexdigest()[:16])
    print(" ".join(out))
'
rights() { echo '{"op":"pap_rights","rights":{'"$1"'}}'; }
ALL="\"$SHOWN\":11"     # see, see text and pixels
NO_PIXELS="\"$SHOWN\":3" # see and see text

failures=()
check() { # WHAT GOT WANT
  if [ "$2" = "$3" ]; then
    echo "ok: $1"
  else
    echo "FAILED: $1: got '$2', want '$3'" >&2
    failures+=("$1")
  fi
}

# ---- the_compositor_offers_no_toplevel_source (Step 1's check)
# labwc 0.9.3 on wlroots 0.19.2 serves no ext_foreign_toplevel_image_capture_
# source_manager_v1 (wlroots 0.19 has no toplevel or scene-node capture
# source at all), so a canvas is cut out of its screen's masked picture.
"$PROBE" globals >"$TMP/probe.globals"
grep -qx wl_compositor "$TMP/probe.globals" || fail "probe globals listed nothing"
echo "offered to the probe: output capture source $(grep -cx ext_output_image_capture_source_manager_v1 "$TMP/probe.globals" || true), toplevel capture source $(grep -cx ext_foreign_toplevel_image_capture_source_manager_v1 "$TMP/probe.globals" || true)"
check "the_compositor_offers_no_toplevel_source" \
  "$(grep -cx ext_foreign_toplevel_image_capture_source_manager_v1 "$TMP/probe.globals" || true)" 0

# ---- crop_holds_only_the_canvas, idle_canvas_is_not_copied_again and
# a_change_on_the_canvas_sends_only_its_tiles: one session. The canvas is
# pictured, pictured again with nothing changed, then again once the
# tooltip (masked black) has gone.
hidden_says "popup 250 150 80 60 00FF00"
sleep 1
# shellcheck disable=SC2086
(
  exec "$DRIVE" "${GUARD[@]}" "$(rights "$ALL")" "pap-canvas:$SHOWN" pap-canvas-last "wait:$TMP/popped" pap-canvas-last \
    >"$TMP/s1.out" 2>"$TMP/s1.err"
) &
DRIVE_PID=$!
rig_wait "[ \"\$(grep -c '\"kind\":\"capture\"' '$TMP/s1.out')\" -ge 2 ]" 60 || fail "no two pictures: $(cut -c -300 "$TMP/s1.out")"
hidden_says "popdown"
sleep 1
touch "$TMP/popped"
wait "$DRIVE_PID" || fail "drive failed: $(tail -n 5 "$TMP/s1.err")"
# shellcheck disable=SC2086
python3 -c "$PICS" $TIP $CORNER 100 100 <"$TMP/s1.out" >"$TMP/s1.pics"
cat "$TMP/s1.pics"
grep 'canvas:' "$TMP/s1.err" || true
read -r _ NODE NX NY NW NH < <(grep '^NODE' "$TMP/s1.pics")
[ "$NODE" != none ] || fail "Shown with pixels should be one canvas: $(cat "$TMP/s1.pics")"
mapfile -t PICS_OUT < <(grep '^PIC' "$TMP/s1.pics")
[ "${#PICS_OUT[@]}" -eq 3 ] || fail "three pictures wanted: $(cat "$TMP/s1.pics")"
read -r _ SIZE0 ORIGIN0 SCALE0 R0 G0 B0 TIP0 CORNER0 FAR0 HASH0 <<<"${PICS_OUT[0]}"
read -r _ _ _ _ _ _ _ _ _ _ HASH1 <<<"${PICS_OUT[1]}"
read -r _ SIZE2 _ _ _ _ _ TIP2 CORNER2 _ HASH2 <<<"${PICS_OUT[2]}"
check "crop_holds_only_the_canvas (the canvas is the window)" "$NX $NY $NW $NH" "$SX $SY $SW $SH"
check "crop_holds_only_the_canvas (its size and place)" "$SIZE0 $ORIGIN0 $SCALE0" "${NW}x$NH $NX,$NY 1"
check "crop_holds_only_the_canvas (nothing outside it)" "$FAR0" "outside"
check "crop_holds_only_the_canvas (the hidden app's tooltip is black)" "$G0 $TIP0" "0 #000000"
check "crop_holds_only_the_canvas (no pixel of the hidden app)" "$R0" 0
check "crop_holds_only_the_canvas (the canvas shows)" "$CORNER0 $([ "$B0" -gt 0 ] && echo blue)" "#0000FF blue"
check "idle_canvas_is_not_copied_again (the same picture)" "$HASH1" "$HASH0"
check "idle_canvas_is_not_copied_again (nothing copied)" "$(grep -c 'canvas: unchanged' "$TMP/s1.err")" 1
check "a_change_on_the_canvas_sends_only_its_tiles (the tooltip's place shows the canvas)" "$SIZE2 $TIP2 $CORNER2" "$SIZE0 #0000FF #0000FF"
[ "$HASH2" != "$HASH0" ] || failures+=("a_change_on_the_canvas_sends_only_its_tiles (a new picture)")
TILES="$(grep -o 'canvas: copied; [0-9]* tile' "$TMP/s1.err" | grep -o '[0-9]*' | tr '\n' ' ')"
read -r FIRST SECOND _ <<<"$TILES"
ALL_TILES=$(( ((NW + 63) / 64) * ((NH + 63) / 64) ))
check "a_change_on_the_canvas_sends_only_its_tiles (the first copy, every tile)" "${FIRST:-none}" "$ALL_TILES"
if [ -z "${SECOND:-}" ] || [ "$SECOND" -lt 1 ] || [ "$SECOND" -gt 6 ]; then
  echo "FAILED: a_change_on_the_canvas_sends_only_its_tiles: tiles changed: '${TILES}' (want 1 to 6 the second time)" >&2
  failures+=("a_change_on_the_canvas_sends_only_its_tiles (only its tiles)")
else
  echo "ok: a_change_on_the_canvas_sends_only_its_tiles ($SECOND of $ALL_TILES tiles)"
fi

# ---- a_stale_picture_is_never_sent_as_current
# Both apps with pixels: Hidden's tooltip shows on Shown's canvas. Shown's
# canvas is pictured; the tooltip goes; Hidden's canvas is pictured (its
# copy takes what changed on the screen); Shown's again must show the
# tooltip gone.
hidden_says "popup 250 150 80 60 00FF00"
sleep 1
BOTH="\"$HIDDEN\":11,$ALL"
(
  exec "$DRIVE" "${GUARD[@]}" "$(rights "$BOTH")" "pap-canvas:$SHOWN" "wait:$TMP/popped2" "pap-canvas:$HIDDEN" "pap-canvas:$SHOWN" \
    >"$TMP/s5.out" 2>"$TMP/s5.err"
) &
DRIVE_PID=$!
rig_wait "grep -q '\"kind\":\"capture\"' '$TMP/s5.out'" 60 || fail "no first picture: $(cut -c -300 "$TMP/s5.out")"
hidden_says "popdown"
sleep 1
touch "$TMP/popped2"
wait "$DRIVE_PID" || fail "drive failed: $(tail -n 5 "$TMP/s5.err")"
# shellcheck disable=SC2086
python3 -c "$PICS" $TIP <"$TMP/s5.out" >"$TMP/s5.pics"
cat "$TMP/s5.pics"
grep 'canvas:' "$TMP/s5.err" || true
mapfile -t S5 < <(grep '^PIC' "$TMP/s5.pics")
[ "${#S5[@]}" -eq 3 ] || fail "three pictures wanted: $(cat "$TMP/s5.pics")"
read -r _ _ _ _ _ G50 _ TIP50 _ <<<"${S5[0]}"
read -r _ _ _ _ _ G52 _ TIP52 _ <<<"${S5[2]}"
check "a_stale_picture_is_never_sent_as_current (the allowed tooltip shows at first)" "$TIP50 $([ "$G50" -gt 0 ] && echo green)" "#00FF00 green"
check "a_stale_picture_is_never_sent_as_current (after the other canvas's copy, the tooltip is gone)" "$G52 $TIP52" "0 #0000FF"

# ---- canvas_without_pixels_right_gets_no_source
# Without pixels Shown is no canvas; with it, then without, the canvas is
# refused and nothing is copied.
"$DRIVE" "${GUARD[@]}" "$(rights "$NO_PIXELS")" "pap-canvas:$SHOWN" >"$TMP/s2.out" 2>"$TMP/s2.err" \
  || fail "drive failed: $(tail -n 5 "$TMP/s2.err")"
python3 -c "$PICS" <"$TMP/s2.out" >"$TMP/s2.pics"
cat "$TMP/s2.pics"
check "canvas_without_pixels_right_gets_no_source (no canvas node)" "$(cat "$TMP/s2.pics")" "NODE none"
check "canvas_without_pixels_right_gets_no_source (nothing asked of the screen)" \
  "$(grep -c 'canvas: \(opened\|kept\)' "$TMP/s2.err" || true)" 0
"$DRIVE" "${GUARD[@]}" "$(rights "$ALL")" "pap-canvas:$SHOWN" "$(rights "$NO_PIXELS")" pap-canvas-last \
  "$(rights "\"$HIDDEN\":11,$NO_PIXELS")" pap-canvas-last '{"op":"pap_end"}' pap-canvas-last \
  >"$TMP/s3.out" 2>"$TMP/s3.err" || fail "drive failed: $(tail -n 5 "$TMP/s3.err")"
python3 -c "$PICS" <"$TMP/s3.out" >"$TMP/s3.pics"
cat "$TMP/s3.pics"
grep 'canvas:' "$TMP/s3.err" || true
check "canvas_without_pixels_right_gets_no_source (one picture, with the right)" "$(grep -c '^PIC' "$TMP/s3.pics")" 1
check "canvas_without_pixels_right_gets_no_source (refused three times: no right, another app's, no session)" \
  "$(grep -c '^ERROR.*I may not look at that drawing area' "$TMP/s3.pics")" 3
check "canvas_without_pixels_right_gets_no_source (one copy session, for the picture)" \
  "$(grep -c 'canvas: \(opened\|kept\)' "$TMP/s3.err")" 1

# ---- a_kept_picture_follows_focus_to_a_hidden_app
# Shown's canvas is pictured; then Hidden maps a second window, far from the
# canvas, which takes the focus. Nothing on the canvas changed, but a
# picture of the screen would now be black whole (Task 24): so is the crop.
(
  exec "$DRIVE" "${GUARD[@]}" "$(rights "$ALL")" "pap-canvas:$SHOWN" "wait:$TMP/focused" pap-canvas-last \
    >"$TMP/s4.out" 2>"$TMP/s4.err"
) &
DRIVE_PID=$!
rig_wait "grep -q '\"kind\":\"capture\"' '$TMP/s4.out'" 60 || fail "no first picture: $(cut -c -300 "$TMP/s4.out")"
hidden_says "window $HIDDEN_TOO FFFF00 200x150"
rig_wait '[ -n "$(last_win "$HIDDEN_TOO")" ] && [ "$(( $(field "$HIDDEN_TOO" state) & 1 ))" -eq 1 ]' 15 \
  || fail "HiddenToo never took the focus: $(tail -n 5 "$TMP/toplevels.out")"
sleep 1
touch "$TMP/focused"
wait "$DRIVE_PID" || fail "drive failed: $(tail -n 5 "$TMP/s4.err")"
# shellcheck disable=SC2086
python3 -c "$PICS" $CORNER <"$TMP/s4.out" >"$TMP/s4.pics"
cat "$TMP/s4.pics"
grep 'canvas:' "$TMP/s4.err" || true
mapfile -t S4 < <(grep '^PIC' "$TMP/s4.pics")
[ "${#S4[@]}" -eq 2 ] || fail "two pictures wanted: $(cat "$TMP/s4.pics")"
read -r _ _ _ _ _ _ B40 CORNER40 _ <<<"${S4[0]}"
read -r _ _ _ _ _ _ B41 CORNER41 _ <<<"${S4[1]}"
check "a_kept_picture_follows_focus_to_a_hidden_app (the canvas shows at first)" "$CORNER40 $([ "$B40" -gt 0 ] && echo blue)" "#0000FF blue"
check "a_kept_picture_follows_focus_to_a_hidden_app (then it is black whole)" "$B41 $CORNER41" "0 #000000"
hidden_says "unwindow"

[ "${#failures[@]}" -eq 0 ] || fail "failed: ${failures[*]}"
echo "pap_canvas OK"
