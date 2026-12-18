#!/usr/bin/env bash
# Session test: the Pikko labwc theme (title bars, Alt+Tab switcher, root menu).
# - A window with server-side decorations has a 40 px ink title bar: a
#   column scan finds the ink colour for exactly rows 0-39 above the client.
# - Alt+Tab (held) draws the switcher in ink at the screen centre.
# - The root menu (W-F10 in the rig) draws in ink; its Terminal item runs
#   `pikko-shellctl open-terminal`, which starts the first installed terminal
#   with the apps' socket in WAYLAND_DISPLAY, never labwc's real one
#   (/proc/<pid>/environ), with no pikko-shell running at all.
# - labwc logs no [ERROR] with the shipped config and theme, also after a
#   --reconfigure.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
trap 'rig_down; kill ${APP1:-} ${APP2:-} 2>/dev/null || true' EXIT

D="$PWD/desktop/session/data"
INK='#0E1116'

# Static: the shipped files say what the brief says.
grep -q '^window.active.title.bg.color: #0E1116$' "$D/themes/Pikko/labwc/themerc" ||
  rig_assert_eq "missing" "ink title bar" "themerc"
grep -q '<name>Pikko</name>' "$D/labwc/rc.xml" || rig_assert_eq "missing" "theme Pikko" "rc.xml"
grep -q '<cornerRadius>12</cornerRadius>' "$D/labwc/rc.xml" || rig_assert_eq "missing" "12" "cornerRadius"
for item in 'label="Terminal"' 'command="/usr/bin/pikko-shellctl open-terminal"' 'label="Log out"' 'command="/usr/bin/pikko-shellctl log-out"'; do
  grep -q "$item" "$D/labwc/menu.xml" || rig_assert_eq "missing" "$item" "the root menu"
done
# Log out is pikko-shellctl's: the shell's "Log out now?" while the shell
# runs, logind at once when it is down (ruling P31); never labwc's Exit.
! grep -q 'name="Exit"' "$D/labwc/menu.xml" "$D/labwc/rc.xml" || rig_assert_eq "Exit" "none" "no labwc Exit action"

export PIKKO_UI_DIST="${PIKKO_UI_DIST:-$PWD/desktop/ui/dist}"
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-shell --bin pikko-shellctl
SHELLCTL="$PWD/desktop/target/debug/pikko-shellctl"
# The fallback tool stays light: GIO, no GTK or WebKit.
! readelf -d "$SHELLCTL" | grep -Eq 'libgtk|libwebkit|libadwaita' || rig_assert_eq "links GTK" "GIO only" "pikko-shellctl's libraries"

LABWC_DIR="$(mktemp -d /tmp/pikko-labwc.XXXXXX)"
cp -R "$D/labwc/." "$LABWC_DIR/"
sed -i "s#command=\"/usr/bin/pikko-shellctl #command=\"$SHELLCTL #" "$LABWC_DIR/rc.xml" "$LABWC_DIR/menu.xml"
# The theme is found through XDG_DATA_HOME (the package puts it in /usr/share/themes).
XDG_DATA_HOME="$(mktemp -d /tmp/pikko-data.XXXXXX)"
export XDG_DATA_HOME
mkdir -p "$XDG_DATA_HOME/themes" "$XDG_DATA_HOME/applications"
cp -R "$D/themes/Pikko" "$XDG_DATA_HOME/themes/"
# A stand-in terminal (the rig has none installed): a process we can find.
cat >"$XDG_DATA_HOME/applications/foot.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Test terminal
Exec=sleep 600.25
DESKTOP
export GIO_USE_VFS=local

# As pikko-session does: labwc's children can see where the real socket is.
export PIKKO_WL_DIR=/tmp/pikko-wl-real-socket-folder
rig_up --labwc-config "$LABWC_DIR"
export XDG_CURRENT_DESKTOP=Pikko:wlroots
mkdir -p "$RIG_RUNTIME/pikko"
echo "WAYLAND_DISPLAY=wayland-7" >"$RIG_RUNTIME/pikko/apps.env"

no_errors() {
  if grep -q '\[ERROR\]' "$RIG_OUT/labwc.log"; then
    grep '\[ERROR\]' "$RIG_OUT/labwc.log" >&2
    rig_assert_eq "errors" "none" "labwc.log has no [ERROR] lines ($1)"
  fi
}
no_errors "start"
pkill -HUP -x labwc || true
sleep 1
no_errors "after --reconfigure"
labwc --reconfigure 2>/dev/null || true
sleep 1
no_errors "after labwc --reconfigure"

python3 desktop/docker/rig/testapp.py "Theme one" &
APP1=$!
rig_wait 'rig_shot probe && python3 - "$RIG_OUT/probe.png" <<PY
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
sys.exit(0 if any(im.getpixel((x, y)) == (14, 17, 22) for x in range(0, 1440, 4) for y in range(0, 300, 4)) else 1)
PY' 30 || rig_assert_eq "no ink" "a title bar" "the window gets an ink title bar"
sleep 1
rig_shot window
cp "$RIG_OUT/window.png" "$RIG_OUT/theme-window.png"

# Column scan: runs of exact ink pixels.
runs="$(python3 - "$RIG_OUT/window.png" <<'PY'
import sys
from collections import Counter
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
w, h = im.size
ink = (14, 17, 22)
c = Counter()
for x in range(w):
    y = 0
    while y < h:
        if im.getpixel((x, y)) == ink:
            s = y
            while y < h and im.getpixel((x, y)) == ink:
                y += 1
            c[y - s] += 1
        else:
            y += 1
print(max((n for n in c if c[n] >= 20), default=0))
PY
)"
rig_assert_eq "$runs" 40 "the title bar's ink column is exactly 40 px tall"
# And it starts at the top of the window (rows 0-39 above the client).
python3 - "$RIG_OUT/window.png" <<'PY' || rig_assert_eq "bad" "ok" "rows above the title bar are not ink, the 40 rows are"
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
w, h = im.size
ink = (14, 17, 22)
for x in range(w):
    col = [im.getpixel((x, y)) == ink for y in range(h)]
    for y in range(1, h - 41):
        if all(col[y:y + 40]) and not col[y - 1] and not col[y + 40]:
            sys.exit(0)
sys.exit(1)
PY
no_errors "after a window"

# Alt+Tab: the switcher draws in ink at the screen centre.
python3 desktop/docker/rig/testapp.py "Theme two" &
APP2=$!
sleep 2
rig_shot before_tab
before="$(rig_pixel before_tab 720 450)"
wtype -M alt -k Tab -s 2500 -m alt &
TABPID=$!
sleep 1
rig_shot during_tab
during="$(rig_pixel during_tab 720 450)"
wait "$TABPID" || true
[ "$before" != "$INK" ] || rig_assert_eq "$before" "not ink" "the screen centre before Alt+Tab"
[ "$during" != "$before" ] || rig_assert_eq "$during" "not $before" "Alt+Tab changes the screen centre"
rig_assert_eq "$(rig_pixel during_tab 430 405)" "$INK" "the switcher is drawn in ink"

# Root menu, with no shell running: Terminal starts a terminal on the apps' socket.
sleep 2
rig_key super+F10  # W-F10: ShowMenu root-menu (labwc-test/rc.xml)
sleep 1
rig_shot menu
# The menu opens at the top left (labwc puts it at 100,100 without a pointer); look for its ink.
python3 - "$RIG_OUT/menu.png" <<'PY' || rig_assert_eq "no ink" "a menu" "the root menu is drawn in ink"
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
n = sum(im.getpixel((x, y)) == (14, 17, 22) for x in range(104, 184, 2) for y in range(104, 164, 2))
sys.exit(0 if n > 300 else 1)
PY
rig_key Down
rig_key Return
rig_wait 'pgrep -f "sleep 600.25"' 15 || rig_assert_eq "none" "a terminal" "the root menu's Terminal starts a terminal"
TPID="$(pgrep -f 'sleep 600.25' | head -n 1)"
tenv="$(tr '\0' '\n' <"/proc/$TPID/environ")"
grep -qxF 'WAYLAND_DISPLAY=wayland-7' <<<"$tenv" || rig_assert_eq "$(grep '^WAYLAND_DISPLAY=' <<<"$tenv")" "WAYLAND_DISPLAY=wayland-7" "the terminal sees the apps socket"
# The terminal's WHOLE environment: nothing names the real socket or the
# compositor's private variables (it is an allowlist, not labwc's environment).
real="$(basename "$(rig_real_display)")"
grep -qF "$real" <<<"$tenv" && rig_assert_eq "names $real" "clean" "the terminal's environment holds no real socket name"
grep -qF "$RIG_RUNTIME/$real" <<<"$tenv" && rig_assert_eq "names the path" "clean" "the terminal's environment holds no real socket path"
grep -qF 'pikko-wl' <<<"$tenv" && rig_assert_eq "pikko-wl" "clean" "the terminal's environment holds no real-socket folder"
for v in PIKKO_WL_DIR WAYLAND_SOCKET LABWC_PID; do
  grep -q "^$v=" <<<"$tenv" && rig_assert_eq "$v set" "unset" "the terminal does not get $v"
done
grep -q '^HOME=' <<<"$tenv" || rig_assert_eq "no HOME" "HOME" "the terminal keeps the ordinary session variables"
grep -q '^XDG_RUNTIME_DIR=' <<<"$tenv" || rig_assert_eq "none" "XDG_RUNTIME_DIR" "the terminal can find the apps socket"
pkill -f 'sleep 600.25' || true

# No terminal installed: a plain error, exit 1.
rm "$XDG_DATA_HOME/applications/foot.desktop"
set +e
err="$(XDG_RUNTIME_DIR="$RIG_RUNTIME" "$SHELLCTL" open-terminal 2>&1)"
rc=$?
set -e
rig_assert_eq "$rc" 1 "open-terminal with no terminal exits 1"
grep -q 'no terminal is installed' <<<"$err" || rig_assert_eq "$err" "no terminal is installed…" "the plain error"
no_errors "end"
echo "theme screenshot: $RIG_OUT/theme-window.png"
