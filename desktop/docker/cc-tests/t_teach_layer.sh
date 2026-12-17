#!/usr/bin/env bash
# The teach layer (PAP Task 31): the marks the shell draws over everything to
# show a person where to click, on the real shell with its test hooks, the
# real input helper (let in by the shell's caller check the way agentd starts
# it) and the practice mail page, on the trusted layout.
#   teach_marks_show_and_clear          TeachMarks opens one teach surface per
#                                       screen and draws; an empty list closes them
#   clicks_pass_through_teach_layer     a click on the practice page's Send under
#                                       an arrow and a highlight logs click:Send
#   teach_layer_not_protected           `perform` at a point under a mark is not
#                                       refused, and the layer is in no protected list
#   teach_layer_absent_from_capture     a screenshot of the screen shows the marks;
#                                       the helper's picture of it never does, and
#                                       the marks are back afterwards
#   teach_marks_refused_in_words        bad JSON is refused in plain words
# TeachMarks is called as the helper pair of cc_lib.sh.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=cc_lib.sh
. desktop/docker/cc-tests/cc_lib.sh

TMP="$(mktemp -d /tmp/cc-teach.XXXXXX)"
SESS_PID=""
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; exec 7>&- 8<&- 2>/dev/null; [ -z "$SESS_PID" ] || kill "$SESS_PID" 2>/dev/null || true; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  local f
  for f in "$TMP/sess.err" "$RIG_OUT/shell.log" "$RIG_OUT/labwc.log" "$TMP/practice.log"; do
    echo "--- $f" >&2
    tail -n 40 "$f" >&2 2>/dev/null || echo "(none)" >&2
  done
  echo "--- surfaces: $(shell_json 's["surfaces"]' 2>&1)" >&2
  echo "--- protected: $(shell_json 's["protected"]' 2>&1)" >&2
}

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
PRACTICE=org.pikkoos.CcPractice
GREEN=org.pikkoos.CcWinGreen

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
PROBE="$PWD/core/target/debug/examples/probe"
HELPER="$PWD/core/target/debug/pikko-input-helper"

# The practice page on the left, a plain green window on the right.
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$PRACTICE">
      <action name="MoveTo" x="60" y="80"/>
    </windowRule>
    <windowRule identifier="$GREEN">
      <action name="MoveTo" x="900" y="200"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML

export GTK_A11Y=atspi
rig_up --trusted --labwc-config "$TMP/cfg"
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
echo '[]' >"$PIKKO_PW_DUMP"
shell_start
cc_pair_setup

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.err"
last_win() { jq -c --arg a "$1" 'select(.app_id == $a)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

LOG="$TMP/practice.log"
rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page mail --log "$LOG" >"$TMP/mail.out" 2>&1
rig_wait 'grep -q "^ready" "$TMP/mail.out"' 30 || { cat "$TMP/mail.out" >&2; echo "the mail page did not start" >&2; exit 1; }
rig_wait '[ -n "$(last_win "$PRACTICE")" ]' 20 || { echo "the compositor never listed the mail page" >&2; exit 1; }
rig_spawn python3 desktop/docker/rig/ccwin.py --app-id "$GREEN" --title CcGreen --colour 00C000 --size 400x300 >"$TMP/green.out"
rig_wait 'grep -q "^ready pid=" "$TMP/green.out"' 20 || { cat "$TMP/green.out" >&2; echo "the green window did not start" >&2; exit 1; }
rig_wait '[ -n "$(last_win "$GREEN")" ] && [ "$(field "$GREEN" x)" -ge 900 ]' 20 || { echo "the green window never showed up" >&2; exit 1; }
sleep 1

# The real helper, started the way agentd starts it: its parent is called
# agentd (a link to python3), so the shell's caller check lets it in.
mkdir -p "$TMP/bin"
ln -s "$(command -v python3)" "$TMP/bin/agentd"
cp "$PWD/desktop/docker/rig/helper_session.py" "$TMP/bin/helper_session.py"
mkfifo "$TMP/sess.in" "$TMP/sess.out"
"$TMP/bin/agentd" "$TMP/bin/helper_session.py" "$HELPER" <"$TMP/sess.in" >"$TMP/sess.out" 2>"$TMP/sess.err" &
SESS_PID=$!
exec 7>"$TMP/sess.in" 8<"$TMP/sess.out"
ask() { printf '%s\n' "$1" >&7; IFS= read -r -t 60 ANSWER <&8; }
answer_kind() { printf '%s' "$ANSWER" | jq -r .kind; }

teach_shown() { shell_json "len([x for x in s['surfaces'] if x['kind'] == 'teach' and x['visible']])"; }
teach_any() { shell_json "len([x for x in s['surfaces'] if x['kind'] == 'teach'])"; }
teach() { cc_call TeachMarks "$1"; }

# Pixels of the green window's middle (a 200x140 box inside its client area)
# that are not its green, in a PNG of the screen whose origin is 0,0.
GX="$(field "$GREEN" x)"; GY="$(field "$GREEN" y)"
BOX_X=$((GX + 100)); BOX_Y=$((GY + 80))
not_green() { # PNG -> count
  python3 - "$1" "$BOX_X" "$BOX_Y" <<'PY'
import sys
from PIL import Image

im = Image.open(sys.argv[1]).convert("RGB")
x0, y0 = int(sys.argv[2]), int(sys.argv[3])
n = 0
for y in range(y0 - 20, y0 + 160):
    for x in range(x0 - 20, x0 + 220):
        r, g, b = im.getpixel((x, y))
        if not (r < 24 and g > 168 and b < 24):
            n += 1
print(n)
PY
}
helper_png() { # FILE: the helper's picture of the screen, decoded
  ask '{"op":"capture","window":null}'
  rig_assert_eq "$(answer_kind)" capture "the helper captured (it said: ${ANSWER:0:300})"
  printf '%s' "$ANSWER" | jq -r .value.png | base64 -d >"$1"
  rig_assert_eq "$(printf '%s' "$ANSWER" | jq -r '"\(.value.origin.x|floor) \(.value.origin.y|floor) \(.value.scale|floor)"')" "0 0 1" "one screen at the origin"
}

# ---- teach_marks_refused_in_words
OUT="$(teach '{"marks":"nope"}' || true)"
case "$OUT" in *"Error"*) ;; *) rig_assert_eq "$OUT" "an error" "a list that isn't a list is refused" ;; esac
case "$OUT" in *"marks"*) ;; *) rig_assert_eq "$OUT" "words about the marks" "in plain words" ;; esac
OUT="$(teach 'not json' || true)"
case "$OUT" in *"Error"*) ;; *) rig_assert_eq "$OUT" "an error" "text that isn't JSON is refused" ;; esac
rig_assert_eq "$(teach_any)" 0 "nothing is drawn after a refusal"
echo "ok: teach_marks_refused_in_words"

# ---- teach_marks_show_and_clear
# The Send button, where the accessibility tree says it is.
ask '{"op":"elements"}'
rig_assert_eq "$(answer_kind)" elements "the helper listed the elements (it said: ${ANSWER:0:300})"
read -r SX SY SW SH < <(printf '%s' "$ANSWER" | jq -r '[.value[] | select(.name == "Send")][0].frame | "\(.x|floor) \(.y|floor) \(.width|floor) \(.height|floor)"')
echo "Send at $SX,$SY ${SW}x$SH"
[ "$SW" -gt 0 ] && [ "$SH" -gt 0 ] || rig_assert_eq "$SW x $SH" "a size" "the Send button was found"
MARKS="$(jq -cn --argjson x "$SX" --argjson y "$SY" --argjson w "$SW" --argjson h "$SH" \
  --argjson gx "$BOX_X" --argjson gy "$BOX_Y" '{marks: [
    {kind: "arrow", rect: {x: $x, y: $y, w: $w, h: $h}, text: "", n: 0},
    {kind: "highlight", rect: {x: $x, y: $y, w: $w, h: $h}, text: "", n: 0},
    {kind: "note", rect: {x: $x, y: $y, w: $w, h: $h}, text: "Press Send", n: 0},
    {kind: "highlight", rect: {x: $gx, y: $gy, w: 200, h: 140}, text: "", n: 0},
    {kind: "steps", rect: {x: ($gx + 20), y: ($gy + 20), w: 40, h: 30}, text: "", n: 1}
  ]}')"
teach "$MARKS" >/dev/null
rig_wait '[ "$(teach_shown)" = 1 ]' 20 || rig_assert_eq "$(teach_shown)" 1 "one teach surface on the one screen"
# Drawn: the screen (grim, not the helper) shows the marks over the green.
rig_wait 'rig_shot teach-on && [ "$(not_green "$RIG_OUT/teach-on.png")" -gt 200 ]' 20 ||
  rig_assert_eq "$(not_green "$RIG_OUT/teach-on.png")" "more than 200" "the marks are drawn over the green window"
echo "ok: teach_marks_show_and_clear (shown)"

# ---- teach_layer_not_protected
rig_assert_eq "$(shell_json "len([p for p in s['protected'] if 'teach' in p['surface']])")" 0 "the teach layer is in no protected list"
case "$(cc_call Guard)" in *"teach"*) rig_assert_eq "$(cc_call Guard)" "no teach rectangle" "the guard's answer names no teach rectangle" ;; esac
: >"$LOG"
CX=$((SX + SW / 2)); CY=$((SY + SH / 2))
ask "{\"op\":\"perform\",\"action\":{\"kind\":\"click\",\"target\":{\"point\":{\"x\":$CX,\"y\":$CY}},\"button\":\"left\",\"count\":1}}"
rig_assert_eq "$(answer_kind)" done "perform under a mark is not refused (helper said: $ANSWER)"
echo "ok: teach_layer_not_protected"

# ---- clicks_pass_through_teach_layer
rig_assert_eq "$(teach_shown)" 1 "the marks were on screen during the click"
rig_wait 'grep -q "^click:Send$" "$LOG"' 10 || { cat "$LOG" >&2; rig_assert_eq "no click" "click:Send" "the click went through the marks to Send"; }
echo "ok: clicks_pass_through_teach_layer"

# ---- teach_layer_absent_from_capture
helper_png "$TMP/helper.png"
rig_assert_eq "$(not_green "$TMP/helper.png")" 0 "the helper's picture has no marks in it"
# They come back by themselves.
rig_wait '[ "$(teach_shown)" = 1 ] && rig_shot teach-back && [ "$(not_green "$RIG_OUT/teach-back.png")" -gt 200 ]' 10 ||
  rig_assert_eq "$(teach_shown)" 1 "the marks come back after the picture"
# Twice in a row, and with a mark list sent in the middle: still none.
helper_png "$TMP/helper2.png"
teach "$MARKS" >/dev/null
helper_png "$TMP/helper3.png"
rig_assert_eq "$(not_green "$TMP/helper2.png") $(not_green "$TMP/helper3.png")" "0 0" "no marks in later pictures either"
echo "ok: teach_layer_absent_from_capture"

# ---- clear
teach '{"marks":[]}' >/dev/null
rig_wait '[ "$(teach_any)" = 0 ]' 10 || rig_assert_eq "$(teach_any)" 0 "an empty list closes the teach surface"
rig_shot teach-off
rig_assert_eq "$(not_green "$RIG_OUT/teach-off.png")" 0 "nothing is drawn after clear"
echo "ok: teach_marks_show_and_clear (cleared)"

echo "teach_layer OK"
