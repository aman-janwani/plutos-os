#!/usr/bin/env bash
# The helper as the consumer of plutos_agent_v1 (Task 22): apps hand
# pikko-labwc their rings, and the helper reads them into the desktop tree
# agentd asks for. Nothing here has an accessibility tree, so a window the
# helper can show was read from its ring.
#
# The apps are the probe's pap-tree-provider, on an apps' socket, each in its
# own systemd scope as far as the test-hook labwc can tell; the probe's
# pap-admin plays the shell and grants their rights (no shell does yet, Task
# 24). The helper runs under the test driver, copied as `agentd`, because
# only agentd's pikko-input-helper is offered the consumer.
#   no_rights_no_tree
#   native_source_has_window_id_from_scene
#   frames_wait_for_the_surface_commit
#   resync_after_overflow_restores_tree
#   apps_learn_only_on_and_off (and off when the session ends)
#   a_press_goes_through_the_ring (and is answered from it)
#   a_press_without_act_is_refused_at_once
#   see_text_off_sends_no_value
#   a_never_show_app_is_not_even_asked
#   losing_sight_ends_a_pending_invoke
#   an_unanswered_press_is_asked_once_and_never_called_done
#   a_refusal_comes_before_its_sync
#   a_window_that_goes_ends_a_pending_invoke
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-pap-consumer.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 20 "$f" | cut -c -1500 >&2; done; }; exec 5>&- 7>&- 8>&- 9>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
XDG=org.pikkoos.PapTwin # the xdg app_id both windows set: their own word
ID=org.pikkoos.PapReal  # what their scopes name: their identity

cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins --examples
PROBE="$PWD/core/target/debug/examples/probe"

BIN="$TMP/bin"
mkdir -p "$BIN"
cp "$PROBE" "$BIN/pikko-shell"
cp "$PROBE" "$BIN/pap-conformance"
cp "$PWD/core/target/debug/examples/drive" "$BIN/agentd"
export PIKKO_INPUT_HELPER="$PWD/core/target/debug/pikko-input-helper"

CGROUPS="$TMP/cgroups"
mkdir -p "$CGROUPS"
export PIKKO_LABWC_TEST_CGROUP_DIR="$CGROUPS"
export PIKKO_LABWC_TEST_SOCK="$TMP/hook.sock"

fail() { echo "$*" >&2; exit 1; }

as_app() { # SCOPE CMD…: CMD as an app in that scope (it execs)
  local scope="$1"
  shift
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/%s\n' "$scope" >"$CGROUPS/$BASHPID"
  exec "$@"
}

count() { jq -c "$2" "$1" 2>/dev/null | grep -c . || true; } # FILE JQ

cmd() { # FD FILE COMMAND JQ: sends it and waits for one more line like JQ
  local before
  before="$(count "$2" "$4")"
  echo "$3" >&"$1"
  rig_wait "[ \"\$(count '$2' '$4')\" -gt $before ]" "${5:-15}" || fail "no answer to '$3'"
}

start_app() { # NAME FD TITLE SAYS PID_IN_SCOPE
  mkfifo "$TMP/$1.in"
  eval "exec $2<>\"$TMP/$1.in\""
  (as_app "app-flatpak-$ID-$5.scope" env WAYLAND_DISPLAY="$APPS" "$PROBE" pap-tree-provider "$XDG" "$3" "$4") \
    <"$TMP/$1.in" >"$TMP/$1.out" 2>"$TMP/$1.err" &
  RIG_PIDS+=("$!")
  rig_wait "grep -q '\"mapped\":true' '$TMP/$1.out'" 15 || fail "window $1 did not map"
}

grant() { cmd 5 "$TMP/admin.out" "set $ID $1 0" 'select(.done == "set")'; } # RIGHTS

rig_up --trusted
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
echo '{}' >"$TMP/guard.json"
APPS="$RIG_RUNTIME/wayland-apps"
rig_spawn "$PROBE" sandbox-socket "$APPS" >"$TMP/apps.out" 2>"$TMP/apps.err"
rig_wait "grep -q '^ready' '$TMP/apps.out'" 15 || fail "no apps socket"

mkfifo "$TMP/admin.in"
exec 5<>"$TMP/admin.in"
"$BIN/pikko-shell" pap-admin <"$TMP/admin.in" >"$TMP/admin.out" 2>"$TMP/admin.err" &
RIG_PIDS+=("$!")
rig_wait "grep -q '\"bound\":true' '$TMP/admin.out'" 15 || fail "pikko-shell did not bind the admin"

# Two windows of one app, each saying in its tree that it is the other: only
# the compositor's window ids tell whose tree is whose.
A="$TMP/a.out"
B="$TMP/b.out"
start_app a 8 "Twin A" "Twin B" 4242
start_app b 9 "Twin B" "Twin A" 4243

# One session of the driver: "$@" in order, one JSON line each.
session() { # NAME ARGS…
  local name="$1"
  shift
  "$BIN/agentd" --fake-guard "$TMP/guard.json" "$@" >"$TMP/$name.out" 2>"$TMP/$name.err"
}
session_bg() {
  session "$@" &
  SESSION_PID=$!
}
trees() { jq -c 'select(.kind == "tree") | .value' "$TMP/$1.out"; } # NAME
# The names under window TITLE in tree N of session NAME.
names() { # NAME N TITLE
  trees "$1" | sed -n "$2p" | jq -c --arg t "$3" '.windows[] | select(.name == $t) | [.nodes[].name]'
}
node() { # NAME N TITLE KEY FIELD
  trees "$1" | sed -n "$2p" | jq -r --arg t "$3" --arg k "$4" ".windows[] | select(.name == \$t) | .nodes[] | select(.key == \$k) | .$5"
}
app_names() { # FD FILE: what the app's tree holds now
  cmd "$1" "$2" names 'select(.names)'
  jq -c 'select(.names) | .names' "$2" | tail -n 1
}

# ---- no_rights_no_tree: what a real session is until the shell sets rights
session none pap-tree || fail "the read failed"
rig_assert_eq "$(trees none | jq -c '[.windows[] | [.hidden, (.nodes | length)]]')" '[[true,0],[true,0]]' "without a rights entry both windows are hidden whole"
rig_assert_eq "$(count "$A" 'select(.observed)')" 0 "and no app is asked for its tree"
echo "ok: no_rights_no_tree"

# ---- native_source_has_window_id_from_scene
grant 31
session_bg s1 pap-tree "wait:$TMP/held" pap-tree "wait:$TMP/shown" pap-tree "wait:$TMP/flooded" pap-tree '{"op":"pap_end"}' "wait:$TMP/end"
rig_wait '[ "$(trees s1 | wc -l)" -ge 1 ]' 20 || fail "no first tree"
rig_assert_eq "$(names s1 1 "Twin A")" "$(app_names 8 "$A")" "window Twin A has its own app's tree"
rig_assert_eq "$(names s1 1 "Twin B")" "$(app_names 9 "$B")" "window Twin B has its own app's tree"
rig_assert_eq "$(node s1 1 "Twin A" body value)" "the text of Twin B" "by window id, whatever the tree says it is"
rig_assert_eq "$(node s1 1 "Twin B" body value)" "the text of Twin A" "and the other one's"
rig_assert_eq "$(trees s1 | sed -n 1p | jq .lasting)" true "the frames came on fd 4"
echo "ok: native_source_has_window_id_from_scene"

# ---- frames_wait_for_the_surface_commit
cmd 8 "$A" "rename-held not yet on screen" 'select(.done == "rename-held")'
sleep 0.5
touch "$TMP/held"
rig_wait '[ "$(trees s1 | wc -l)" -ge 2 ]' 20 || fail "no second tree"
rig_assert_eq "$(node s1 2 "Twin A" status name)" ready "a change waits for the picture it belongs to"
cmd 8 "$A" show 'select(.done == "show")'
sleep 0.5
touch "$TMP/shown"
rig_wait '[ "$(trees s1 | wc -l)" -ge 3 ]' 20 || fail "no third tree"
rig_assert_eq "$(node s1 3 "Twin A" status name)" "not yet on screen" "and is there with it"
rig_assert_eq "$(trees s1 | sed -n 3p | jq .frames)" 1 "as one diff"
echo "ok: frames_wait_for_the_surface_commit"

# ---- resync_after_overflow_restores_tree
# The helper stops (as if it had no time) while 2 MB go into a 256 KiB ring:
# frames are lost for certain.
HELPER_PID="$(pgrep -P "$(pgrep -f "$BIN/agentd --fake-guard" | head -n 1)" -f pikko-input-helper | head -n 1)"
[ -n "$HELPER_PID" ] || fail "no helper process"
kill -STOP "$HELPER_PID"
echo "flood 2000000" >&8
sleep 1
kill -CONT "$HELPER_PID"
rig_wait '[ "$(count "$A" "select(.flooded)")" -ge 1 ]' 60 || fail "the flood never ended"
cmd 8 "$A" "rename after the flood" 'select(.done == "rename")'
FLOOD="$(jq -c 'select(.flooded) | .flooded' "$A")"
echo "flood: $FLOOD"
[ "$(jq .bytes <<<"$FLOOD")" -ge 2000000 ] || fail "less than 2 MB"
[ "$(jq .dropped <<<"$FLOOD")" -ge 1 ] || fail "the ring never overflowed, so nothing was shown"
sleep 2
touch "$TMP/flooded"
rig_wait '[ "$(trees s1 | wc -l)" -ge 4 ]' 20 || fail "no fourth tree"
rig_assert_eq "$(names s1 4 "Twin A")" "$(app_names 8 "$A")" "the helper's tree equals the app's after the flood"
rig_assert_eq "$(node s1 4 "Twin A" status name)" "after the flood" "and it goes on from there"
rig_assert_eq "$(names s1 4 "Twin B")" "$(app_names 9 "$B")" "the other window's tree is whole too"
echo "ok: resync_after_overflow_restores_tree"

# ---- apps_learn_only_on_and_off
rig_wait '[ "$(count "$A" "select(.observed.on == 0)")" -ge 1 ]' 10 || fail "the app was never told the session ended"
kill -0 "$SESSION_PID" || fail "the helper was gone by itself, so this shows nothing"
rig_assert_eq "$(jq -c 'select(.observed) | .observed | keys' "$A" | sort -u)" '["features","on"]' "observed says nothing else"
rig_assert_eq "$(jq -c 'select(.observed) | .observed.on' "$B" | paste -sd, -)" "1,0" "one on and one off for an app with nothing wrong"
touch "$TMP/end"
wait "$SESSION_PID" || fail "the session failed"
echo "ok: apps_learn_only_on_and_off"

# ---- a_press_goes_through_the_ring
# A window is named by its unit's app (Task 24), which the test-hook helper
# reads from the rig's cgroups folder (Task 41): the press names $ID.
press() { # NAME
  session "$1" "{\"PapInvoke\":{\"app_id\":\"$ID\",\"verb\":\"press\",\"key\":\"notes.new\",\"timeout_ms\":3000}}"
  jq -r 'select(.kind == "pap_invoked") | .value | if type == "object" then keys[0] else . end' "$TMP/$1.out"
}
pressed() { echo $(($(count "$A" 'select(.pressed)') + $(count "$B" 'select(.pressed)'))); }
rig_assert_eq "$(press p1)" "done" "the app did it and its ring said so"
rig_assert_eq "$(pressed)" 1 "it was asked once"
echo "ok: a_press_goes_through_the_ring"

# ---- a_press_without_act_is_refused_at_once
grant 3
START="$(date +%s%N)"
rig_assert_eq "$(press p2)" refused "the compositor's refusal is the answer"
TOOK=$((($(date +%s%N) - START) / 1000000))
[ "$TOOK" -lt 2500 ] || fail "the refusal took $TOOK ms: it waited for the app"
rig_assert_eq "$(pressed)" 1 "the app never heard of it"
echo "ok: a_press_without_act_is_refused_at_once"

# ---- see_text_off_sends_no_value
grant 1
session blind pap-tree || fail "the read failed"
rig_assert_eq "$(node blind 1 "Twin A" body name)" Body "the field is there"
rig_assert_eq "$(node blind 1 "Twin A" body value)" null "but not what is in it"
grep -q "the text of" "$TMP/blind.out" && fail "a value left the helper"
echo "ok: see_text_off_sends_no_value"

# ---- a_never_show_app_is_not_even_asked
# The list names the app's real identity; its windows call themselves XDG.
grant 31
mkdir -p "$HOME/.config/pikko"
echo "bundle_ids = [\"$ID\"]" >"$HOME/.config/pikko/never-show.toml"
OBSERVED="$(count "$B" 'select(.observed)')"
session never pap-tree || fail "the read failed"
rig_assert_eq "$(trees never | jq -c '[.windows[] | [.hidden, (.nodes | length)]]')" '[[true,0],[true,0]]' "both windows are hidden whole"
rig_assert_eq "$(count "$B" 'select(.observed)')" "$OBSERVED" "and the app never heard that anybody looks"
rm "$HOME/.config/pikko/never-show.toml"
echo "ok: a_never_show_app_is_not_even_asked"

# ---- losing_sight_ends_a_pending_invoke
# The apps take the press and say nothing. Whatever took the ring away, the
# asker doesn't wait its 8 s out, and the app isn't asked again.
cmd 8 "$A" mute 'select(.done == "mute")'
cmd 9 "$B" mute 'select(.done == "mute")'
pending_press() { # NAME: a press in the background, until the app has it
  BEFORE="$(pressed)"
  START="$(date +%s%N)"
  session_bg "$1" "{\"PapInvoke\":{\"app_id\":\"$ID\",\"verb\":\"press\",\"key\":\"notes.new\",\"timeout_ms\":8000}}"
  rig_wait '[ "$(pressed)" -gt "$BEFORE" ]' 15 || fail "the app never got the press"
}
ended() { # NAME: how that press ended
  wait "$SESSION_PID" || true
  local took=$((($(date +%s%N) - START) / 1000000)) how
  how="$(jq -r 'select(.kind == "pap_invoked") | .value | if type == "object" then keys[0] else . end' "$TMP/$1.out")"
  echo "$1: $how after $took ms"
  [ "$took" -lt 7000 ] || fail "it waited for an app that couldn't answer"
  case "$how" in gone | failed | refused) ;; *) fail "it says '$how'" ;; esac
  rig_assert_eq "$(pressed)" "$((BEFORE + 1))" "the app was asked once"
}
# ---- an_unanswered_press_is_asked_once_and_never_called_done
# The app took it and never says what came of it: the helper may click where
# the button is, but it never asks the app again, and "done" is the app's word.
BEFORE="$(pressed)"
session quiet "{\"PapInvoke\":{\"app_id\":\"$ID\",\"verb\":\"press\",\"key\":\"notes.new\",\"timeout_ms\":500}}"
HOW="$(jq -r 'select(.kind == "pap_invoked") | .value | if type == "object" then keys[0] else . end' "$TMP/quiet.out")"
case "$HOW" in fell_back | failed | gone | paused) ;; *) fail "an unanswered press says '$HOW'" ;; esac
rig_assert_eq "$(pressed)" "$((BEFORE + 1))" "the app was asked once"
echo "ok: an_unanswered_press_is_asked_once_and_never_called_done ($HOW)"

pending_press blinded
grant 0
ended blinded
echo "ok: losing_sight_ends_a_pending_invoke"

# ---- a_refusal_comes_before_its_sync
# What the helper's pairing rests on: 70 invokes at once, each followed by a
# sync, with 64 let through. Each refusal must come after the sync of the
# invoke before and before the sync of the one it refuses, and the app must
# have got exactly the rest.
grant 31
mkfifo "$TMP/cons.in"
exec 7<>"$TMP/cons.in"
"$BIN/pap-conformance" pap-consumer <"$TMP/cons.in" >"$TMP/cons.out" 2>"$TMP/cons.err" &
CONSUMER="$!"
RIG_PIDS+=("$CONSUMER")
rig_wait '[ "$(count "$TMP/cons.out" "select(.scene_added)")" -ge 2 ]' 15 || fail "the consumer got no scenes"
kill "$(pgrep -f "pap-tree-provider $XDG Twin B" | head -n 1)" 2>/dev/null || true
rig_wait '[ "$(count "$TMP/cons.out" "select(.scene_removed)")" -ge 1 ]' 15 || fail "Twin B did not close"
BEFORE="$(count "$A" 'select(.invoke)')"
cmd 7 "$TMP/cons.out" "invoke-sync-n 70" 'select(.done == "invoke-sync-n")'
sleep 1
jq -r 'if .invoke_refused then "refused" elif has("synced") then .synced else empty end' "$TMP/cons.out" >"$TMP/order"
REFUSED="$(awk '$1 == "refused" { r++; next } { if (r) print $1; if (r > 1) print "two refusals before one sync"; r = 0 } END { if (r) print "a refusal after the last sync" }' "$TMP/order" | paste -sd, -)"
[ -n "$REFUSED" ] || fail "nothing was refused, so nothing was shown"
GOT="$(jq -r 'select(.invoke) | .invoke.hex' "$A" | tail -n "+$((BEFORE + 1))" | python3 -c '
import sys
for h in sys.stdin: print(int.from_bytes(bytes.fromhex(h.strip()), "little"))')"
EXPECTED="$(python3 -c '
import sys
refused = {int(n) for n in sys.argv[1].split(",")}
print("\n".join(str(i) for i in range(70) if i not in refused))' "$REFUSED")"
rig_assert_eq "$GOT" "$EXPECTED" "the app got exactly the invokes not refused (refused: $REFUSED)"
echo "ok: a_refusal_comes_before_its_sync ($REFUSED refused)"

# ---- a_window_that_goes_ends_a_pending_invoke
kill "$CONSUMER"
pending_press closed
kill "$(pgrep -f "pap-tree-provider $XDG Twin A" | head -n 1)"
ended closed
echo "ok: a_window_that_goes_ends_a_pending_invoke"

echo "pap consumer OK"
