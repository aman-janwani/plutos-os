#!/usr/bin/env bash
# Plutos Browser's private windows and its saved-password fill window are
# black in the helper's pictures, even with Pixels on for the browser
# (ADR-0037 review, #168). One process draws every browser window, so the
# compositor knows all of them as org.pikkoos.Browser's (their unit); the
# shell makes org.pikkoos.Browser.Private and .Fill never readable, and the
# compositor keeps any window that gives itself such an id out of the picture
# whatever its unit, popups included. The helper already blacks out the
# windows themselves (their own id isn't their unit's); a popup is in no
# window list, so only the compositor's mask can black it out.
#
# A stand-in for the browser, in org.pikkoos.Browser's unit, which may be
# seen, read and acted on, pixels included:
#   private_and_fill_windows_reach_no_consumer  a PAP provider window that
#     gives itself the private (then the fill) id gets no rights: no consumer
#     is told of it, while the same provider as the ordinary window is
#   private_window_and_its_popup_are_black, fill_window_and_its_popup_are_black
#     its first window gives itself the never-readable id (red), its second
#     is the ordinary window (blue, focused), and a popup of the first (green)
#     lies over the second: the picture has none of red or green. (The
#     helper also leaves out the whole app while one of its windows calls
#     itself something else, so the ordinary window is black too.)
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=pap_lib.sh
. desktop/docker/cc-tests/pap_lib.sh

TMP="$(mktemp -d /tmp/cc-browser-never-readable.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "$TMP"/pap/admin.*; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 20 "$f" | cut -c -600 >&2; done; }; exec 5>&- 6>&- 7>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
BROWSER=org.pikkoos.Browser

pap_build "$TMP/pap"
PROBE="$TMP/pap/bin/pikko-shell" # the probe, under the name the admin needs
fail() { echo "$*" >&2; exit 1; }

mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$BROWSER.Private"><action name="MoveTo" x="100" y="100"/></windowRule>
    <windowRule identifier="$BROWSER.Fill"><action name="MoveTo" x="100" y="100"/></windowRule>
    <windowRule identifier="$BROWSER"><action name="MoveTo" x="200" y="150"/></windowRule>
  </windowRules>
</labwc_config>
XML
rig_up --trusted --labwc-config "$TMP/cfg"
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"

# The shell's never-readable entries, as nevershow.rs sends them.
pap_admin_up
never_readable() { # ID
  local before
  before="$(grep -c '"done":"set"' "$PAP_DIR/admin.out" || true)"
  echo "set $1 0 1" >&5
  rig_wait "[ \"\$(grep -c '\"done\":\"set\"' '$PAP_DIR/admin.out')\" -gt $before ]" 15 || fail "no answer for $1"
}
never_readable "$BROWSER.Private"
never_readable "$BROWSER.Fill"
# The browser itself, as the shell has it with Pixels turned on in Settings:
# see, see text, act, pixels and teach.
pap_grant "$BROWSER" 31

: >"$TMP/toplevels.out"
rig_spawn "$PROBE" toplevels >"$TMP/toplevels.out" 2>"$TMP/toplevels.err"
FROM=0 # toplevel lines before this run's app
last_win() { tail -n "+$((FROM + 1))" "$TMP/toplevels.out" | jq -c --arg a "$1" 'select(.app_id == $a)' 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

# stdin: drive's answers. One line per picture: the red, green and blue pixel
# counts, then the colour at each X Y given.
PICS='
import base64, collections, io, json, sys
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
    out = [str(seen[bytes(c)]) for c in [(255, 0, 0), (0, 255, 0), (0, 0, 255)]]
    for x, y in pts:
        r, g, b = im.getpixel((int((x - v["origin"]["x"]) * v["scale"]), int((y - v["origin"]["y"]) * v["scale"])))
        out.append("#%02X%02X%02X" % (r, g, b))
    print(" ".join(out))
'

N=0
one() { # ID WHAT
  local id="$1" what="$2" before tx ty
  N=$((N + 1))
  FROM="$(wc -l <"$TMP/toplevels.out")"
  exec 6>&-
  rm -f "$TMP/app.in"
  mkfifo "$TMP/app.in"
  exec 6<>"$TMP/app.in"
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-pikko-%s@%s.service\n' "$BROWSER" "$N" >"$TMP/as-browser.cg"
  (
    cp "$TMP/as-browser.cg" "$PAP_DIR/cgroups/$BASHPID"
    exec "$PROBE" pap-popup "$id" FF0000 300x200
  ) <"$TMP/app.in" >"$TMP/app-$N.out" 2>"$TMP/app-$N.err" &
  local app_pid=$!
  RIG_PIDS+=("$app_pid")
  rig_wait "grep -q '\"mapped\":true' '$TMP/app-$N.out'" 15 || fail "the $what window did not map"
  echo "window $BROWSER 0000FF 600x400" >&6
  rig_wait '[ -n "$(last_win "$BROWSER")" ] && [ "$(( $(field "$BROWSER" state) & 1 ))" -eq 1 ]' 15 \
    || fail "the ordinary window never showed up focused: $(cat "$TMP/toplevels.out")"
  echo "popup 250 150 80 60 00FF00" >&6
  sleep 1
  tx=$(( $(field "$id" x) + 290 )) ty=$(( $(field "$id" y) + 180 ))
  local corner="$(( $(field "$BROWSER" x) + 580 )) $(( $(field "$BROWSER" y) + 380 ))"
  # shellcheck disable=SC2086
  "$DRIVE" '{"op":"pap_rights","rights":{"'"$BROWSER"'":11}}' '{"op":"capture","window":null}' '{"op":"pap_end"}' \
    2>"$TMP/drive-$N.err" | python3 -c "$PICS" $tx $ty $corner >"$TMP/pics-$N"
  cat "$TMP/pics-$N"
  read -r red green _ tip far <"$TMP/pics-$N"
  [ -n "$far" ] || fail "the $what: no picture ($(cat "$TMP/pics-$N"))"
  rig_assert_eq "$red" 0 "the $what window is black"
  rig_assert_eq "$green $tip" "0 #000000" "the $what window's popup over the ordinary window is black"
  kill "$app_pid" 2>/dev/null || true
  wait "$app_pid" 2>/dev/null || true
  sleep 1
}

# ---- private_and_fill_windows_reach_no_consumer
mkfifo "$TMP/consumer.in"
exec 7<>"$TMP/consumer.in"
"$TMP/pap/bin/pap-conformance" pap-consumer <"$TMP/consumer.in" >"$TMP/consumer.out" 2>"$TMP/consumer.err" &
RIG_PIDS+=("$!")
rig_wait 'grep -q "\"bound\":true" "$TMP/consumer.out"' 15 || fail "the consumer did not bind"
added() { jq -c 'select(.scene_added)' "$TMP/consumer.out" 2>/dev/null | grep -c . || true; }
P=0
provider() { # ID: a provider window with that app id, in the browser's unit
  P=$((P + 1))
  (
    printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-pikko-%s@p%s.service\n' "$BROWSER" "$P" \
      >"$PAP_DIR/cgroups/$BASHPID"
    exec "$PROBE" pap-provider "$1" good
  ) </dev/null >"$TMP/provider-$P.out" 2>"$TMP/provider-$P.err" &
  RIG_PIDS+=("$!")
  PROVIDER_PID=$!
  rig_wait "grep -q '\"mapped\":true' '$TMP/provider-$P.out'" 15 || fail "provider $1 did not map"
}
provider "$BROWSER"
rig_wait '[ "$(added)" -ge 1 ]' 15 || fail "the ordinary window's scene never reached the consumer"
kill "$PROVIDER_PID"
for id in "$BROWSER.Private" "$BROWSER.Fill"; do
  before="$(added)"
  provider "$id"
  sleep 2
  rig_assert_eq "$(added)" "$before" "a window calling itself $id reaches no consumer, in the browser's unit"
  kill "$PROVIDER_PID"
done
echo "private_and_fill_windows_reach_no_consumer OK"

one "$BROWSER.Private" private
echo "private_window_and_its_popup_are_black OK"
one "$BROWSER.Fill" fill
echo "fill_window_and_its_popup_are_black OK"
echo "browser_never_readable OK"
