#!/usr/bin/env bash
# A page's tree goes with its picture (Task 23): what the tree of seq N says
# is already in the window when the compositor is told N, never before.
#
# The test app flickers (F9): 400 changes at uneven moments, each a colour
# over the whole window and the number it stands for in the page's tree. The
# test build of labwc writes down, for every seq that takes effect, the colour
# in the middle of the picture the window has from that very commit. The
# probe, as the consumer, says from which seq on the tree says which number.
#   the_test_sees_a_tree_that_is_early (the control: the test build sends its
#     seqs with the next paint, as if a page's picture were there at once)
#   tree_state_n_belongs_to_frame_n
#   tree_state_n_belongs_to_frame_n_under_load (two busy loops a CPU)
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=../app-tests/apphost.sh
. desktop/docker/app-tests/apphost.sh
# shellcheck source=pap_lib.sh
. desktop/docker/cc-tests/pap_lib.sh

TMP="$(mktemp -d /tmp/cc-pap-frames.XXXXXX)"
LOAD=()
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.err "$TMP"/*.out "${RIG_OUT:-/nonexistent}"/app-calculator.log; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 15 "$f" | cut -c -600 >&2; done; }; [ "${#LOAD[@]}" -eq 0 ] || kill "${LOAD[@]}" 2>/dev/null; exec 5>&- 7>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
fail() { echo "$*" >&2; exit 1; }

pap_build "$TMP/pap"
app_build
APP_BIN="$(pap_app_bin "$APP_BIN")"
export PIKKO_LABWC_TEST_PAP_PIXELS="$TMP/pixels"
rig_up --trusted
pap_admin_up
pap_grant org.pikkoos.Calculator 3

flicker() { # NAME [KEY CHANGES]: one run; $TMP/NAME.json says how it went
  local key="${2:-F9}" changes="${3:-400}"
  : >"$TMP/pixels"
  app_start calculator
  rm -f "$TMP/cons.in"
  mkfifo "$TMP/cons.in"
  exec 7<>"$TMP/cons.in"
  "$TMP/pap/bin/pap-conformance" pap-consumer <"$TMP/cons.in" >"$TMP/$1.out" 2>"$TMP/$1.err" &
  local consumer=$!
  RIG_PIDS+=("$consumer")
  rig_wait "grep -q scene_added '$TMP/$1.out'" 30 || fail "$1: the window has no scene"
  echo "follow flicker" >&7
  echo subscribe >&7
  rig_wait "grep -q '\"name\":\"flicker 0\"' '$TMP/$1.out'" 30 || fail "$1: no tree came over the ring"
  rig_key "$key"
  rig_wait "grep -q '\"name\":\"flicker $changes\"' '$TMP/$1.out'" 180 || fail "$1: change $changes never came: $(tail -n 1 "$TMP/$1.out")"
  # The page is done, and its last seq takes effect with nothing after it.
  local last
  last="$(jq -r 'select(.said) | .said.seq' "$TMP/$1.out" | tail -n 1)"
  rig_wait "[ \"\$(tail -n 1 '$TMP/pixels' | cut -d' ' -f1)\" -ge $last ]" 30 || fail "$1: seq $last was never committed"
  sleep 0.5
  cp "$TMP/pixels" "$TMP/$1.pixels"
  kill "$consumer" "$APP_PID"
  rig_wait "! kill -0 $APP_PID 2>/dev/null" 20 || true
  exec 7>&-
  python3 -I - "$TMP/$1.out" "$TMP/$1.pixels" >"$TMP/$1.json" <<'PY'
import bisect, collections, json, sys

said, heard = [], []  # (seq, number) as the tree says it; seqs as the consumer heard them
for line in open(sys.argv[1]):
    o = json.loads(line)
    if "said" in o and o["said"]["name"].startswith("flicker "):
        said.append((o["said"]["seq"], int(o["said"]["name"].split()[1])))
    if "scene_committed" in o:
        heard.append(o["scene_committed"]["seq"])
seqs = [s for s, _ in said]
commits = early = unread = 0
behind = collections.Counter()
worst = []
shown = []
for line in open(sys.argv[2]):
    seq, rgb = line.split()[:2]
    if len(rgb) != 6:
        unread += 1
        continue
    at = bisect.bisect_right(seqs, int(seq)) - 1
    if at < 0:
        continue
    tree = said[at][1]
    r, g, b = (int(rgb[i:i + 2], 16) for i in (0, 2, 4))
    flickering = abs(b - 128) <= 2 and r % 4 in (0, 1, 3) and g % 4 in (0, 1, 3)
    picture = round(r / 4) + 64 * round(g / 4) if flickering else 0
    commits += 1
    shown.append(int(seq))
    if tree > picture:
        early += 1
        worst.append([int(seq), tree, picture])
    behind[max(0, picture - tree)] += 1
print(json.dumps({"commits": commits, "early": early, "unread": unread,
                  "changes_behind": dict(sorted(behind.items())), "examples": worst[:5],
                  "last": [said[-1][0], shown[-1] if shown else None],
                  "consumer_heard_each": bool(heard) and heard == [s for s in shown if s <= heard[-1]][-len(heard):]}))
PY
  echo "$1: $(cat "$TMP/$1.json")"
  rig_assert_eq "$(jq .unread "$TMP/$1.json")" 0 "every picture was read"
}

# ---- the_test_sees_a_tree_that_is_early
PIKKO_TEST_PAP_COMMIT=early flicker control
[ "$(jq .commits "$TMP/control.json")" -ge 50 ] || fail "too few commits to show anything"
[ "$(jq .early "$TMP/control.json")" -ge 1 ] || fail "seqs sent with the next paint were never early, so this shows nothing"
echo "ok: the_test_sees_a_tree_that_is_early"

belongs() { # NAME
  [ "$(jq .commits "$TMP/$1.json")" -ge 50 ] || fail "too few commits to show anything"
  rig_assert_eq "$(jq .early "$TMP/$1.json")" 0 "no tree is ahead of its picture"
  rig_assert_eq "$(jq '.last[0] <= .last[1]' "$TMP/$1.json")" true "the last change's tree is committed"
  rig_assert_eq "$(jq .consumer_heard_each "$TMP/$1.json")" true "the consumer hears the seq of the frame that shows it"
}

# ---- tree_state_n_belongs_to_frame_n
flicker plain
belongs plain
echo "ok: tree_state_n_belongs_to_frame_n"

# ---- tree_state_n_belongs_to_frame_n_under_load
for _ in $(seq $((2 * $(nproc)))); do
  (while :; do :; done) &
  LOAD+=("$!")
done
# The page draws a few times a second now: fewer changes will do.
flicker load F8 100
belongs load
echo "ok: tree_state_n_belongs_to_frame_n_under_load"

echo "pap frames OK"
