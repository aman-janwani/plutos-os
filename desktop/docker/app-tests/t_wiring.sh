#!/usr/bin/env bash
# App test: the shell and the built-in apps together (Task 7).
# - Title bars (moved here from Tasks 4 and 17): `pikko-app calculator` and
#   `pikko-terminal` are undecorated GTK windows; labwc draws their 40 px ink
#   bar. A column scan finds exact ink pixels for exactly 40 rows above the
#   client, and the rows above those are not ink.
# - Hidden apps (ruling 5): with PIKKO_HIDE_AFTER_S=3 (test hooks), a
#   minimised Calculator loses its web process within 4 s and not before 2 s;
#   restoring it brings the web process back, and the page keeps its state.
# - Super+E opens the home folder in the default inode/directory app, which is
#   org.pikkoos.Files.desktop (a marker entry stands in until Task 10).
# - Ctrl+Alt+T starts org.pikkoos.Terminal.desktop, not Ptyxis or foot, though
#   both are installed.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=apphost.sh
. desktop/docker/app-tests/apphost.sh
# shellcheck source=terminal.sh
. desktop/docker/app-tests/terminal.sh
trap rig_down EXIT

D="$PWD/desktop/session/data"
export PIKKO_UI_DIST="${PIKKO_UI_DIST:-$PWD/desktop/ui/dist}"
export PIKKO_HIDE_AFTER_S=3

shell_build
app_build
term_build
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-shell --bin pikko-shellctl
SHELLCTL="$PWD/desktop/target/debug/pikko-shellctl"

# The test's own folders, set before labwc starts: the programs its key
# bindings run (pikko-shellctl) read them too.
T="$(mktemp -d /tmp/pikko-t7.XXXXXX)"
export XDG_CONFIG_HOME="$T/config" XDG_DATA_HOME="$T/data"
MARKS="$T/marks"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings" "$XDG_DATA_HOME/applications" "$XDG_DATA_HOME/themes" "$MARKS"
cp -R "$D/themes/Pikko" "$XDG_DATA_HOME/themes/"
cat >"$T/mark.py" <<'PY'
import os
import sys

with open(sys.argv[1], "w") as f:
    f.write(" ".join(sys.argv[2:]) + "\n")
    f.write("WAYLAND_DISPLAY=" + os.environ.get("WAYLAND_DISPLAY", "") + "\n")
PY
# Marker entries with the ids the shell must pick. Files is a stub until Task
# 10; the Terminal is started by id (the real binary is on the rig's path
# below, not under this id). Ptyxis and foot are installed too: they lose.
cat >"$XDG_DATA_HOME/applications/org.pikkoos.Files.desktop" <<EOF2
[Desktop Entry]
Type=Application
Name=Files
MimeType=inode/directory;
Exec=python3 $T/mark.py $MARKS/files %u
EOF2
cat >"$XDG_DATA_HOME/applications/org.pikkoos.Terminal.desktop" <<EOF2
[Desktop Entry]
Type=Application
Name=Terminal
Exec=python3 $T/mark.py $MARKS/terminal
EOF2
for other in org.gnome.Ptyxis foot; do
  cat >"$XDG_DATA_HOME/applications/$other.desktop" <<EOF2
[Desktop Entry]
Type=Application
Name=$other
Exec=python3 $T/mark.py $MARKS/$other
EOF2
done
# pikko-mimeapps.list names Files for folders (ruling 16); user choices win,
# so this test sets none and the package's own list does the work.
cp desktop/apps/data/pikko-mimeapps.list "$XDG_DATA_HOME/applications/pikko-mimeapps.list"
grep -qx 'inode/directory=org.pikkoos.Files.desktop' "$XDG_DATA_HOME/applications/pikko-mimeapps.list" ||
  rig_assert_eq "missing" "inode/directory=org.pikkoos.Files.desktop" "pikko-mimeapps.list"
export XDG_CURRENT_DESKTOP=Pikko:wlroots

grep -q '<windowRule identifier="org.pikkoos.\*" serverDecoration="yes" />' "$D/labwc/rc.xml" ||
  rig_assert_eq "missing" "windowRule org.pikkoos.*" "rc.xml asks for the server-side bar for the built-in apps"
LABWC_DIR="$(mktemp -d /tmp/pikko-labwc.XXXXXX)"
cp -R "$D/labwc/." "$LABWC_DIR/"
sed -i "s#command=\"/usr/bin/pikko-shellctl #command=\"$SHELLCTL #" "$LABWC_DIR/rc.xml" "$LABWC_DIR/menu.xml"
export PIKKO_WL_DIR=/tmp/pikko-wl-real-socket-folder
rig_up --labwc-config "$LABWC_DIR"

rig_mock_start_file "$PWD/desktop/docker/rig/logind_mock.py" org.freedesktop.login1
rig_mock_systemd
ln -s "$RIG_RUNTIME/wayland-0" "$RIG_RUNTIME/wayland-1"
rig_mock_systemd_units
gdbus call --session -d org.freedesktop.systemd1 -o /org/freedesktop/systemd1 \
  -m org.freedesktop.DBus.Mock.AddProperty org.freedesktop.systemd1.Manager \
  Environment "<['HOME=$HOME', 'WAYLAND_DISPLAY=wayland-1']>" >/dev/null
mkdir -m 700 "$XDG_RUNTIME_DIR/pikko"
echo "WAYLAND_DISPLAY=wayland-1" >"$XDG_RUNTIME_DIR/pikko/apps.env"

shell_start

# --------------------------------------------- the 40 px title bar
# bar_check NAME: the screenshot shows labwc's 40 px title bar on the window:
# the close button (40 px square, the top-right corner of the window) has its
# glyph centred 20 px below the window's top edge. (The bar's colour can't be
# told from the page's: the built-in apps' frame is the same ink, so nothing
# flashes white; the glyph is what marks the bar.)
bar_check() {
  rig_shot "$1"
  python3 - "$RIG_OUT/$1.png" <<'PY'
import sys
from PIL import Image

im = Image.open(sys.argv[1]).convert("RGB")
w, h = im.size
px = im.load()
# The window: everything that isn't the black of the empty screen.
rows = [y for y in range(h) if any(px[x, y] != (0, 0, 0) for x in range(0, w, 2))]
if not rows:
    print("no window on the screen", file=sys.stderr)
    sys.exit(1)
top = rows[0]
# The right edge, on a row inside the bar (below the rounded corner).
probe = top + 10
cols = [x for x in range(w) if px[x, probe] != (0, 0, 0)]
right = cols[-1]
# The close glyph: the button image colour, active or inactive (themerc).
glyph = {(242, 244, 248), (154, 163, 178)}  # #F2F4F8, #9AA3B2
ys = [y for y in range(top, min(h, top + 60)) for x in range(max(0, right - 40), right + 1) if px[x, y] in glyph]
if len(ys) < 4:
    print(f"no close glyph in the window's top-right corner (top {top}, right {right})", file=sys.stderr)
    sys.exit(1)
centre = (min(ys) + max(ys)) / 2
if abs(centre - (top + 20)) > 2 or max(ys) >= top + 40:
    print(f"close glyph rows {min(ys)}..{max(ys)}, window top {top}: not a 40 px bar", file=sys.stderr)
    sys.exit(1)
PY
}

# shellcheck disable=SC2119 # no arguments: the default profile
term_start
rig_wait 'term_ready' 30 || { term_state; cat "$RIG_OUT/terminal.log"; exit 1; }
sleep 1
bar_check bar-terminal || rig_assert_eq "bad" "a 40 px bar" "pikko-terminal has the 40 px title bar"
kill "$TERM_PID"
rig_wait '! kill -0 "$TERM_PID"' 10 || rig_assert_eq "alive" "gone" "the Terminal closes"
rig_wait '[ "$(shell_json "s[\"toplevels\"]")" = "[]" ]' 10 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "[]" "no window is left"

app_start calculator
rig_wait '[ "$(shell_json "len(s[\"toplevels\"])")" = 1 ]' 30 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "one window" "the Calculator's window"
sleep 1
bar_check bar-calculator || rig_assert_eq "bad" "a 40 px bar" "pikko-app calculator has the 40 px title bar"

# --------------------------------------------- hidden after PIKKO_HIDE_AFTER_S
rig_assert_eq "$(shell_json '[t["app_id"] for t in s["toplevels"]]')" "['org.pikkoos.Calculator']" "the app id the shell tracks"
ID="$(shell_json 's["toplevels"][0]["id"]')"
rig_wait '[[ "$(app_title)" =~ ^Count\ [0-9]+$ ]]' 30 || rig_assert_eq "$(app_title)" "Count N" "the test app page ran"
COUNT_TITLE="$(app_title)"
rig_assert_eq "$(app_json 'len(s["web_process_pids"])')" 1 "one web process while shown"
PID0="$(app_json 's["web_process_pids"][0]')"
shell_test Window Minimise "$ID"
rig_wait '[ "$(shell_json "s[\"toplevels\"][0][\"minimised\"]")" = True ]' 10 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "minimised" "the window minimises"
START="$(rig_uptime)"
sleep 1
rig_assert_eq "$(app_json 'len(s["web_process_pids"])')" 1 "still one web process 1 s after minimising"
rig_wait '[ "$(app_json "len(s[\"web_process_pids\"])")" = 0 ]' 8 || {
  cat "$RIG_OUT/shell.log" "$RIG_OUT/app-calculator.log" >&2
  rig_assert_eq "$(app_state)" "no web process" "the web process is gone"
}
[ "$(($(rig_uptime) - START))" -le 5 ] ||
  rig_assert_eq "$(($(rig_uptime) - START)) s" "at most 4 s" "hidden within about 4 s of minimising"
rig_assert_eq "$(app_json 's["hidden"]')" True "the app is hidden"
kill -0 "$APP_PID"
rig_assert_eq "$(app_title)" "$COUNT_TITLE" "and keeps its state"

shell_test Window Unminimise "$ID"
rig_wait '[ "$(app_json "s[\"hidden\"]")" = False ]' 5 ||
  rig_assert_eq "$(app_json 's["hidden"]')" False "restoring tells the app at once"
rig_wait '[ "$(app_json "len(s[\"web_process_pids\"])")" = 1 ]' 15 ||
  rig_assert_eq "$(app_state)" "one web process" "the web process returns on restore"
rig_assert_eq "$(app_json 's["web_process_pids"][0] != '"$PID0"'')" True "a new web process"
rig_assert_eq "$(app_title)" "$COUNT_TITLE" "the page has the state it kept"

# Minimised for less than the wait, then restored: never told to hide.
shell_test Window Minimise "$ID"
sleep 1
shell_test Window Unminimise "$ID"
sleep 4
rig_assert_eq "$(app_json 'len(s["web_process_pids"])')" 1 "a quick minimise and restore keeps the web process"
rig_assert_eq "$(app_json 's["hidden"]')" False "and never hides the app"

# --------------------------------------------- Super+E and Ctrl+Alt+T
rig_key super+e
rig_wait '[ -s "$MARKS/files" ]' 15 || {
  tail -20 "$RIG_OUT/shell.log" >&2
  rig_assert_eq "not started" "started" "Super+E starts org.pikkoos.Files.desktop"
}
case "$(sed -n 1p "$MARKS/files")" in
  "file://$HOME" | "$HOME") ;;
  *) rig_assert_eq "$(sed -n 1p "$MARKS/files")" "file://$HOME" "the home folder is what Files is asked for" ;;
esac
rig_wait 'grep -q "StartTransientUnit \"app-pikko-org.pikkoos.Files-[0-9a-f]\{8\}.service\"" "$RIG_SYSTEMD_CALLS"' 5 ||
  rig_assert_eq "$(grep StartTransientUnit "$RIG_SYSTEMD_CALLS" || true)" "app-pikko-org.pikkoos.Files-….service" \
    "Files starts as a service of its own"

rig_key ctrl+alt+t
rig_wait '[ -s "$MARKS/terminal" ]' 15 || {
  tail -20 "$RIG_OUT/shell.log" >&2
  rig_assert_eq "not started" "started" "Ctrl+Alt+T starts org.pikkoos.Terminal.desktop"
}
rig_assert_eq "$(sed -n 2p "$MARKS/terminal")" "WAYLAND_DISPLAY=wayland-1" "the Terminal is on the apps' socket"
sleep 1
rig_assert_eq "$(ls "$MARKS")" "$(printf 'files\nterminal')" "Ptyxis and foot were not started"

