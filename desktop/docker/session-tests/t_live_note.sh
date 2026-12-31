#!/usr/bin/env bash
# Session test: the Try-mode note (os/live/pikko-live-note). It is built and started
# under the rig's labwc, as the live session's user unit does, and:
# - AT-SPI reads its words, exactly (the plan's R8 text), on every screen: one note
#   per output, and none is a focusable node
# - it takes no keyboard focus: keys typed after it appears still reach the window
#   that had them
# - it takes no clicks: a click on the note reaches the window underneath
#   desktop/docker/rig-run.sh desktop/docker/session-tests/run.sh live_note
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -uo pipefail
cd "$(dirname "$0")/../../.." || exit 2
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
trap rig_down EXIT

WORDS="Trying Plutos OS. Nothing on this computer is touched."

# Its own workspace and lockfile; the target folder is the rig's (writable) one.
CARGO_TARGET_DIR="$PWD/desktop/target/live-note" \
  cargo build -q --manifest-path os/live/pikko-live-note/Cargo.toml --locked || exit 1
NOTE="$PWD/desktop/target/live-note/debug/pikko-live-note"
cargo build -q --manifest-path desktop/Cargo.toml --locked -p rig-probe --bin rig-click || exit 1
CLICK="$PWD/desktop/target/debug/rig-click"

rig_up --outputs 2 || exit 1
rig_output_place
OUTPUTS="$(rig_output_names | sort -V | tr '\n' ' ')"
rig_assert_eq "$OUTPUTS" "HEADLESS-1 HEADLESS-2 " "the rig has two screens"

# The window that has the keyboard and the pointer before the note comes: a text
# editor, and (maximised, no title bar) a window that logs clicks.
TYPED="$RIG_OUT/live-note-typed.txt"
CLICKS="$RIG_OUT/live-note-clicks.txt"
rm -f "$TYPED" "$CLICKS"
rig_spawn python3 "$PWD/desktop/docker/rig/testapp.py" --record "$TYPED" Typing >"$RIG_OUT/live-note-typing.log" 2>&1
rig_wait '[ -f "$TYPED" ] || { wtype -- x; sleep 0.3; [ -f "$TYPED" ]; }' 30 ||
  rig_assert_eq "never written" "written" "the editor takes keys before the note starts"
rig_assert_eq "$(cat "$TYPED")" "x" "the editor takes keys before the note starts"
rig_spawn python3 "$PWD/desktop/docker/rig/clicklog.py" "$CLICKS" >"$RIG_OUT/live-note-clicklog.log" 2>&1
sleep 2
# Control: with no note yet, a click at the note's place reaches that window.
"$CLICK" 720 15 2880 900
rig_wait '[ -s "$CLICKS" ]' 10 || { cat "$RIG_OUT/live-note-clicklog.log" >&2; rig_assert_eq "no click" "a click" "the click window gets a click with no note"; }
: >"$CLICKS"

# --- the note
rig_spawn "$NOTE" >"$RIG_OUT/live-note.log" 2>&1
NOTE_PID="$RIG_LAST_PID"
rig_wait 'python3 desktop/docker/rig/atspi_check.py --app pikko-live-note --require "label:$WORDS"' 30 || {
  cat "$RIG_OUT/live-note.log" >&2
  python3 desktop/docker/rig/atspi_check.py --app pikko-live-note --require "label:$WORDS" >&2
  rig_assert_eq "no such label" "$WORDS" "AT-SPI reads the note's words"
}
python3 desktop/docker/rig/atspi_check.py --app pikko-live-note --require "label:$WORDS" ||
  rig_assert_eq "problems" "none" "the note has no focusable node and says its words"

# One note per screen: a label with the words for each (frames of the same app).
count_notes() {
  python3 - "$WORDS" <<'PY'
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

want = sys.argv[1]
n = 0


def walk(a, depth=0):
    global n
    if a.get_role_name() == "label" and (a.get_name() or "") == want:
        n += 1
    if depth < 8:
        for i in range(a.get_child_count()):
            c = a.get_child_at_index(i)
            if c is not None:
                walk(c, depth + 1)


d = Atspi.get_desktop(0)
for i in range(d.get_child_count()):
    app = d.get_child_at_index(i)
    if app is not None and app.get_name() == "pikko-live-note":
        walk(app)
print(n)
PY
}
rig_wait '[ "$(count_notes)" = 2 ]' 15 || rig_assert_eq "$(count_notes)" 2 "one note per screen (AT-SPI)"
# And it is drawn on each: the dark bar is under the top centre of both screens.
for o in HEADLESS-1 HEADLESS-2; do
  shot() { rig_shot_output "note-$o" "$o" && [ "$(rig_pixel "note-$o" 720 8)" != "#000000" ]; }
  rig_wait shot 10 || rig_assert_eq "$(rig_pixel "note-$o" 720 8)" "the note's bar" "$o shows the note"
done

# It takes no keyboard: the editor still gets every key.
wtype -- "yz"
rig_wait '[ "$(cat "$TYPED")" = "xyz" ]' 10 ||
  rig_assert_eq "$(cat "$TYPED")" "xyz" "keys still reach the window that had them"

# It takes no clicks: a click on the note reaches the window underneath.
"$CLICK" 720 15 2880 900
rig_wait '[ -s "$CLICKS" ]' 10 || rig_assert_eq "no click" "a click" "a click on the note reaches the window below"
rig_assert_eq "$(cat "$CLICKS")" "720 15" "the click arrives where it was made"
kill -0 "$NOTE_PID" 2>/dev/null || rig_assert_eq "exited" "running" "the note is still running"
echo "live note ok"
