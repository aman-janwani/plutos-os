#!/usr/bin/env bash
# The shell's see-only PAP trees on a live session (Task 15, over rings since
# Task 23): the dock, the menu bar, the app grid and the home publish what
# they show, each a child of the desktop root keyed `shell.<surface>` with the
# screen bounds the compositor says it has, and none offers an action. The cc
# bar, banners, dialogs, cards, the lock screen and the polkit and secret
# prompts never publish anything. The helper runs under the test driver
# (`drive pap-dump all WAIT_MS`), its log in $TMP/dump*.err.
#   nothing_is_read_until_somebody_looks
#   dock_items_are_listed_without_actions
#   ccbar_and_cards_never_appear
#   never_show_apps_and_window_titles_never_appear (the dock, the menu bar,
#     its app menus, and the ask bar's "Ask to change" placeholder; the
#     privacy dots' names are covered in tests/pap-shell.spec.ts, as the rig
#     has no PipeWire stream to show one)
#   actions_from_shell_are_stripped
# The practice app plays an ordinary app with a window title, then (on the
# never-show list in $HOME/.config/pikko/never-show.toml, read by the shell
# and the helper) a never-show one.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=cc_lib.sh
. desktop/docker/cc-tests/cc_lib.sh
# shellcheck source=pap_lib.sh
. desktop/docker/cc-tests/pap_lib.sh

TMP="$(mktemp -d /tmp/cc-pap-shell.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$TMP"' EXIT
# On failure: each dump's shell.* nodes (bounds, how many children, what is
# under them by name) and the helper's and the shell's PAP lines.
diagnostics() {
  local f
  for f in "$TMP"/dump*.jsonl; do
    [ -e "$f" ] || continue
    echo "--- $f: top-level keys, then shell.* nodes" >&2
    jq -r '.nodes[]? | select(.key != null) | .key' "$f" 2>/dev/null | sort | uniq -c | head -n 20 >&2
    jq -c '.nodes[]? | select(.key // "" | startswith("shell.")) | {key, role, bounds, children: (.children // [] | length)}' "$f" >&2 2>/dev/null
    echo "--- $f: names (first 40)" >&2
    jq -r '.nodes[]? | select(.name != null) | "\(.role) \(.name)"' "$f" 2>/dev/null | head -n 40 >&2
  done
  for f in "$TMP"/dump*.err; do
    [ -e "$f" ] || continue
    echo "--- $f: PAP lines" >&2
    grep -i "pap" "$f" | tail -n 20 >&2 || echo "(none)" >&2
  done
  echo "--- shell.log: PAP lines" >&2
  grep -i "pap" "$RIG_OUT/shell.log" 2>/dev/null | tail -n 20 >&2 || echo "(none)" >&2
  echo "--- shell.log: last lines" >&2
  tail -n 30 "$RIG_OUT/shell.log" >&2 2>/dev/null || true
  echo "--- surfaces: $(shell_json '[(x["kind"], x["visible"]) for x in s["surfaces"]]' 2>&1)" >&2
}

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
# The rig's outputs are 1440x900 (HEADLESS-1 at 0,0).
SCREEN_W=1440
SCREEN_H=900
# Every shell surface that may publish a tree; nothing else may be keyed
# shell.* under the desktop root.
SHELL_TREES='["shell.dock","shell.menubar","shell.appgrid","shell.home"]'

shell_build
pap_build "$TMP/pap"

rig_up --trusted
export XDG_SESSION_TYPE=wayland
echo '{}' >"$TMP/guard.json"
# A home of the test's own: its never-show list is written below.
export HOME="$TMP/home"
mkdir -p "$HOME/.config/pikko"
PRACTICE=org.pikkoos.CcPractice
PRACTICE_NAME=CcPractice
PRACTICE_TITLE="Practice Mail"
# The dock and the menu bar (the dock shows only with the home off). The
# dock hides itself by default, and a hidden dock is out of every tree on
# purpose (aria-hidden): it is checked as it is when shown.
gsettings set org.pikkoos.appearance dock-autohide false
PIKKO_TEST_NO_DOCK=0 PIKKO_TEST_NO_MENUBAR=0 PIKKO_TEST_NO_HOME=1 shell_start
cc_pair_setup
practice_up() {
  rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page mail >"$TMP/mail.out" 2>&1
  rig_wait "grep -q '^ready' '$TMP/mail.out'" 30 || { cat "$TMP/mail.out" >&2; echo "the practice app did not start" >&2; exit 1; }
  APP_PID="$(sed -n 's/^ready pid=//p' "$TMP/mail.out" | head -n 1)"
}
# An ordinary app with a window title, in the dock and in front.
practice_up

dump_bg() { # OUT WAIT_MS: one PapRead of everything after WAIT_MS, in the background
  "$DRIVE" --fake-guard "$TMP/guard.json" pap-dump all "$2" >"$TMP/$1.jsonl" 2>"$TMP/$1.err" &
  DRIVE_PID=$!
}
dump_done() { wait "$DRIVE_PID" || { echo "pap-dump failed" >&2; exit 1; }; }
nodes() { jq -c '.nodes[]?' "$TMP/$1.jsonl"; } # OUT: the nodes a dump holds
# OUT KEY: the node keyed KEY and every node under it, one per line.
subtree() {
  jq -c -s --arg k "$2" '
    [.[] | .nodes[]?] as $all
    | ($all | map({key: (.id | tostring), value: .}) | from_entries) as $by
    | def under($n): $n, ($n.children // [] | .[] | $by[tostring] // empty | under(.));
      $all[] | select(.key == $k) | under(.)' "$TMP/$1.jsonl"
}
# A reply's err (empty when it is ok).
reply_err() { python3 -c 'import json, sys; e = json.loads(sys.argv[1]).get("err"); print(e or "")' "$1"; }

# What must never be read, on screen: an approval card (in the dock, the
# home being off) and a banner; the cc bar comes later (a working bar takes
# the banners off the screen).
shell_test ShowCard '{"kind":"needs_approval","id":"6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d","summary":"Free up 22 GB?","details":["Browser cache, 6.1 GB"],"not_run":[],"approve_label":"Free up 22 GB","place":"device"}' >/dev/null
notify-send -t 0 -a Mail "New mail" "Lunch at 1?" >/dev/null
rig_wait '[ "$(shell_json "s[\"banners\"]")" = 1 ]' 20 || { echo "the banner did not show" >&2; exit 1; }

# ---- nothing_is_read_until_somebody_looks
# The dock and the menu bar have a scene each, and not a byte in their rings.
rig_wait '[ "$(pap_hook "pap count" | jq .shell)" = 2 ]' 20 || { echo "not two shell scenes: $(pap_hook "pap count")" >&2; exit 1; }
rig_assert_eq "$(pap_rings | sort -u)" "0 4096" "every ring is empty, and takes one page"
echo "ok: nothing_is_read_until_somebody_looks"

# ---- dock_items_are_listed_without_actions
dump_bg dump1 7000
dump_done
ROOT="$(jq -r 'select(.kind == "snapshot") | .root' "$TMP/dump1.jsonl" | head -n 1)"
DESKTOP="$(nodes dump1 | jq -c --argjson r "$ROOT" 'select(.id == $r)')"
DOCK="$(nodes dump1 | jq -c 'select(.key == "shell.dock")')"
[ -n "$DOCK" ] || { echo "no shell.dock node" >&2; head -c 3000 "$TMP/dump1.jsonl" >&2; exit 1; }
rig_assert_eq "$(printf '%s' "$DESKTOP" | jq -c --argjson id "$(printf '%s' "$DOCK" | jq .id)" '.children | index($id) != null')" true \
  "shell.dock is a child of the desktop root"
rig_assert_eq "$(printf '%s' "$DOCK" | jq -r '.role')" Pane "the dock is a pane, not a window"
# Along the bottom of the screen, the screen's width: the layer surface's
# screen bounds, not the page's own (0, 0).
rig_assert_eq "$(printf '%s' "$DOCK" | jq -r '.bounds | "\(.x) \(.w) \(.y + .h) \(.y > 0)"')" "0 $SCREEN_W $SCREEN_H true" \
  "the dock's root has its screen bounds"
UNDER="$(subtree dump1 shell.dock)"
rig_assert_eq "$([ "$(printf '%s\n' "$UNDER" | grep -c .)" -gt 3 ] && echo yes || echo no)" yes "the dock's items are listed"
ALL_APPS="$(printf '%s\n' "$UNDER" | jq -c 'select(.name == "All apps")')"
rig_assert_eq "$(printf '%s' "$ALL_APPS" | jq -r '.role')" Button "the dock's All apps button is there"
rig_assert_eq "$(printf '%s\n' "$UNDER" | jq -c 'select((.actions // []) | length > 0)' | grep -c . || true)" 0 \
  "nothing in the dock offers an action"
rig_assert_eq "$(subtree dump1 shell.menubar | jq -c 'select((.actions // []) | length > 0)' | grep -c . || true)" 0 \
  "nothing in the menu bar offers an action"
# An ordinary app is named, its window title (hover text) is not.
SHELL_TEXT1="$( (subtree dump1 shell.dock; subtree dump1 shell.menubar) | jq -r '[.name, .description, (.value | strings)] | map(select(. != null)) | .[]')"
rig_assert_eq "$([ "$(printf '%s\n' "$SHELL_TEXT1" | grep -c "^$PRACTICE_NAME" || true)" -ge 1 ] && echo yes || echo no)" yes \
  "the practice app is in the shell's trees, by name"
for t in "$PRACTICE_TITLE" "$PRACTICE"; do
  rig_assert_eq "$(printf '%s\n' "$SHELL_TEXT1" | grep -cF "$t" || true)" 0 "no \"$t\" (hover text) in the shell's trees"
done
# Its items sit inside it, on the screen.
rig_assert_eq "$(printf '%s' "$ALL_APPS" | jq -r --argjson d "$DOCK" \
  '.bounds as $b | $d.bounds as $r | ($b.x >= $r.x and $b.y >= $r.y and $b.x + $b.w <= $r.x + $r.w and $b.y + $b.h <= $r.y + $r.h)')" true \
  "the dock's items are placed on the screen inside it"
echo "ok: dock_items_are_listed_without_actions"

# ---- ccbar_and_cards_never_appear
rig_assert_eq "$(nodes dump1 | jq -r 'select(.key // "" | startswith("shell.")) | .key' | jq -R -s -c --argjson ok "$SHELL_TREES" \
  'split("\n") | map(select(. != "")) | map(select(. as $k | $ok | index($k) | not))')" "[]" "only the four shell trees are keyed shell.*"
for k in shell.ccbar shell.banners shell.dialog shell.lock shell.greeter shell.firstrun shell.control_centre shell.notification_history; do
  rig_assert_eq "$(nodes dump1 | jq -c --arg k "$k" 'select(.key == $k)' | grep -c . || true)" 0 "no $k"
done
rig_assert_eq "$(pap_hook "pap count" | jq .shell)" 2 "only the dock and the menu bar have a scene"
rig_assert_eq "$(grep -c "pap read: [0-9]* window(s) and 2 shell surface(s)" "$TMP/dump1.err" || true)" 1 \
  "the helper has the dock's and the menu bar's trees, nothing else"
# No text of the card, the bar or the banner anywhere in the read of the
# shell trees (the bar and the banner are not even shell trees).
SHELL_TEXT="$( (subtree dump1 shell.dock; subtree dump1 shell.menubar) | jq -r '[.name, .description, (.value | strings)] | map(select(. != null)) | .[]')"
for t in "Free up 22 GB" "Browser cache" "Opening Files" "Lunch at 1?" "New mail"; do
  rig_assert_eq "$(printf '%s\n' "$SHELL_TEXT" | grep -cF "$t" || true)" 0 "no \"$t\" in the shell's trees"
done
# The cc bar on screen: still only the dock's and the menu bar's trees.
cc_call Bar working "Opening Files" >/dev/null
rig_wait '[ "$(shell_json "len([x for x in s[\"surfaces\"] if x[\"kind\"] == \"ccbar\" and x[\"visible\"]])")" = 1 ]' 20 \
  || { echo "the cc bar did not show" >&2; exit 1; }
dump_bg dump_bar 7000
dump_done
rig_assert_eq "$(pap_hook "pap count" | jq .shell)" 2 "the cc bar has no scene"
rig_assert_eq "$(nodes dump_bar | jq -c 'select(.key == "shell.ccbar")' | grep -c . || true)" 0 "no shell.ccbar"
rig_assert_eq "$(grep -c "pap read: [0-9]* window(s) and 2 shell surface(s)" "$TMP/dump_bar.err" || true)" 1 \
  "with the bar up, still the dock's and the menu bar's trees only"
rig_assert_eq "$( (subtree dump_bar shell.dock; subtree dump_bar shell.menubar) | jq -r '.name // empty' | grep -cF "Opening Files" || true)" 0 \
  "no \"Opening Files\" in the shell's trees"
# The bridge refuses a PAP call from the surfaces that never publish.
for s in ccbar banners dialog lock; do
  REPLY="$(shell_call_as "$s" '{"id":1,"body":{"call":"pap_open"}}')"
  rig_assert_eq "$([ -n "$(reply_err "$REPLY")" ] && echo refused || echo taken)" refused "$s may not open a tree"
done
echo "ok: ccbar_and_cards_never_appear"

# ---- never_show_apps_and_window_titles_never_appear
# The practice app goes on the never-show list and opens again (the dock
# and the menu bar are told of the new window): neither its name nor its
# window's title is in any shell tree (on screen, the dock still shows it).
printf 'bundle_ids = ["%s"]\n' "$PRACTICE" >"$HOME/.config/pikko/never-show.toml"
kill "$APP_PID"
rig_wait "! kill -0 $APP_PID 2>/dev/null" 10 || true
practice_up
sleep 1
dump_bg dump3 7000
dump_done
SHELL_TEXT3="$(nodes dump3 | jq -r 'select(.key // "" | startswith("shell.")) | .key' | while read -r k; do subtree dump3 "$k"; done |
  jq -r '[.name, .description, .key, (.value | strings)] | map(select(. != null)) | .[]')"
printf '%s\n' "$SHELL_TEXT3" | grep -qF "All apps" || { echo "no dock tree in the read" >&2; exit 1; }
for t in "$PRACTICE_NAME" "$PRACTICE_TITLE" "$PRACTICE"; do
  rig_assert_eq "$(printf '%s\n' "$SHELL_TEXT3" | grep -cF "$t" || true)" 0 "no \"$t\" (a never-show app) in the shell's trees"
done
# In front (it just opened), it is not named in the ask bar either: the
# menu bar's "Ask to change" leaves its name out.
REPLY="$(shell_call_as menu_bar '{"id":7,"body":{"call":"shell_open","args":{"target":"ask_bar"}}}')"
rig_assert_eq "$(reply_err "$REPLY")" "" "Ask to change is answered"
rig_assert_eq "$(shell_json 's["ask_placeholder"]')" "Ask to change this app" "the ask bar does not name a never-show app"
rig_key Escape || true
echo "ok: never_show_apps_and_window_titles_never_appear"

# ---- actions_from_shell_are_stripped
# The test hook holds the dock's page (it is told nobody observes, and what
# it sends is dropped) and speaks for it: a tree whose nodes offer press and
# an app verb, through every check a page's frame passes. The helper's read
# has none of it.
FRAME='{"kind":"snapshot","seq":1,"root":1,"nodes":[{"id":1,"role":"Pane","name":"Injected dock","children":[2],"actions":[1],"bounds":{"x":0,"y":0,"w":1440,"h":96}},{"id":2,"role":"Button","name":"Press me","actions":[1],"bounds":{"x":10,"y":10,"w":40,"h":40}}],"actions":[{"index":100,"id":"dock.open","label":"Open","params":[],"risk":"change","undo":"none"}],"more":false}'
# Nothing waits for a reader who may come, so somebody looks all the while.
"$DRIVE" --fake-guard "$TMP/guard.json" pap-tree "wait:$TMP/injected" pap-frames >"$TMP/dump2.jsonl" 2>"$TMP/dump2.err" &
DRIVE_PID=$!
rig_wait 'grep -q "\"kind\":\"tree\"" "$TMP/dump2.jsonl"' 15 || { echo "the helper read nothing" >&2; exit 1; }
shell_test PapInject dock "$FRAME" || { echo "the shell refused the frame" >&2; exit 1; }
sleep 1 # its picture, and its way to the helper
touch "$TMP/injected"
dump_done
PRESS="$(subtree dump2 shell.dock | jq -c 'select(.name == "Press me")')"
[ -n "$PRESS" ] || { echo "the injected tree is not in the read" >&2; head -c 3000 "$TMP/dump2.jsonl" >&2; exit 1; }
rig_assert_eq "$(printf '%s' "$PRESS" | jq -c '.actions // []')" "[]" "the injected button offers no action"
rig_assert_eq "$(subtree dump2 shell.dock | jq -c 'select((.actions // []) | length > 0)' | grep -c . || true)" 0 \
  "nothing in the injected tree offers an action"
rig_assert_eq "$(jq -c 'select(.kind == "snapshot") | .actions[]? | select(.id == "dock.open")' "$TMP/dump2.jsonl" | grep -c . || true)" 0 \
  "the dock's verb is not described"
rig_assert_eq "$(subtree dump2 shell.dock | jq -r 'select(.key == "shell.dock") | .bounds | "\(.x) \(.y + .h)"')" "0 $SCREEN_H" \
  "the injected root still has the dock's screen bounds"
echo "ok: actions_from_shell_are_stripped"

echo "pap shell OK"
