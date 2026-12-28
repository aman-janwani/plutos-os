#!/usr/bin/env bash
# Session test (issue #755): two screens. With the home up over the
# windows on its screen (a Super tap, ADR-0066), a click on an app on the
# other screen puts the home back and gives that app the keyboard, as a
# click on a window does. A normal window and a full-screen one; a click
# there without the home up is checked first (it brings the app in front of
# another window).
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=home_held.sh
. desktop/docker/session-tests/home_held.sh
trap rig_down EXIT

home_held_up 2
cargo build -q --manifest-path desktop/Cargo.toml --locked -p rig-probe --bin rig-click
CLICK="$PWD/desktop/target/debug/rig-click"
# The other screen.
OTHER=HEADLESS-1
if [ "$HOME_OUTPUT" = HEADLESS-1 ]; then
  OTHER=HEADLESS-2
fi
# A click in the middle of the other screen, wherever the shell put it in the
# layout: "X Y WIDTH HEIGHT" for rig-click (the layout's size).
other_middle() {
  wlr-randr --json | python3 -c '
import json, sys
outs = [o for o in json.load(sys.stdin) if o.get("enabled", True)]
def size(o):
    m = [m for m in o["modes"] if m.get("current")][0]
    s = o.get("scale", 1) or 1
    return int(m["width"] / s), int(m["height"] / s)
o = [o for o in outs if o["name"] == sys.argv[1]][0]
w, h = size(o)
right = max(x["position"]["x"] + size(x)[0] for x in outs)
bottom = max(x["position"]["y"] + size(x)[1] for x in outs)
print(o["position"]["x"] + w // 2, o["position"]["y"] + h // 2, right, bottom)
' "$OTHER"
}
catchers() { shell_json 'sorted(x["output"] for x in s["surfaces"] if x["kind"] == "home_catcher" and x["visible"])'; }
click_other() {
  local at
  at="$(other_middle)"
  # shellcheck disable=SC2086 # four numbers
  "$CLICK" $at
}

for kind in normal fullscreen; do
  APP_TEXT="$RIG_RUNTIME/$kind.txt"
  args=(--record "$APP_TEXT" "Other $kind")
  [ "$kind" = fullscreen ] && args=(--fullscreen "${args[@]}")
  rig_spawn python3 "$TESTAPP" "${args[@]}" >"$RIG_OUT/testapp-$kind.log" 2>&1
  pid="$RIG_LAST_PID"
  expect_front "Other $kind" "the $kind app is in front"
  on_other() { shell_json '[t["outputs"] for t in s["toplevels"] if t["activated"]]' | grep -q "$OTHER"; }
  if ! on_other; then
    rig_window_to "$OTHER"
  fi
  rig_wait 'on_other' 10 || fail "$(shell_json 's["toplevels"]')" "on $OTHER" "the $kind app is on the other screen"
  sleep 0.5
  # Another window in front, on the home's screen: the click is seen to land.
  rig_spawn python3 "$TESTAPP" "Decoy $kind" >"$RIG_OUT/testapp-decoy-$kind.log" 2>&1
  decoy="$RIG_LAST_PID"
  expect_front "Decoy $kind" "another window is in front"
  rig_window_to "$HOME_OUTPUT"
  sleep 0.5
  click_other
  expect_front "Other $kind" "a click on the $kind app on the other screen puts it in front"
  rig_type "a"
  expect_typed "$APP_TEXT" "a" "a click into the $kind app on the other screen gives it the keyboard"

  rig_key super
  expect_line "Super: the keyboard is in the Ask Plutos line ($kind app on the other screen)"
  rig_type "q"
  rig_wait '[ "$(composer)" = "focused|q" ]' 10 || fail "$(composer)" "focused|q" "typing goes in the line"
  rig_key ctrl+a
  rig_key BackSpace

  # Give the clear surface over the other screen time to come up (a
  # person's click comes later than a test's).
  rig_wait '[ "$(catchers)" = "['"'"'$OTHER'"'"']" ]' 10 || true
  sleep 0.5
  click_other
  expect_line_let_go "a click on the $kind app on the other screen puts the home back"
  rig_type "c"
  expect_typed "$APP_TEXT" "ac" "and the $kind app has the keyboard"
  kill "$pid" "$decoy"
  rig_wait '[ "$(shell_json "len(s[\"toplevels\"])")" = 0 ]' 10 || fail "$(front)" "[]" "the $kind app closed"
done

rig_log "t_home_other_screen: ok"
