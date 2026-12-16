#!/usr/bin/env bash
# Session test: Print (Task 23), through labwc's shipped rc.xml (its copy
# names the pikko-shellctl just built).
# - Print saves exactly one PNG, the whole screen at 1440x900, under the
#   test home's Pictures/Screenshots (made when missing; 0644, no wider),
#   named "Screenshot from %Y-%m-%d %H-%M-%S.png", and it is what the
#   compositor shows (pixels match grim's own shot).
# - One notification, "Screenshot saved" with the file name; its Open opens
#   the file in the default image app (a test entry writing a marker), in a
#   service of its own on the apps' socket.
# - A symlink planted in place of the Screenshots folder is never followed:
#   nothing is written where it points, and the notification says it wasn't
#   saved.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
trap rig_down EXIT

SCHEMA_DIR="$(mktemp -d /tmp/pikko-schemas.XXXXXX)"
glib-compile-schemas --strict --targetdir="$SCHEMA_DIR" "$PWD/desktop/session/data/schemas"
export GSETTINGS_SCHEMA_DIR="$SCHEMA_DIR"
export GSETTINGS_BACKEND=keyfile

shell_build
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-shell --bin pikko-shellctl
SHELLCTL="$PWD/desktop/target/debug/pikko-shellctl"

# A test home of its own, with no Pictures folder yet.
T="$(mktemp -d /tmp/pikko-t23p.XXXXXX)"
export HOME="$T/home" XDG_CONFIG_HOME="$T/home/.config" XDG_DATA_HOME="$T/home/.local/share"
MARKS="$T/marks"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/glib-2.0/settings" "$XDG_DATA_HOME/applications" "$MARKS"
cat >"$T/mark.py" <<'PY'
import os
import sys

with open(sys.argv[1], "w") as f:
    f.write(" ".join(sys.argv[2:]) + "\n")
    f.write("WAYLAND_DISPLAY=" + os.environ.get("WAYLAND_DISPLAY", "") + "\n")
PY
cat >"$XDG_DATA_HOME/applications/org.pikkoos.TestViewer.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Test Viewer
MimeType=image/png;
Exec=python3 $T/mark.py $MARKS/viewer %f
EOF
cat >"$XDG_CONFIG_HOME/mimeapps.list" <<EOF
[Default Applications]
image/png=org.pikkoos.TestViewer.desktop
EOF

LABWC_DIR="$(mktemp -d /tmp/pikko-labwc.XXXXXX)"
cp -R "$PWD/desktop/session/data/labwc/." "$LABWC_DIR/"
grep -q '<keybind key="Print"><action name="Execute" command="/usr/bin/pikko-shellctl screenshot" /></keybind>' \
  "$LABWC_DIR/rc.xml" || rig_assert_eq "missing" "Print" "the shipped rc.xml binds Print"
sed -i "s#command=\"/usr/bin/pikko-shellctl #command=\"$SHELLCTL #" "$LABWC_DIR/rc.xml"
# The file-type index real installs keep (dpkg and Flatpak run this): GLib
# 2.88 registers an app's MimeType= types from mimeinfo.cache.
update-desktop-database "$XDG_DATA_HOME/applications"
rig_up --labwc-config "$LABWC_DIR"

rig_mock_systemd
ln -s "$(rig_real_display)" "$RIG_RUNTIME/wayland-1"
# An app's own service runs from the mock, as systemd starts it.
rig_mock_systemd_units
gdbus call --session -d org.freedesktop.systemd1 -o /org/freedesktop/systemd1 \
  -m org.freedesktop.DBus.Mock.AddProperty org.freedesktop.systemd1.Manager \
  Environment "<['HOME=$HOME', 'WAYLAND_DISPLAY=wayland-1']>" >/dev/null

# The wallpaper, so the screen isn't one flat colour.
PIKKO_TEST_NO_WALLPAPER=0 shell_start
sleep 3
rig_shot before

SHOTS="$HOME/Pictures/Screenshots"
pngs() { find "$SHOTS" -maxdepth 1 -name '*.png' 2>/dev/null | wc -l; }
notes() { shell_json 's["notifications"]'; }
rig_assert_eq "$(notes)" 0 "no notification yet"

rig_key Print
rig_wait '[ "$(pngs)" -ge 1 ] && [ "$(notes)" -ge 1 ]' 20 || {
  tail -20 "$RIG_OUT/shell.log" >&2
  rig_assert_eq "$(pngs) $(notes)" "1 1" "Print saves a screenshot and says so"
}
sleep 1
rig_assert_eq "$(pngs)" 1 "exactly one PNG"
rig_assert_eq "$(notes)" 1 "exactly one notification"
rig_assert_eq "$(find "$HOME/Pictures" -mindepth 1 | wc -l)" 2 "only the folder and the file under Pictures"
FILE="$(find "$SHOTS" -maxdepth 1 -name '*.png')"
NAME="$(basename "$FILE")"
[[ "$NAME" =~ ^Screenshot\ from\ [0-9]{4}-[0-9]{2}-[0-9]{2}\ [0-9]{2}-[0-9]{2}-[0-9]{2}\.png$ ]] ||
  rig_assert_eq "$NAME" "Screenshot from %Y-%m-%d %H-%M-%S.png" "the file's name"
rig_assert_eq "$(stat -c %a "$FILE")" 644 "the file is 0644"
rig_assert_eq "$(stat -c %U "$SHOTS")" "$(id -un)" "the folder is the user's"
python3 - "$FILE" "$RIG_OUT/before.png" <<'PY' || rig_assert_eq "differs" "same" "the screenshot is the screen"
import sys

from PIL import Image

shot = Image.open(sys.argv[1])
assert shot.format == "PNG", shot.format
assert shot.size == (1440, 900), shot.size
ref = Image.open(sys.argv[2]).convert("RGB")
shot = shot.convert("RGB")
colours = set()
for x, y in [(10, 10), (720, 450), (1430, 890), (300, 600), (1200, 200), (5, 880)]:
    a, b = shot.getpixel((x, y)), ref.getpixel((x, y))
    assert max(abs(p - q) for p, q in zip(a, b)) <= 2, (x, y, a, b)
    colours.add(a)
assert len(colours) > 1, "one flat colour"
PY

# The notification: fixed words and the file name; Open opens the file.
reply="$(shell_call_as banners '{"id":1,"body":{"call":"notify_action","args":{"id":1,"action":"open"}}}')"
rig_assert_eq "$(json_get "$reply" 'j.get("err")')" None "Open on the notification"
rig_wait '[ -s "$MARKS/viewer" ]' 15 || {
  tail -20 "$RIG_OUT/shell.log" >&2
  rig_assert_eq "not opened" "opened" "Open opens the screenshot"
}
rig_assert_eq "$(sed -n 1p "$MARKS/viewer")" "$FILE" "the screenshot itself"
rig_assert_eq "$(sed -n 2p "$MARKS/viewer")" "WAYLAND_DISPLAY=wayland-1" "on the apps' socket"
grep -q 'StartTransientUnit "app-pikko-org.pikkoos.TestViewer@[0-9a-f]\{8\}.service"' "$RIG_SYSTEMD_CALLS" ||
  rig_assert_eq "no unit" "service" "the viewer gets a service of its own"
rig_assert_eq "$(notes)" 0 "Open dismisses the notification"
if grep -q 'Screenshot saved' "$RIG_OUT/shell.log"; then
  rig_assert_eq "logged" "not logged" "the notification isn't written to the log"
fi

# A symlink in place of the folder: never followed.
ELSEWHERE="$T/elsewhere"
mkdir -p "$ELSEWHERE"
mv "$SHOTS" "$T/moved"
ln -s "$ELSEWHERE" "$SHOTS"
rig_key Print
rig_wait '[ "$(notes)" -ge 1 ]' 20 || rig_assert_eq "$(notes)" 1 "a failed Print says so"
rig_assert_eq "$(find "$ELSEWHERE" -mindepth 1 | wc -l)" 0 "nothing written through the link"
[ -L "$SHOTS" ] || rig_assert_eq "replaced" "the link" "the link is left alone"

kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"
