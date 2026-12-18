#!/usr/bin/env bash
# Session test: the native wallpaper and the glass slices. The shell draws
# one of four bundled wallpapers on a background-layer surface per
# screen, decoded once per screen size. The schema (org.pikkoos.shell) must
# compile; pixel (720,520) of screen 1 matches the sunrise
# picture cut the same way (dE <= 3); `gsettings set wallpaper night` changes it within
# 2 s; a second screen gets its own surface and takes a per-screen choice;
# the menu bar glass slice is 180x4 for a 1440x32 bar. Writes PSS readings
# (shell without and with wallpapers) to $RIG_OUT/wallpaper-mem.txt.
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

WALLPAPERS="$PWD/desktop/session/data/wallpapers"
SCHEMAS="$PWD/desktop/session/data/schemas"

# The schema compiles, strictly, and says what the plan says.
SCHEMA_DIR="$(mktemp -d /tmp/pikko-schemas.XXXXXX)"
glib-compile-schemas --strict --targetdir="$SCHEMA_DIR" "$SCHEMAS"
export GSETTINGS_SCHEMA_DIR="$SCHEMA_DIR"
# The shell and the gsettings tool must share one store; the rig has no dconf.
export GSETTINGS_BACKEND=keyfile
rig_up
export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"
rig_assert_eq "$(gsettings get org.pikkoos.shell wallpaper)" "'sunrise'" "the wallpaper defaults to sunrise"
rig_assert_eq "$(gsettings get org.pikkoos.shell wallpaper-per-output)" "@a{ss} {}" "no screen has its own wallpaper"
if gsettings set org.pikkoos.shell wallpaper neon 2>/dev/null; then
  rig_assert_eq "accepted" "refused" "an unknown wallpaper name"
fi
rig_assert_eq "$(gsettings range org.pikkoos.shell wallpaper | tr '\n' ' ')" "enum 'sunrise' 'dawn' 'night' 'monsoon' " "the four bundled wallpapers"

# Reference colours: the picture scaled to cover the screen and the 18 px it
# drifts in, cut around its tree (78% across, 45% down), at the middle of the
# drift. It is a picture of grass and sky, so a 9x9 patch is averaged.
ref_pixel() { # NAME X Y
  python3 - "$WALLPAPERS/$1.jpg" "$2" "$3" <<'PY'
import math, sys
from PIL import Image, ImageStat

x, y = int(sys.argv[2]), int(sys.argv[3])
W, H, DRIFT = 1440, 900, 18
im = Image.open(sys.argv[1]).convert("RGB")
k = max((W + DRIFT) / im.width, H / im.height)
w, h = math.ceil(im.width * k), math.ceil(im.height * k)
left, top = round((w - W - DRIFT) * 0.78) + DRIFT // 2, round((h - H) * 0.45)
im = im.resize((w, h), Image.BILINEAR).crop((left + x - 4, top + y - 4, left + x + 5, top + y + 5))
print("#%02X%02X%02X" % tuple(round(v) for v in ImageStat.Stat(im).mean))
PY
}
# The same patch of a screenshot.
patch_of() { # SHOT X Y
  python3 - "$RIG_OUT/$1.png" "$2" "$3" <<'PY'
import sys
from PIL import Image, ImageStat

x, y = int(sys.argv[2]), int(sys.argv[3])
im = Image.open(sys.argv[1]).convert("RGB").crop((x - 4, y - 4, x + 5, y + 5))
print("#%02X%02X%02X" % tuple(round(v) for v in ImageStat.Stat(im).mean))
PY
}

# CIE76 colour difference between two #RRGGBB values.
delta_e() {
  python3 - "$1" "$2" <<'PY'
import math, sys

def lab(h):
    c = [int(h[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    c = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in c]
    x = (0.4124 * c[0] + 0.3576 * c[1] + 0.1805 * c[2]) / 0.95047
    y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    z = (0.0193 * c[0] + 0.1192 * c[1] + 0.9505 * c[2]) / 1.08883
    f = lambda t: t ** (1 / 3) if t > 216 / 24389 else (24389 / 27 * t + 16) / 116
    fx, fy, fz = f(x), f(y), f(z)
    return 116 * fy - 16, 500 * (fx - fy), 200 * (fy - fz)

print(f"{math.dist(lab(sys.argv[1]), lab(sys.argv[2])):.2f}")
PY
}

near() { # SHOT X Y WANT -> succeeds when the patch is within dE 3
  python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) <= 3 else 1)' \
    "$(delta_e "$(patch_of "$1" "$2" "$3")" "$4")"
}

SUNRISE="$(ref_pixel sunrise 720 520)"
NIGHT="$(ref_pixel night 720 520)"
MONSOON="$(ref_pixel monsoon 720 520)"
if near_ref=$(delta_e "$SUNRISE" "$NIGHT") && python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) > 10 else 1)' "$near_ref"; then :; else
  rig_assert_eq "$SUNRISE" "different from $NIGHT" "the sunrise and night references differ"
fi

shell_build

# Before: the shell with no wallpaper (a test-hooks switch), for the memory line.
PIKKO_TEST_NO_WALLPAPER=1 shell_start
sleep 2
BEFORE_KB="$(rig_mem "$SHELL_PID")"
kill "$SHELL_PID"
rig_wait '! kill -0 "$SHELL_PID"' 10
rig_wait '! rig_bus_has session org.pikkoos.Shell' 10

PIKKO_TEST_NO_WALLPAPER=0 shell_start
wp_count() { shell_json 'sorted(x["output"] for x in s["surfaces"] if x["kind"] == "wallpaper")'; }
if ! rig_wait '[ "$(wp_count)" = "['"'HEADLESS-1'"']" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(wp_count)" "['HEADLESS-1']" "one wallpaper surface on the only output"
fi
rig_assert_eq "$(shell_json '[x["visible"] for x in s["surfaces"] if x["kind"] == "wallpaper"]')" "[True]" "it is mapped"
rig_assert_eq "$(shell_json '[x["has_view"] for x in s["surfaces"] if x["kind"] == "wallpaper"]')" "[False]" "it has no web view"
rig_assert_eq "$(shell_json 'len(s["web_process_pids"])')" 0 "a wallpaper starts no web process"

# Sunrise at (720,520), within dE 3 of the picture.
if ! rig_wait 'rig_shot wp1 && near wp1 720 520 "$SUNRISE"' 15; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(patch_of wp1 720 520)" "$SUNRISE" "sunrise at (720,520)"
fi
# Spots on the hill, the tree and the sky too, so the whole picture is checked.
for pt in "300 700" "1180 400" "1300 850" "100 880" "200 120"; do
  # shellcheck disable=SC2086 # two numbers
  set -- $pt
  want="$(ref_pixel sunrise "$1" "$2")"
  near wp1 "$1" "$2" "$want" || rig_assert_eq "$(patch_of wp1 "$1" "$2")" "$want" "sunrise at ($1,$2)"
done

# Changing the setting changes the screen within 2 s.
gsettings set org.pikkoos.shell wallpaper night
if ! rig_wait 'rig_shot wp2 && near wp2 720 520 "$NIGHT"' 2; then
  rig_assert_eq "$(patch_of wp2 720 520)" "$NIGHT" "night at (720,520) within 2 s of gsettings set"
fi
{
  echo "debug build, rig (pixman, cairo), one screen"
  echo "host_no_wallpaper_kb=$BEFORE_KB"
  echo "host_one_wallpaper_kb=$(rig_mem "$SHELL_PID")"
} >"$RIG_OUT/wallpaper-mem.txt"

# A second screen gets its own surface.
rig_output_add HEADLESS-2
if ! rig_wait '[ "$(wp_count)" = "['"'HEADLESS-1', 'HEADLESS-2'"']" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(wp_count)" "['HEADLESS-1', 'HEADLESS-2']" "a wallpaper surface on each output"
fi
if ! rig_wait 'rig_shot_output wp3 HEADLESS-2 && near wp3 720 520 "$NIGHT"' 10; then
  rig_assert_eq "$(patch_of wp3 720 520)" "$NIGHT" "the new screen shows the default wallpaper"
fi
# ... and takes a choice of its own, without touching the first.
gsettings set org.pikkoos.shell wallpaper-per-output "{'HEADLESS-2': 'monsoon'}"
if ! rig_wait 'rig_shot_output wp4 HEADLESS-2 && near wp4 720 520 "$MONSOON"' 5; then
  rig_assert_eq "$(patch_of wp4 720 520)" "$MONSOON" "HEADLESS-2 shows its own wallpaper"
fi
rig_shot_output wp5 HEADLESS-1
near wp5 720 520 "$NIGHT" || rig_assert_eq "$(patch_of wp5 720 520)" "$NIGHT" "HEADLESS-1 keeps the default"

# Unplugging a screen takes its wallpaper surface with it.
rig_output_remove HEADLESS-2
if ! rig_wait '[ "$(wp_count)" = "['"'HEADLESS-1'"']" ]' 10; then
  rig_assert_eq "$(wp_count)" "['HEADLESS-1']" "the unplugged screen's wallpaper is gone"
fi

# Glass slices, served as pikko://shell/glass/<output>/<menubar|dock>.png
# and fetched here through the same lookup (the test hook).
glass_png() { # KEY OUT
  python3 - "$SHELL_BUS_NAME" "$1" "$2" <<'PY'
import sys

import dbus

name, key, out = sys.argv[1:4]
iface = dbus.Interface(dbus.SessionBus().get_object(name, "/org/pikkoos/ShellTest1"), "org.pikkoos.ShellTest1")
data = bytes(iface.GlassSlice(key))
open(out, "wb").write(data)
PY
}
png_info() { # FILE -> WxH
  python3 -c 'import sys; from PIL import Image; im = Image.open(sys.argv[1]); print(f"{im.format} {im.size[0]}x{im.size[1]}")' "$1"
}
glass_png glass/HEADLESS-1/menubar.png "$RIG_OUT/glass-menubar.png"
rig_assert_eq "$(png_info "$RIG_OUT/glass-menubar.png")" "PNG 180x4" "the menu bar slice is 180x4 for 1440x32"
glass_png glass/HEADLESS-1/dock.png "$RIG_OUT/glass-dock.png"
rig_assert_eq "$(png_info "$RIG_OUT/glass-dock.png")" "PNG 180x12" "the dock slice is 180x12 for a 96 px dock"
# It is the night wallpaper, blurred: the slice's top-left is near the sky there.
GLASS_TOP="$(python3 -c 'import sys; from PIL import Image; r, g, b = Image.open(sys.argv[1]).convert("RGB").getpixel((90, 1)); print(f"#{r:02X}{g:02X}{b:02X}")' "$RIG_OUT/glass-menubar.png")"
python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) <= 6 else 1)' "$(delta_e "$GLASS_TOP" "$(ref_pixel night 720 16)")" ||
  rig_assert_eq "$GLASS_TOP" "close to $(ref_pixel night 720 16)" "the menu bar slice shows the night sky behind the bar"
# Not a slice for a screen that is not there, nor a name that is not one.
if glass_png glass/HEADLESS-9/menubar.png "$RIG_OUT/glass-none.png" 2>/dev/null; then
  rig_assert_eq "served" "refused" "a slice for an unknown output"
fi
if glass_png glass/HEADLESS-1/title.png "$RIG_OUT/glass-none.png" 2>/dev/null; then
  rig_assert_eq "served" "refused" "a slice for an unknown region"
fi
