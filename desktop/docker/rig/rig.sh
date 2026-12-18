# shellcheck shell=bash
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# Headless test-rig helpers. Source inside the pikko-rig image:
#   . desktop/docker/rig/rig.sh
#   trap rig_down EXIT   # set before rig_up, so a failed rig_up is cleaned too
#   rig_up
# rig_down then rig_up again in one script starts from a clean state.
#
# rig_up [--outputs N] [--labwc-config DIR] [--trusted]
#                                              start dbus + labwc (1440x900 outputs).
#   RIG_LABWC=PATH starts that labwc binary. --trusted (or RIG_TRUSTED=1) needs
#   the pikko-labwc patch: labwc then serves the trusted socket at
#   $RIG_RUNTIME/pikko-wl/wayland-0, WAYLAND_DISPLAY is its absolute path and
#   $RIG_RUNTIME/pikko/trusted.env says so, as pikko-session-start does.
#   GSettings use the keyfile backend under $RIG_RUNTIME/config, with the
#   session schemas compiled into $RIG_RUNTIME/schemas.
# rig_real_display                             path of the real display socket, either layout
# rig_down                                     stop everything rig_* started
# rig_shot NAME                                grim to $RIG_OUT/NAME.png
# rig_shot_output NAME OUTPUT                  grim -o OUTPUT to $RIG_OUT/NAME.png
# rig_pixel NAME X Y                           print #RRGGBB of that pixel
# rig_type TEXT                                type TEXT (wtype)
# rig_key KEYSPEC                              e.g. super, Return, super+F11, ctrl+shift+t
# rig_wait CMD TIMEOUT_S                       poll CMD every 0.1 s until it succeeds
# rig_output_add [NAME] / rig_output_remove [NAME]
#                                              plug / unplug HEADLESS-1..4 (default HEADLESS-2)
# rig_require_hotplug_locked                   prints "SKIP: no way to plug an output while locked" and
#                                              exits 0 when RIG_HOTPLUG_LOCKED (rig.env) is none (R17)
# rig_window_to NAME                           move the focused window to HEADLESS-1..4
# rig_mem PID…                                 summed PSS in kB (vanished PIDs count 0)
# rig_atspi_dump                               AT-SPI tree as JSON on stdout
# rig_mock_start TEMPLATE…                     python3-dbusmock templates on a private system bus
# rig_mock_start_file PATH BUS_NAME            a python3-dbusmock template file on the private system bus;
#                                              calls go to $RIG_OUT/mock-<basename without _mock>.calls
# rig_mock_systemd                             session-bus systemd1 mock; calls go to $RIG_SYSTEMD_CALLS
# rig_mock_systemd_units                       (after rig_mock_systemd) StartTransientUnit: logged; a
#                                              .service unit's ExecStart then runs from the mock (never
#                                              the caller) with exactly the unit's Environment
# rig_assert_eq A B MSG                        exit 1 with MSG unless A = B
# rig_real_display                             absolute path of the real (trusted) compositor
#                                              socket in either layout: $RIG_REAL_DISPLAY when
#                                              set (trusted layout), else $RIG_RUNTIME/wayland-0
#
# Limits: outputs are plugged and unplugged by name, HEADLESS-1 to HEADLESS-4
# only (labwc-test/rc.xml has one binding pair per name); adding a name that
# exists fails. rig_up holds one virtual keyboard for 50 minutes; a longer run
# loses it.

RIG_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RIG_OUT="${RIG_OUT:-/tmp/rig-out}"
RIG_PIDS=()

rig_log() { echo "rig: $*" >&2; }

# Starts a background process whose PID rig_down kills; sets RIG_LAST_PID.
rig_spawn() {
  "$@" &
  RIG_LAST_PID=$!
  RIG_PIDS+=("$RIG_LAST_PID")
}

# Seconds since boot (/proc/uptime): a clock that never steps. The wall clock
# can: Docker Desktop's VM steps it forward by minutes when it catches up,
# which would end a wait at once.
rig_uptime() {
  local up
  read -r up _ </proc/uptime
  echo "${up%.*}"
}

rig_wait() {
  local cmd="$1" timeout_s="$2" deadline
  deadline=$(($(rig_uptime) + timeout_s))
  until eval "$cmd" >/dev/null 2>&1; do
    if [ "$(rig_uptime)" -ge "$deadline" ]; then
      return 1
    fi
    sleep 0.1
  done
}

rig_real_display() {
  if [ -n "${RIG_REAL_DISPLAY:-}" ]; then
    echo "$RIG_REAL_DISPLAY"
  else
    echo "$RIG_RUNTIME/wayland-0"
  fi
}

rig_assert_eq() {
  if [ "$1" != "$2" ]; then
    echo "RIG ASSERT FAILED: $3: got '$1', want '$2'" >&2
    exit 1
  fi
}

# Copies DIR (if any) and appends labwc-test/rc.xml to its rc.xml. Children of
# a test section whose tag the base already has (e.g. <keyboard>) are merged in.
rig_labwc_config() {
  local base="$1" out="$2"
  mkdir -p "$out"
  if [ -n "$base" ]; then
    cp -R "$base/." "$out/"
  fi
  python3 - "$out/rc.xml" "$RIG_DIR/labwc-test/rc.xml" <<'PY'
import os
import sys
import xml.etree.ElementTree as ET

out_path, extra_path = sys.argv[1], sys.argv[2]
local = lambda tag: tag.rsplit("}", 1)[-1]
if os.path.exists(out_path):
    tree = ET.parse(out_path)
else:
    tree = ET.ElementTree(ET.Element("labwc_config"))
root = tree.getroot()
for section in ET.parse(extra_path).getroot():
    same = [c for c in root if local(c.tag) == local(section.tag)]
    if same:
        same[0].extend(list(section))
    else:
        root.append(section)
tree.write(out_path, encoding="utf-8", xml_declaration=True)
PY
}

rig_output_names() {
  wlr-randr | grep -o '^[^ ]*'
}

rig_up() {
  local outputs=1 config="" trusted="${RIG_TRUSTED:-}" labwc="${RIG_LABWC:-labwc}"
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --outputs) outputs="$2"; shift 2 ;;
      --labwc-config) config="$2"; shift 2 ;;
      --trusted) trusted=1; shift ;;
      *) rig_log "rig_up: unknown option $1"; return 2 ;;
    esac
  done

  set -a
  # shellcheck source=/dev/null # plain VAR=value lines
  . "$RIG_DIR/rig.env"
  set +a
  export WLR_HEADLESS_OUTPUTS="$outputs"
  export GDK_BACKEND=wayland
  unset DISPLAY WAYLAND_DISPLAY

  mkdir -p "$RIG_OUT"
  RIG_RUNTIME="$(mktemp -d /tmp/rig-runtime.XXXXXX)"
  chmod 700 "$RIG_RUNTIME"
  export XDG_RUNTIME_DIR="$RIG_RUNTIME"
  # The logind mock gives the rig's session this id; state files start empty.
  export XDG_SESSION_ID=3
  export XDG_STATE_HOME="$RIG_RUNTIME/state"
  mkdir -p "$XDG_STATE_HOME"
  # The rig has no systemd: a test app writes the unit it would run in
  # here, by its pid, and the test-hook helper reads it in place of
  # /proc/<pid>/cgroup. A window whose process has no unit is unproven
  # (Task 41 ruling): never read, never acted on.
  export PIKKO_TEST_CGROUP_DIR="$RIG_RUNTIME/cgroups"
  mkdir -p "$PIKKO_TEST_CGROUP_DIR"

  # Private session bus. AT-SPI's bus launcher is D-Bus activated from it.
  export DBUS_SESSION_BUS_ADDRESS="unix:path=$RIG_RUNTIME/bus"
  rig_spawn dbus-daemon --session --nofork --nopidfile --address="$DBUS_SESSION_BUS_ADDRESS"
  rig_wait '[ -S "$RIG_RUNTIME/bus" ]' 10 || { rig_log "session bus did not start"; return 1; }

  rig_labwc_config "$config" "$RIG_RUNTIME/labwc"
  # One settings store for every child (agentd, the CLI, the shell, gsettings).
  export GSETTINGS_BACKEND=keyfile
  export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
  mkdir -p "$XDG_CONFIG_HOME"
  # The apps' rights (Task 24, F21): the practice app is granted see, see
  # text and act, so no session asks about it. A test that wants the
  # first-use question uses another app id, or writes its own file.
  mkdir -p "$XDG_CONFIG_HOME/pikko"
  cp "$RIG_DIR/pap-rights.toml" "$XDG_CONFIG_HOME/pikko/pap-rights.toml"
  local schemas="$RIG_DIR/../../session/data/schemas"
  if [ -d "$schemas" ]; then
    mkdir -p "$RIG_RUNTIME/schemas"
    cp "$schemas"/*.gschema.xml "$RIG_RUNTIME/schemas/"
    glib-compile-schemas "$RIG_RUNTIME/schemas"
    export GSETTINGS_SCHEMA_DIR="$RIG_RUNTIME/schemas"
  fi

  # `display` is what WAYLAND_DISPLAY gets; `sock` is the socket file to wait for.
  local display="wayland-0" sock="$RIG_RUNTIME/wayland-0"
  if [ -n "$trusted" ]; then
    display="$RIG_RUNTIME/pikko-wl/wayland-0"
    sock="$display"
    mkdir -p "$RIG_RUNTIME/pikko-wl" "$RIG_RUNTIME/pikko"
    chmod 700 "$RIG_RUNTIME/pikko-wl"
  fi
  # PIKKO_WL_DIR only in the trusted layout: with it set, the patched labwc
  # leaves the stock wayland-0 in XDG_RUNTIME_DIR.
  local wl_env=()
  if [ -n "$trusted" ]; then
    wl_env=("PIKKO_WL_DIR=$RIG_RUNTIME/pikko-wl")
  fi
  rig_spawn env ${wl_env[@]+"${wl_env[@]}"} "$labwc" -C "$RIG_RUNTIME/labwc" >"$RIG_OUT/labwc.log" 2>&1
  # shellcheck disable=SC2034 # for tests (rig_mem "$RIG_LABWC_PID")
  RIG_LABWC_PID="$RIG_LAST_PID"
  if ! rig_wait "[ -S '$sock' ] && WAYLAND_DISPLAY='$display' wlr-randr" 15; then
    if [ -n "$trusted" ]; then
      rig_log "labwc did not create the trusted socket; is RIG_LABWC the pikko-labwc build?"
    else
      rig_log "labwc did not start:"
    fi
    cat "$RIG_OUT/labwc.log" >&2
    return 1
  fi
  export WAYLAND_DISPLAY="$display"
  if [ -n "$trusted" ]; then
    export RIG_REAL_DISPLAY="$display"
    echo "WAYLAND_DISPLAY=$display" >"$RIG_RUNTIME/pikko/trusted.env"
  fi

  # Hold one virtual keyboard for the whole run (50 min), so the seat always
  # has a keyboard. Otherwise clients bind wl_keyboard only when the first
  # rig_type connects, and its first key is lost.
  rig_spawn wtype -s 3000000
  sleep 0.2

  rig_output_place
}

# Every output 1440x900, left to right in name order (HEADLESS-1 at 0,0).
# A change made meanwhile by someone else (the shell applying a remembered
# layout) cancels wlr-randr's; it is tried again.
rig_output_place() {
  local name x=0 try
  for name in $(rig_output_names | sort -V); do
    for try in 1 2 3 4 5; do
      wlr-randr --output "$name" --custom-mode 1440x900 --pos "$x,0" && break
      [ "$try" = 5 ] && return 1
      sleep 0.2
    done
    x=$((x + 1440))
  done
}

rig_down() {
  local i
  for ((i = ${#RIG_PIDS[@]} - 1; i >= 0; i--)); do
    kill "${RIG_PIDS[i]}" 2>/dev/null || true
  done
  # A process that ignores SIGTERM (a compositor stuck in teardown) must not
  # hang the whole test on `wait`: give each 10 s, then SIGKILL it and say so.
  local n
  for i in "${RIG_PIDS[@]}"; do
    for ((n = 0; n < 100; n++)); do
      kill -0 "$i" 2>/dev/null || break
      sleep 0.1
    done
    if kill -0 "$i" 2>/dev/null; then
      echo "rig_down: pid $i ($(tr '\0' ' ' </proc/"$i"/cmdline 2>/dev/null | cut -c1-80)) ignored SIGTERM for 10 s; SIGKILL" >&2
      kill -9 "$i" 2>/dev/null || true
    fi
    wait "$i" 2>/dev/null || true
  done
  RIG_PIDS=()
  if [ -n "${RIG_RUNTIME:-}" ]; then
    rm -rf "$RIG_RUNTIME"
  fi
  # Forget everything rig_up and rig_mock_* set, so the next rig_up is clean.
  local var
  while IFS= read -r var; do
    unset "$var"
  done < <(sed -n 's/^\([A-Z_][A-Z0-9_]*\)=.*/\1/p' "$RIG_DIR/rig.env")
  unset RIG_REAL_DISPLAY GSETTINGS_BACKEND XDG_CONFIG_HOME GSETTINGS_SCHEMA_DIR \
    RIG_RUNTIME RIG_LAST_PID RIG_LABWC_PID RIG_SYSTEM_BUS RIG_SYSTEMD_CALLS \
    XDG_RUNTIME_DIR XDG_SESSION_ID XDG_STATE_HOME WAYLAND_DISPLAY GDK_BACKEND \
    DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS
}

rig_shot() {
  grim "$RIG_OUT/$1.png"
}

rig_shot_output() {
  grim -o "$2" "$RIG_OUT/$1.png"
}

rig_pixel() {
  python3 - "$RIG_OUT/$1.png" "$2" "$3" <<'PY'
import sys
from PIL import Image

r, g, b = Image.open(sys.argv[1]).convert("RGB").getpixel((int(sys.argv[2]), int(sys.argv[3])))
print(f"#{r:02X}{g:02X}{b:02X}")
PY
}

rig_type() {
  wtype -- "$1"
}

rig_key() {
  local parts part key i args=() mods=()
  IFS='+' read -r -a parts <<<"$1"
  key="${parts[${#parts[@]} - 1]}"
  for ((i = 0; i < ${#parts[@]} - 1; i++)); do
    part="${parts[i],,}"
    case "$part" in
      super | logo | win) mods+=(logo) ;;
      ctrl | control) mods+=(ctrl) ;;
      alt | shift | altgr) mods+=("$part") ;;
      *) rig_log "rig_key: unknown modifier $part"; return 2 ;;
    esac
  done
  if [ "${#parts[@]}" -eq 1 ]; then
    case "${key,,}" in # a lone modifier is pressed as its own key
      super | logo | win) key=Super_L ;;
      ctrl | control) key=Control_L ;;
      alt) key=Alt_L ;;
      shift) key=Shift_L ;;
    esac
  fi
  for part in "${mods[@]}"; do args+=(-M "$part"); done
  args+=(-k "$key")
  for ((i = ${#mods[@]} - 1; i >= 0; i--)); do args+=(-m "${mods[i]}"); done
  wtype "${args[@]}"
}

# HEADLESS-<n> -> n, for n in 1..4 (the names labwc-test/rc.xml binds).
rig_output_index() {
  case "$1" in
    HEADLESS-[1-4]) echo "${1#HEADLESS-}" ;;
    *) rig_log "rig: only HEADLESS-1..HEADLESS-4 can be plugged, not '$1'"; return 2 ;;
  esac
}

# Plugs in NAME (default HEADLESS-2) with W-A-F<n>, then lays every output
# out again (1440x900, left to right). Fails if NAME already exists.
rig_output_add() {
  local name="${1:-HEADLESS-2}" n
  n="$(rig_output_index "$name")" || return 2
  if rig_output_names | grep -qx "$name"; then
    rig_log "rig_output_add: $name is already plugged in"
    return 1
  fi
  rig_key "super+alt+F$n"
  rig_wait "rig_output_names | grep -qx $name" 10 || return 1
  rig_output_place
}

# Unplugs NAME (default HEADLESS-2) with W-A-S-F<n>. Any output can go,
# including HEADLESS-1. The others stay where labwc leaves them.
rig_output_remove() {
  local name="${1:-HEADLESS-2}" n
  n="$(rig_output_index "$name")" || return 2
  rig_key "super+alt+shift+F$n"
  rig_wait "! rig_output_names | grep -qx $name" 10
}

# Call it before a check that plugs or unplugs an output while the session is
# locked. It exits the calling script (status 0, so the runner reports SKIP),
# so put such checks last.
rig_require_hotplug_locked() {
  local route="${RIG_HOTPLUG_LOCKED:-}"
  if [ -z "$route" ]; then
    route="$(sed -n 's/^RIG_HOTPLUG_LOCKED=//p' "$RIG_DIR/rig.env")"
  fi
  if [ "${route:-none}" = none ]; then
    echo "SKIP: no way to plug an output while locked"
    exit 0
  fi
}

# Moves the focused window to NAME with W-C-F<n> (labwc's MoveToOutput).
rig_window_to() {
  local n
  n="$(rig_output_index "$1")" || return 2
  rig_key "super+ctrl+F$n"
}

rig_mem() {
  local pid total=0 kb
  for pid in "$@"; do
    kb="$(awk '/^Pss:/ {print $2}' "/proc/$pid/smaps_rollup" 2>/dev/null || true)"
    if [ -z "$kb" ]; then
      rig_log "rig_mem: process $pid is gone, counted as 0"
      kb=0
    fi
    total=$((total + kb))
  done
  echo "$total"
}

rig_atspi_dump() {
  python3 - <<'PY'
import json
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

MAX_DEPTH, MAX_NODES = 64, 20000
count = 0


def node(acc, depth):
    global count
    count += 1
    out = {"role": acc.get_role_name(), "name": acc.get_name() or ""}
    if depth < MAX_DEPTH and count < MAX_NODES:
        kids = []
        for i in range(acc.get_child_count()):
            child = acc.get_child_at_index(i)
            if child is not None:
                kids.append(node(child, depth + 1))
        out["children"] = kids
    return out


try:
    print(json.dumps(node(Atspi.get_desktop(0), 0)))
except Exception as e:  # the dump is a test probe: say why it failed
    print(f"rig_atspi_dump: {e}", file=sys.stderr)
    sys.exit(1)
PY
}

rig_bus_has() { # BUS NAME
  dbus-send "--$1" --print-reply --dest=org.freedesktop.DBus / \
    org.freedesktop.DBus.NameHasOwner "string:$2" 2>/dev/null | grep -q 'boolean true'
}

# Starts the private system bus once.
rig_system_bus_ensure() {
  if [ -z "${RIG_SYSTEM_BUS:-}" ]; then
    export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$RIG_RUNTIME/system_bus"
    rig_spawn dbus-daemon --config-file=/usr/share/dbus-1/session.conf --nofork --nopidfile \
      --address="$DBUS_SYSTEM_BUS_ADDRESS"
    rig_wait '[ -S "$RIG_RUNTIME/system_bus" ]' 10 || { rig_log "system bus did not start"; return 1; }
    RIG_SYSTEM_BUS=1
  fi
}

rig_mock_start() {
  local t name
  rig_system_bus_ensure || return 1
  for t in "$@"; do
    name="$(python3 -c 'import importlib, sys; print(importlib.import_module("dbusmock.templates." + sys.argv[1]).BUS_NAME)' "$t")"
    rig_spawn python3 -m dbusmock --system --template "$t" -l "$RIG_OUT/mock-$t.calls" >"$RIG_OUT/mock-$t.log" 2>&1
    rig_wait "rig_bus_has system $name" 10 || { rig_log "mock $t did not start"; cat "$RIG_OUT/mock-$t.log" >&2; return 1; }
  done
}

# rig_mock_start_file PATH BUS_NAME: like rig_mock_start for a template file
# (rig_mock_start takes only built-in template names). The call log is
# $RIG_OUT/mock-<file name without .py and _mock>.calls.
rig_mock_start_file() {
  local path="$1" bus_name="$2" name
  if [ ! -f "$path" ]; then
    rig_log "rig_mock_start_file: no such template $path"
    return 2
  fi
  name="$(basename "$path" .py)"
  name="${name%_mock}"
  rig_system_bus_ensure || return 1
  rig_spawn python3 -m dbusmock --system --template "$path" -l "$RIG_OUT/mock-$name.calls" >"$RIG_OUT/mock-$name.log" 2>&1
  rig_wait "rig_bus_has system $bus_name" 10 || { rig_log "mock $path did not start"; cat "$RIG_OUT/mock-$name.log" >&2; return 1; }
}

rig_mock_systemd() {
  export RIG_SYSTEMD_CALLS="$RIG_OUT/systemd.calls"
  rig_spawn python3 -m dbusmock --session -l "$RIG_SYSTEMD_CALLS" \
    org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager \
    >"$RIG_OUT/mock-systemd.log" 2>&1
  rig_wait 'rig_bus_has session org.freedesktop.systemd1' 10 || { rig_log "systemd mock did not start"; return 1; }
  gdbus call --session -d org.freedesktop.systemd1 -o /org/freedesktop/systemd1 \
    -m org.freedesktop.DBus.Mock.AddMethods org.freedesktop.systemd1.Manager \
    "[('StartUnit', 'ss', 'o', 'ret = \"/org/freedesktop/systemd1/job/1\"'), ('ResetFailedUnit', 's', '', '')]" >/dev/null
}

rig_mock_systemd_units() {
  python3 - <<'PY'
import dbus

code = """
import subprocess
props = dict(args[2])
if str(args[0]).endswith('.service'):
    path, argv, _ = props['ExecStart'][0]
    env = dict(str(e).split('=', 1) for e in props.get('Environment', []))
    subprocess.Popen([str(a) for a in argv], executable=str(path), env=env, start_new_session=True)
ret = '/org/freedesktop/systemd1/job/2'
"""
bus = dbus.SessionBus()
mock = dbus.Interface(bus.get_object("org.freedesktop.systemd1", "/org/freedesktop/systemd1"),
                      "org.freedesktop.DBus.Mock")
mock.AddMethod("org.freedesktop.systemd1.Manager", "StartTransientUnit", "ssa(sv)a(sa(sv))", "o", code)
PY
}
