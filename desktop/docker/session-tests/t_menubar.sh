#!/usr/bin/env bash
# Session test: the menu bar. One per output (top layer, 32 px reserved),
# with the battery from UPower (a dbusmock DisplayDevice at 82%), Wi-Fi from
# NetworkManager (dbusmock, one access point "Home"), the front app's name
# (testapp.py, which has no .desktop entry, shows as "TestApp"), and the
# indicator at "Assistant off" until agentd answers. Read through the
# AT-SPI tree, as a screen reader would. A stand-in agentd (Status and
# CloudUse lines on the real socket) then drives the indicator: its reports
# alone set it, "Using the cloud" ends 3 s after the cloud does, and it goes
# back to "Assistant off" when agentd goes. Log out asks the test app to
# close, then goes to logind's TerminateSession for this session only.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# A cable reads "Connected by cable", any other connection "Connected", and
# only no connection "Wi-Fi: not connected"; after
# a wallpaper change the bar's glass is cut again from the new picture.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
trap rig_down EXIT

TESTAPP="$PWD/desktop/docker/rig/testapp.py"

# Pikko's schema (the wallpaper choice), shared by the shell and the
# gsettings tool through one keyfile store (the rig has no dconf).
SCHEMA_DIR="$(mktemp -d /tmp/pikko-schemas.XXXXXX)"
glib-compile-schemas --strict --targetdir="$SCHEMA_DIR" "$PWD/desktop/session/data/schemas"
export GSETTINGS_SCHEMA_DIR="$SCHEMA_DIR"
export GSETTINGS_BACKEND=keyfile

shell_build
rig_up
export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"

# System services, mocked on the rig's private system bus.
rig_mock_start upower networkmanager
rig_mock_start_file "$PWD/desktop/docker/rig/logind_mock.py" org.freedesktop.login1
python3 - <<'PY'
import dbus

bus = dbus.SystemBus()
mock = "org.freedesktop.DBus.Mock"
up = dbus.Interface(bus.get_object("org.freedesktop.UPower", "/org/freedesktop/UPower"), mock)
# Type 2 (battery), State 2 (discharging), 82 %, present.
up.SetupDisplayDevice(
    dbus.UInt32(2), dbus.UInt32(2), dbus.Double(82.0), dbus.Double(41.0), dbus.Double(50.0),
    dbus.Double(5.0), dbus.Int64(3600), dbus.Int64(0), True, "battery-good-symbolic", dbus.UInt32(1),
)
nm = dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager"), mock)
dev = nm.AddWiFiDevice("mock_wifi0", "wlan0", 100)
ap = nm.AddAccessPoint(dev, "Mock_AP", "Home", "00:11:22:33:44:55", 2, 2412, 54000, dbus.Byte(74), 0)
con = nm.AddWiFiConnection(dev, "Mock_Con", "Home", "wpa-psk")
active = nm.AddActiveConnection([dev], con, ap, "Mock_Active", dbus.UInt32(2))
# The template has no PrimaryConnection (real NetworkManager always does).
nm.AddProperty("org.freedesktop.NetworkManager", "PrimaryConnection", dbus.ObjectPath(active))
PY

PIKKO_TEST_NO_MENUBAR=0 PIKKO_TEST_NO_WALLPAPER=0 shell_start

menubars() { shell_json 'sorted(x["output"] for x in s["surfaces"] if x["kind"] == "menu_bar" and x["visible"])'; }
if ! rig_wait '[ "$(menubars)" = "['"'"'HEADLESS-1'"'"']" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(menubars)" "['HEADLESS-1']" "one visible menu bar on the only output"
fi

# Names in the shell's own part of the AT-SPI tree (the test app has its own).
shell_names() {
  rig_atspi_dump | python3 -c '
import json, sys

def walk(n, inside):
    inside = inside or (n["role"] == "application" and "pikko" in n["name"].lower())
    if inside and n["name"]:
        yield n["role"] + ":" + n["name"]
    for c in n.get("children", []):
        yield from walk(c, inside)

print("\n".join(walk(json.load(sys.stdin), False)))'
}

if ! rig_wait 'shell_names | grep -q "82%"' 30; then
  shell_names >&2 || true
  rig_assert_eq "$(shell_names | grep -c '82%' || true)" 1 "the menu bar reads the battery at 82%"
fi
rig_assert_eq "$(shell_names | grep -c '^image:Battery 82%$' || true)" 1 "the battery is named Battery 82%"
rig_assert_eq "$(shell_names | grep -c '^button:Wi-Fi: Home' || true)" 1 "Wi-Fi shows the access point Home"
rig_assert_eq "$(shell_names | grep -c 'Assistant off' || true)" 1 "no agentd: the indicator says Assistant off"
rig_assert_eq "$(shell_json 's["indicator"]')" "Assistant off" "and the shell's state agrees"
rig_assert_eq "$(shell_names | grep -c '^heading:Desktop$' || true)" 1 "no app in front: Desktop"

rig_shot bare
rig_log "menu bar screenshot: $RIG_OUT/bare.png"

# The front app follows focus.
rig_spawn python3 "$TESTAPP" "A window" >"$RIG_OUT/testapp.log" 2>&1
if ! rig_wait 'shell_names | grep -qx "heading:TestApp"' 30; then
  shell_names >&2 || true
  rig_assert_eq "$(shell_names | grep -c '^heading:TestApp$' || true)" 1 "the front app is TestApp once it has focus"
fi

# The bar reserves 32 px: a maximised window starts at row 32, not above.
APP_ID="$(shell_json '[t["id"] for t in s["toplevels"]][0]')"
shell_test Window Maximise "$APP_ID"
rig_wait '[ "$(shell_json "[t[\"maximised\"] for t in s[\"toplevels\"]]")" = "[True]" ]' 10 ||
  rig_assert_eq "not maximised" "maximised" "Maximise the test app"
sleep 1
rig_shot maximised
# The first row, down the middle, that differs from the bare desktop
# (bar + wallpaper, shot before any window) is the window's top edge.
top="$(python3 - "$RIG_OUT/bare.png" "$RIG_OUT/maximised.png" <<'PY2'
import sys
from PIL import Image
bare = Image.open(sys.argv[1]).convert("RGB")
full = Image.open(sys.argv[2]).convert("RGB")
for y in range(0, 300):
    a, b = bare.getpixel((720, y)), full.getpixel((720, y))
    if sum(abs(p - q) for p, q in zip(a, b)) > 60:
        print(y)
        break
else:
    print(-1)
PY2
)"
rig_assert_eq "$top" 32 "a maximised window starts right below the 32 px bar"

# A second screen gets its own menu bar; unplugging it takes it away.
rig_output_add HEADLESS-2
if ! rig_wait '[ "$(menubars)" = "['"'"'HEADLESS-1'"'"', '"'"'HEADLESS-2'"'"']" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(menubars)" "['HEADLESS-1', 'HEADLESS-2']" "one menu bar per output"
fi
rig_output_remove HEADLESS-2
rig_wait '[ "$(menubars)" = "['"'"'HEADLESS-1'"'"']" ]' 30 ||
  rig_assert_eq "$(menubars)" "['HEADLESS-1']" "the unplugged screen's menu bar is gone"
rig_assert_eq "$(shell_json 'len([x for x in s["surfaces"] if x["kind"] == "menu_bar"])')" 1 "no menu bar is left behind"

# Ask to change: the host only opens the ask bar; nothing reaches agentd.
reply="$(shell_call_as menu_bar '{"id":1,"body":{"call":"shell_open","args":{"target":"ask_bar"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["id"]')" 1 "shell_open from the menu bar is answered"
# About: the preview's name and the version.
reply="$(shell_call_as menu_bar '{"id":2,"body":{"call":"shell_open","args":{"target":"about"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["ok"]["name"]')" "Plutos OS preview on Ubuntu 26.04 LTS" "About names the preview"
rig_assert_eq "$(json_get "$reply" 'bool(j["ok"]["version"])')" True "About has a version"
# The menu bar may not ask the assistant.
reply="$(shell_call_as menu_bar '{"id":3,"body":{"call":"agent_ask","args":{"text":"hi"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "not allowed: agent" "the menu bar cannot reach agentd"

# Log out: it asks first ("Log out now?"); nothing happens until the
# answer. Then the shell's flow (the test app is asked to close, and does),
# then logind's TerminateSession for this session (XDG_SESSION_ID=3).
reply="$(shell_call_as menu_bar '{"id":4,"body":{"call":"power_request","args":{"action":"log_out"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "log_out is accepted"
power_dialogs() { shell_json '[x["kind"] for x in s["surfaces"] if x["visible"]].count("power_dialog")'; }
rig_wait '[ "$(power_dialogs)" = 1 ]' 15 ||
  rig_assert_eq "none" "power_dialog" "Log out asks first"
sleep 2
rig_assert_eq "$(grep -c 'CALL TerminateSession' "$RIG_OUT/mock-logind.calls" || true)" 0 "nothing before the answer"
reply="$(shell_call_as dialog '{"id":7,"body":{"call":"power_confirm"}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the question answered"
rig_wait 'grep -q "CALL TerminateSession" "$RIG_OUT/mock-logind.calls"' 10 || true
rig_assert_eq "$(grep -c 'CALL TerminateSession' "$RIG_OUT/mock-logind.calls" || true)" 1 "one TerminateSession"
rig_assert_eq "$(grep -c 'CALL TerminateSession /org/freedesktop/login1 3$' "$RIG_OUT/mock-logind.calls" || true)" 1 "for this session (3)"
# Sleep (the menu's Sleep, as the command bar's) is logind's Suspend, once,
# non-interactive; it powers nothing off.
reply="$(shell_call_as menu_bar '{"id":5,"body":{"call":"power_request","args":{"action":"sleep"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "sleep is accepted from the menu bar"
rig_wait 'grep -q "CALL Suspend" "$RIG_OUT/mock-logind.calls"' 10 || true
rig_assert_eq "$(grep -c 'CALL Suspend' "$RIG_OUT/mock-logind.calls" || true)" 1 "one Suspend reached logind"
rig_assert_eq "$(grep -c -E 'PowerOff|Reboot' "$RIG_OUT/mock-logind.calls" || true)" 0 "nothing powered off"
# The shut-down dialog's answers come only from that dialog.
reply="$(shell_call_as menu_bar '{"id":6,"body":{"call":"power_confirm"}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "That's answered in the shut-down dialog." "the menu bar can't confirm a shut down"
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"

# The indicator follows agentd's reports only. A stand-in agentd on the
# session's socket: Subscribe gets a Status (cloud configured, not device
# only) and then CloudUse events on SIGUSR1 (active) and SIGUSR2 (ended).
FAKE="$RIG_RUNTIME/fake_agentd.py"
cat >"$FAKE" <<'PY2'
import json, os, signal, socket, sys, threading

path = sys.argv[1]
os.makedirs(os.path.dirname(path), exist_ok=True)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(path)
srv.listen()
STATUS = {"type": "status", "data": {"protocol": 2, "version": "0.4.0-fake", "device_only": False,
          "cloud_configured": True, "safe_mode": None, "locked": False}}
subs, lock = [], threading.Lock()

def line(f, msg):
    f.write((json.dumps(msg) + "\n").encode())
    f.flush()

def cloud(active):
    with lock:
        for f in list(subs):
            try:
                line(f, {"type": "cloud_use", "data": {"active": active}})
            except OSError:
                subs.remove(f)

signal.signal(signal.SIGUSR1, lambda *_: threading.Thread(target=cloud, args=(True,)).start())
signal.signal(signal.SIGUSR2, lambda *_: threading.Thread(target=cloud, args=(False,)).start())

def serve(c):
    f = c.makefile("rwb")
    req = json.loads(f.readline() or "{}")
    line(f, STATUS)
    if req.get("type") == "subscribe":
        with lock:
            subs.append(f)
    else:
        c.close()

while True:
    c, _ = srv.accept()
    threading.Thread(target=serve, args=(c,), daemon=True).start()
PY2
rig_spawn python3 "$FAKE" "$XDG_RUNTIME_DIR/pikko/agentd.sock" >"$RIG_OUT/fake-agentd.log" 2>&1
AGENTD="$RIG_LAST_PID"
indicator() { shell_json 's["indicator"]'; }
rig_wait '[ "$(indicator)" = "AI: device + cloud" ]' 15 ||
  rig_assert_eq "$(indicator)" "AI: device + cloud" "agentd up, cloud configured"
rig_wait 'shell_names | grep -q "AI: device + cloud"' 10 ||
  rig_assert_eq "$(shell_names | grep -c 'AI: device + cloud' || true)" 1 "the menu bar shows it"
kill -USR1 "$AGENTD"
rig_wait '[ "$(indicator)" = "Using the cloud" ]' 5 ||
  rig_assert_eq "$(indicator)" "Using the cloud" "agentd reports the cloud in use"
rig_wait 'shell_names | grep -q "Using the cloud"' 10 ||
  rig_assert_eq "$(shell_names | grep -c 'Using the cloud' || true)" 1 "the menu bar shows the cloud"
kill -USR2 "$AGENTD"
sleep 1.5
rig_assert_eq "$(indicator)" "Using the cloud" "held after the cloud ends"
rig_wait '[ "$(indicator)" = "AI: device + cloud" ]' 5 ||
  rig_assert_eq "$(indicator)" "AI: device + cloud" "and back about 3 s later"
# agentd goes away mid-cloud: hollow, never stuck on coral.
kill -USR1 "$AGENTD"
rig_wait '[ "$(indicator)" = "Using the cloud" ]' 5 || true
kill "$AGENTD"
rig_wait '[ "$(indicator)" = "Assistant off" ]' 3 ||
  rig_assert_eq "$(indicator)" "Assistant off" "agentd gone: Assistant off within 3 s"
rig_wait 'shell_names | grep -q "Assistant off"' 10 ||
  rig_assert_eq "$(shell_names | grep -c 'Assistant off' || true)" 1 "the menu bar shows it"

# A cable: NetworkManager's primary connection becomes an ethernet one.
python3 - <<'PY'
import uuid

import dbus

bus = dbus.SystemBus()
NM_PATH = "/org/freedesktop/NetworkManager"
nm = dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", NM_PATH), "org.freedesktop.DBus.Mock")
dev = nm.AddEthernetDevice("mock_eth0", "eth0", 100)
settings = dbus.Interface(
    bus.get_object("org.freedesktop.NetworkManager", NM_PATH + "/Settings"),
    "org.freedesktop.NetworkManager.Settings",
)
con = settings.AddConnection(dbus.Dictionary({
    "connection": dbus.Dictionary(
        {"id": "Wired", "type": "802-3-ethernet", "uuid": str(uuid.uuid4())}, signature="sv"),
}, signature="sa{sv}"))
active = nm.AddActiveConnection([dev], con, "/", "Mock_Wired", dbus.UInt32(2))
nm.SetProperty(NM_PATH, "org.freedesktop.NetworkManager", "PrimaryConnection", dbus.ObjectPath(active))
PY
if ! rig_wait 'shell_names | grep -qx "button:Connected by cable"' 10; then
  shell_names >&2 || true
  rig_assert_eq "$(shell_names | grep -c '^button:Connected by cable$' || true)" 1 "a cable reads Connected by cable"
fi
rig_assert_eq "$(shell_names | grep -c 'Wi-Fi' || true)" 0 "and not as Wi-Fi"
# Anything else in use is still a connection: Bluetooth tethering, and
# Wi-Fi whose access point isn't known.
connect_as() { # NAME TYPE [DEVICE]: a connection of TYPE becomes the primary one
  python3 - "$@" <<'PY'
import sys
import uuid

import dbus

name, kind = sys.argv[1], sys.argv[2]
devices = sys.argv[3:]
bus = dbus.SystemBus()
NM_PATH = "/org/freedesktop/NetworkManager"
nm = dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", NM_PATH), "org.freedesktop.DBus.Mock")
settings = dbus.Interface(
    bus.get_object("org.freedesktop.NetworkManager", NM_PATH + "/Settings"),
    "org.freedesktop.NetworkManager.Settings",
)
con = settings.AddConnection(dbus.Dictionary({
    "connection": dbus.Dictionary({"id": name, "type": kind, "uuid": str(uuid.uuid4())}, signature="sv"),
}, signature="sa{sv}"))
active = nm.AddActiveConnection(dbus.Array(devices, signature="s"), con, "/", name, dbus.UInt32(2))
nm.SetProperty(NM_PATH, "org.freedesktop.NetworkManager", "PrimaryConnection", dbus.ObjectPath(active))
PY
}
connect_as Mock_BT bluetooth
rig_wait 'shell_names | grep -qx "button:Connected"' 10 ||
  rig_assert_eq "$(shell_names | grep -c '^button:Connected$' || true)" 1 "Bluetooth reads Connected"
connect_as Mock_NoAP 802-11-wireless /org/freedesktop/NetworkManager/Devices/mock_wifi0
rig_wait 'shell_names | grep -qx "button:Connected"' 10 ||
  rig_assert_eq "$(shell_names | grep -c '^button:Connected$' || true)" 1 "Wi-Fi without a known access point reads Connected"
rig_assert_eq "$(shell_names | grep -c 'not connected' || true)" 0 "never not connected while connected"
# No connection at all: only then "not connected".
python3 - <<'PY'
import dbus

bus = dbus.SystemBus()
NM_PATH = "/org/freedesktop/NetworkManager"
nm = dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", NM_PATH), "org.freedesktop.DBus.Mock")
nm.SetProperty(NM_PATH, "org.freedesktop.NetworkManager", "PrimaryConnection", dbus.ObjectPath("/"))
PY
rig_wait 'shell_names | grep -qx "button:Wi-Fi: not connected"' 10 ||
  rig_assert_eq "$(shell_names | grep -c '^button:Wi-Fi: not connected$' || true)" 1 "offline reads Wi-Fi: not connected"

# Fresh glass. The bar's glass is an opaque, blurred cut of its screen's
# wallpaper under a fixed tint, so its colour follows the picture it was
# cut from. Expected: the slice's middle pixel (the shell's own GlassSlice)
# under rgba(14, 17, 22, 0.88) (the bar's dark tint).
glass_expect() {
  python3 - "$SHELL_BUS_NAME" <<'PY'
import io
import sys

import dbus
from PIL import Image

obj = dbus.SessionBus().get_object(sys.argv[1], "/org/pikkoos/ShellTest1")
png = bytes(dbus.Interface(obj, "org.pikkoos.ShellTest1").GlassSlice("glass/HEADLESS-1/menubar.png"))
im = Image.open(io.BytesIO(png)).convert("RGB")
px = im.getpixel((im.width // 2, im.height // 2))
a = 0.88
print("#%02X%02X%02X" % tuple(round(c * (1 - a) + t * a) for c, t in zip(px, (14, 17, 22))))
PY
}
near() { # A B [TOL]: within TOL (default 8) per channel
  python3 - "$1" "$2" "${3:-8}" <<'PY'
import sys
a, b = (bytes.fromhex(x.lstrip("#")) for x in sys.argv[1:3])
sys.exit(0 if max(abs(p - q) for p, q in zip(a, b)) <= int(sys.argv[3]) else 1)
PY
}
bar_pixel() { rig_shot glass && rig_pixel glass 720 12; }
before="$(bar_pixel)"
want="$(glass_expect)"
near "$before" "$want" || rig_assert_eq "$before" "about $want" "the bar shows the sunrise glass"
gsettings set org.pikkoos.shell wallpaper night
want="$(glass_expect)"
if ! rig_wait 'near "$(bar_pixel)" "$want"' 10; then
  rig_assert_eq "$(bar_pixel)" "about $want (was $before)" "the bar's glass follows the new wallpaper"
fi
# The day sky is bright and the night sky is not.
if near "$(bar_pixel)" "$before" 1; then
  rig_assert_eq "$(bar_pixel)" "not $before" "the glass pixel changed"
fi
rig_shot glass-night
rig_log "night glass screenshot: $RIG_OUT/glass-night.png"
