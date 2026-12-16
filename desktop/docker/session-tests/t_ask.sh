#!/usr/bin/env bash
# Session test: the dock and the ask bar against the real agentd
# (`--fake-system`: pretend system tools, no model, no network).
# - A Super tap (labwc's shipped rc.xml runs `/usr/bin/pikko-shellctl
#   focus-ask-bar`; the rig's copy names the binary just built)
#   puts the keyboard in the ask bar; "free up space" + Enter shows the
#   approval card with agentd's "Free up …" label; Enter on that button
#   gives the Done card with Undo, and Undo gives "Put back".
# - agentd killed: the indicator says "Assistant off" within 2 s; an ask
#   then shows "Pikko's assistant isn't running" with Start it, which asks
#   systemd (a session-bus mock) to start pikko-agentd.service and nothing
#   else; agentd back: "AI on device" within 6 s and the card goes by itself.
# - Apps: only listed desktop ids start, each as a transient service of
#   its own (app-pikko-*.service: systemd starts it, so a process it forks
#   at once is never in the shell's cgroup; a fork stub checks that), with
#   the apps' socket; a running app shows in the dock. "Ask to change" from the
#   menu bar reaches the dock's ask bar.
# - Review focus 1: agentd dies with an ask in flight; the card and the
#   indicator say so and recover by themselves.
# - The keyboard the dock takes on a Super tap always comes back: a second
#   tap, Esc, or opening an app from the dock; with the page stuck, Esc
#   still frees the keyboard and the screen (a real click, through a
#   virtual pointer, reaches the window below). Only the dock answers
#   approvals, and only ones it was shown.
# - An approval asked for in the command bar's AI chat waits in the dock's
#   queue: it never replaces the dock's own card, and the dock's next
#   answer never replaces it (Task 22 review I1); it is answerable there.
# Read through the AT-SPI tree, as a screen reader would.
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
cargo build -q --manifest-path core/Cargo.toml -p agentd
AGENTD_BIN="$PWD/core/target/debug/agentd"
export PATH="$PWD/desktop/target/debug:$PATH"

# labwc runs `/usr/bin/pikko-shellctl focus-ask-bar` on a Super tap. The
# rig can't install there, so its copy of the shipped config names the
# binary just built; everything else is the shipped file.
LABWC_DIR="$(mktemp -d /tmp/pikko-labwc.XXXXXX)"
cp -R "$PWD/desktop/session/data/labwc/." "$LABWC_DIR/"
grep -q 'command="/usr/bin/pikko-shellctl focus-ask-bar"' "$LABWC_DIR/rc.xml" ||
  rig_assert_eq "missing" "/usr/bin/pikko-shellctl" "the shipped Super binding"
sed -i "s#command=\"/usr/bin/pikko-shellctl #command=\"$PWD/desktop/target/debug/pikko-shellctl #" "$LABWC_DIR/rc.xml"
rig_up --labwc-config "$LABWC_DIR"
export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
export XDG_DATA_HOME="$RIG_RUNTIME/data"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings" "$XDG_DATA_HOME/applications"

# One installed app, pinned: the test app, from its own .desktop entry.
cat >"$XDG_DATA_HOME/applications/org.pikkoos.TestApp.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Test App
Exec=python3 $PWD/desktop/docker/rig/testapp.py Launched
EOF
# An app that forks at once (Task 31): it starts a child before anything
# could put it in a scope, then becomes another program.
FORK_STUB="$RIG_RUNTIME/fork-stub"
printf '#!/bin/sh\nsleep 600.41 &\nexec sleep 600.42\n' >"$FORK_STUB"
chmod +x "$FORK_STUB"
cat >"$XDG_DATA_HOME/applications/org.pikkoos.ForkStub.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Fork Stub
Exec=$FORK_STUB
EOF
gsettings set org.pikkoos.shell pinned-apps "['firefox.desktop', 'org.pikkoos.TestApp.desktop']"
# This test is about the dock's buttons and cards: keep it always shown (it
# hides itself by default, and a hidden dock is out of the accessibility tree).
gsettings set org.pikkoos.appearance dock-autohide false

# systemd's user manager: StartUnit, StartTransientUnit (an app's own
# service runs from the mock, as systemd starts it) and the apps'
# environment (an apps' socket that isn't the shell's own).
rig_mock_systemd
ln -s "$(rig_real_display)" "$RIG_RUNTIME/wayland-1"
rig_mock_systemd_units
gdbus call --session -d org.freedesktop.systemd1 -o /org/freedesktop/systemd1 \
  -m org.freedesktop.DBus.Mock.AddProperty org.freedesktop.systemd1.Manager \
  Environment "<['HOME=$HOME', 'WAYLAND_DISPLAY=wayland-1']>" >/dev/null

start_agentd() {
  rig_spawn "$AGENTD_BIN" --fake-system >>"$RIG_OUT/agentd.log" 2>&1
  AGENTD="$RIG_LAST_PID"
}
start_agentd

PIKKO_TEST_NO_DOCK=0 shell_start

docks() { shell_json 'sorted(x["output"] for x in s["surfaces"] if x["kind"] == "dock" and x["visible"])'; }
if ! rig_wait '[ "$(docks)" = "['"'"'HEADLESS-1'"'"']" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(docks)" "['HEADLESS-1']" "one visible dock on the main output"
fi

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
has() { shell_names | grep -q -- "$1"; }
expect() { # PATTERN TIMEOUT WHAT
  if ! rig_wait "has $(printf %q "$1")" "$2"; then
    shell_names >&2 || true
    tail -20 "$RIG_OUT/shell.log" >&2 || true
    rig_assert_eq "missing" "$1" "$3"
  fi
}
indicator() { shell_json 's["indicator"]'; }

rig_wait '[ "$(indicator)" = "AI on device" ]' 20 ||
  rig_assert_eq "$(indicator)" "AI on device" "agentd (device only) is up"
# Pinned: the installed one only (Firefox isn't installed here).
expect '^button:Test App$' 20 "the pinned test app is in the dock"
rig_assert_eq "$(shell_names | grep -c '^button:Firefox' || true)" 0 "uninstalled pins are skipped"
rig_shot dock-idle
rig_log "dock screenshot: $RIG_OUT/dock-idle.png"

# A Super tap focuses the ask bar; typing goes there.
rig_key super
sleep 0.5
rig_type "free up space"
rig_key Return
expect '^push button:Free up\|^button:Free up' 20 "the approval card with agentd's Free up label"
expect 'Not now' 5 "and Not now"
rig_shot dock-approval
rig_log "approval screenshot: $RIG_OUT/dock-approval.png"

# The card's heading has the keyboard: Tab to the list (it scrolls from
# the keyboard), Tab to the approve button, Enter (once the new card's
# buttons take presses, a moment after it shows).
sleep 0.8
rig_key Tab
rig_key Tab
rig_key Return
expect '^button:Undo$\|^push button:Undo$' 30 "the Done card offers Undo"
rig_shot dock-done
rig_log "done screenshot: $RIG_OUT/dock-done.png"
sleep 0.8
rig_key Tab
rig_key Return
expect 'Put back' 30 "Undo puts it back"
rig_shot dock-put-back
# Esc closes the card and gives the keyboard back.
rig_key Escape

# agentd goes: hollow within 2 s.
kill "$AGENTD"
wait "$AGENTD" 2>/dev/null || true
rig_wait '[ "$(indicator)" = "Assistant off" ]' 2 ||
  rig_assert_eq "$(indicator)" "Assistant off" "agentd gone: Assistant off within 2 s"
# An ask now: the card says so and offers Start it.
reply="$(shell_call_as dock '{"id":1,"body":{"call":"agent_ask","args":{"text":"make the text bigger"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the ask is answered with a card"
expect "isn't running" 10 "the assistant-off card"
expect 'Start it' 5 "with Start it"
reply="$(shell_call_as dock '{"id":2,"body":{"call":"agent_start_assistant"}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "Start it is sent"
rig_assert_eq "$(grep -c 'StartUnit "pikko-agentd.service" "replace"' "$RIG_SYSTEMD_CALLS" || true)" 1 \
  "Start it starts pikko-agentd.service, once"
rig_assert_eq "$(grep -c 'StartUnit' "$RIG_SYSTEMD_CALLS" || true)" 1 "and no other unit"
# The mock starts nothing: agentd comes back as systemd would start it.
start_agentd
rig_wait '[ "$(indicator)" = "AI on device" ]' 6 ||
  rig_assert_eq "$(indicator)" "AI on device" "agentd back: AI on device within 6 s"
if ! rig_wait '! has "isn'"'"'t running"' 10; then
  rig_assert_eq "shown" "gone" "the assistant-off card goes by itself"
fi

# Apps: an id the host didn't list is refused; a listed one starts as its
# own service with the apps' socket and shows as running.
reply="$(shell_call_as dock '{"id":3,"body":{"call":"apps_launch","args":{"desktop_id":"evil.desktop"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "That app isn't installed." "an unlisted id is refused"
reply="$(shell_call_as dock '{"id":4,"body":{"call":"apps_launch","args":{"desktop_id":"../../../usr/share/applications/x.desktop"}}}')"
rig_assert_eq "$(json_get "$reply" 'bool(j["err"])')" True "a path is refused"
rig_assert_eq "$(grep -c 'StartTransientUnit' "$RIG_SYSTEMD_CALLS" || true)" 0 "nothing was started"
reply="$(shell_call_as dock '{"id":5,"body":{"call":"apps_launch","args":{"desktop_id":"org.pikkoos.TestApp.desktop"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the pinned app starts"
rig_wait 'grep -q "StartTransientUnit \"app-pikko-org.pikkoos.TestApp@[0-9a-f]\{8\}.service\" \"fail\"" "$RIG_SYSTEMD_CALLS"' 10 ||
  { cat "$RIG_SYSTEMD_CALLS" >&2; rig_assert_eq "no unit" "app-pikko-org.pikkoos.TestApp@*.service" "the app gets its own service"; }
expect '^button:Test App, open$' 20 "the dock shows it running"
# The dock gave the keyboard back, so the new window takes it.
activated() { shell_json '[t["activated"] for t in s["toplevels"]]'; }
rig_wait '[ "$(activated)" = "[True]" ]' 10 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "activated" "the launched app has the keyboard"

# An app that forks at once: systemd starts it in its own service, so
# neither it nor the child it forked first ever ran under the shell.
reply="$(shell_call_as dock '{"id":6,"body":{"call":"apps_launch","args":{"desktop_id":"org.pikkoos.ForkStub.desktop"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the fork stub starts"
rig_wait 'grep -q "StartTransientUnit \"app-pikko-org.pikkoos.ForkStub@[0-9a-f]\{8\}.service\" \"fail\"" "$RIG_SYSTEMD_CALLS"' 10 ||
  { cat "$RIG_SYSTEMD_CALLS" >&2; rig_assert_eq "no unit" "app-pikko-org.pikkoos.ForkStub@*.service" "the fork stub gets its own service"; }
rig_wait 'pgrep -fx "sleep 600.41" && pgrep -fx "sleep 600.42"' 10 ||
  rig_assert_eq "$(pgrep -fa 'sleep 600.4' || true)" "both sleeps" "the fork stub and its child run"
under_shell() { # PID: prints yes when pikko-shell is one of its ancestors
  local p="$1"
  while [ -n "$p" ] && [ "$p" -gt 1 ]; do
    [ "$p" = "$SHELL_PID" ] && { echo yes; return; }
    p="$(awk '{print $4}' "/proc/$p/stat" 2>/dev/null || true)"
  done
  echo no
}
for secs in 600.41 600.42; do
  pid="$(pgrep -fx "sleep $secs" | head -1)"
  rig_assert_eq "$(under_shell "$pid")" no "sleep $secs (the fork stub's) never ran under the shell"
  rig_assert_eq "$(tr '\0' '\n' <"/proc/$pid/environ" | grep '^WAYLAND_DISPLAY=')" "WAYLAND_DISPLAY=wayland-1" \
    "sleep $secs is on the apps' socket"
done
pkill -fx 'sleep 600.4[12]' || true

# The keyboard always comes back (review I5).
no_card() { # typing "free up space" + Enter must not reach the ask bar
  rig_type "free up space"
  rig_key Return
  sleep 2
  if has 'Not now'; then
    rig_assert_eq "asked" "not asked" "$1"
  fi
}
# A second Super tap gives it back.
rig_key super
sleep 0.5
rig_key super
sleep 0.5
no_card "Super, Super: the keyboard is back with the app"
# Super, then Esc (the host sees Esc itself, before the page).
rig_key super
sleep 0.5
rig_key Escape
sleep 0.5
no_card "Super, Esc: the keyboard is back with the app"
# Super, then opening an app from the dock with the keyboard: the app
# gets the keyboard, not the dock.
APP_ID="$(shell_json '[t["id"] for t in s["toplevels"]][0]')"
shell_test Window Minimise "$APP_ID"
rig_wait '[ "$(shell_json "[t[\"minimised\"] for t in s[\"toplevels\"]]")" = "[True]" ]' 10 ||
  rig_assert_eq "not minimised" "minimised" "minimise the test app"
rig_key super
sleep 0.5
rig_key Tab
rig_key Tab
rig_key Return
rig_wait '[ "$(activated)" = "[True]" ]' 10 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "activated" "Super, then the app's tile: the app has the keyboard"
no_card "after opening an app from the dock, typing goes to the app"

# Approvals are answered on the dock only, and only ones it was shown.
reply="$(shell_call_as dock '{"id":8,"body":{"call":"agent_approve","args":{"id":"6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "That question isn't on the dock." "an approval never shown is refused"
reply="$(shell_call_as command_bar '{"id":9,"body":{"call":"agent_approve","args":{"id":"6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "Approvals are answered on the dock." "only the dock answers approvals"
APP_PID="$(pgrep -f 'testapp.py Launched' | head -1)"
rig_assert_eq "$(tr '\0' '\n' <"/proc/$APP_PID/environ" | grep '^WAYLAND_DISPLAY=')" \
  "WAYLAND_DISPLAY=wayland-1" "the app has the apps' socket, not the shell's"

# "Ask to change" from the menu bar names the app in front in the dock's
# ask bar (the name stays in the shell).
reply="$(shell_call_as menu_bar '{"id":6,"body":{"call":"shell_open","args":{"target":"ask_bar"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "Ask to change is answered"
rig_assert_eq "$(shell_json 's["ask_placeholder"]')" "Ask to change Test App" "the dock's ask bar names the app"

# pikko-shellctl: one verb per Shell1 method, nothing free-form. "Ask to
# change" gave the dock the keyboard, so a tap now gives it back; the next
# tap focuses the ask bar with the usual words.
pikko-shellctl focus-ask-bar
rig_assert_eq "$(shell_json 's["ask_placeholder"]')" "Ask to change Test App" "a tap while held gives the keyboard back"
pikko-shellctl focus-ask-bar
rig_assert_eq "$(shell_json 's["ask_placeholder"]')" "Ask your computer anything" "the next tap resets the placeholder"
pikko-shellctl focus-ask-bar
set +e
pikko-shellctl rm-rf >/dev/null 2>&1
rc=$?
set -e
rig_assert_eq "$rc" 2 "an unknown verb is refused with exit 2"
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"

# Review focus 1: agentd goes away while an ask is in flight (an update
# making it exit, a crash). A stand-in agentd takes the ask, says it is
# working and never answers; then it dies. The card says the assistant
# isn't running, the indicator goes hollow (never stuck), and all is well
# again by itself once agentd is back.
kill "$AGENTD"
wait "$AGENTD" 2>/dev/null || true
rig_wait '[ "$(indicator)" = "Assistant off" ]' 5 || true
STANDIN="$RIG_RUNTIME/standin_agentd.py"
cat >"$STANDIN" <<'PY'
import json, os, socket, sys, threading

path = sys.argv[1]
try:
    os.unlink(path)
except FileNotFoundError:
    pass
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(path)
srv.listen()
STATUS = {"type": "status", "data": {"protocol": 2, "version": "0.4.0-standin", "device_only": True,
          "cloud_configured": False, "safe_mode": None, "locked": False}}

def serve(c):
    f = c.makefile("rwb")
    for raw in f:
        req = json.loads(raw)
        if req.get("type") in ("subscribe", "status"):
            f.write((json.dumps(STATUS) + "\n").encode()); f.flush()
        elif req.get("type") == "ask":
            f.write(b'{"type":"working","data":{}}\n'); f.flush()
            open(sys.argv[2], "w").close()  # the ask is in flight

while True:
    c, _ = srv.accept()
    threading.Thread(target=serve, args=(c,), daemon=True).start()
PY
rm -f "$RIG_RUNTIME/asked"
rig_spawn python3 "$STANDIN" "$XDG_RUNTIME_DIR/pikko/agentd.sock" "$RIG_RUNTIME/asked" >"$RIG_OUT/standin.log" 2>&1
STANDIN_PID="$RIG_LAST_PID"
rig_wait '[ "$(indicator)" = "AI on device" ]' 10 ||
  rig_assert_eq "$(indicator)" "AI on device" "the stand-in agentd is up"
shell_test CallAs dock '{"id":7,"body":{"call":"agent_ask","args":{"text":"make the text bigger"}}}' >/dev/null &
ASK_PID=$!
rig_wait '[ -e "$RIG_RUNTIME/asked" ]' 10 || rig_assert_eq "no" "yes" "the ask reached the stand-in"
expect 'Thinking' 5 "the Working card while agentd thinks"
kill "$STANDIN_PID"
wait "$STANDIN_PID" 2>/dev/null || true
wait "$ASK_PID" || true
expect "isn't running" 5 "agentd gone mid-ask: the card says so"
expect 'Start it' 5 "with Start it"
rig_wait '[ "$(indicator)" = "Assistant off" ]' 3 ||
  rig_assert_eq "$(indicator)" "Assistant off" "hollow, never stuck on Thinking or coral"
start_agentd
rig_wait '[ "$(indicator)" = "AI on device" ]' 8 ||
  rig_assert_eq "$(indicator)" "AI on device" "back by itself"
if ! rig_wait '! has "isn'"'"'t running"' 10; then
  rig_assert_eq "shown" "gone" "the card goes by itself"
fi
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"

# The keyboard (and the screen) come back even when the dock's page is
# stuck. Two windows: "Below" maximised, "Front" on top of it. The dock
# takes the keyboard (its page grows over the whole screen to catch the
# click that gives it back), then its page stops answering, then Esc: the
# host itself gives back the keyboard and the screen, so a click on
# "Below" reaches it and raises it over "Front".
cargo build -q --manifest-path desktop/Cargo.toml -p rig-probe --bin rig-click
CLICK="$PWD/desktop/target/debug/rig-click"
pkill -f 'testapp.py Launched' || true
rig_wait '[ "$(shell_json "len(s[\"toplevels\"])")" = 0 ]' 10 || true
rig_spawn python3 "$PWD/desktop/docker/rig/testapp.py" Below >"$RIG_OUT/below.log" 2>&1
rig_wait '[ "$(shell_json "[t[\"title\"] for t in s[\"toplevels\"]]")" = "['"'"'Below'"'"']" ]' 20 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "Below" "the Below window opens"
BELOW="$(shell_json '[t["id"] for t in s["toplevels"] if t["title"] == "Below"][0]')"
shell_test Window Maximise "$BELOW"
rig_spawn python3 "$PWD/desktop/docker/rig/testapp.py" Front >"$RIG_OUT/front.log" 2>&1
front_active() { shell_json '[t["title"] for t in s["toplevels"] if t["activated"]]'; }
rig_wait '[ "$(front_active)" = "['"'"'Front'"'"']" ]' 20 ||
  rig_assert_eq "$(front_active)" "['Front']" "Front opens on top, with the keyboard"
# A click on Below works at all (and Front again, for the real check).
"$CLICK" 1300 400
rig_wait '[ "$(front_active)" = "['"'"'Below'"'"']" ]' 10 ||
  rig_assert_eq "$(front_active)" "['Below']" "rig-click reaches the Below window"
FRONT="$(shell_json '[t["id"] for t in s["toplevels"] if t["title"] == "Front"][0]')"
shell_test Window Activate "$FRONT"
rig_wait '[ "$(front_active)" = "['"'"'Front'"'"']" ]' 10 || true

rig_key super
sleep 1.5 # the page grows over the screen and takes every click
WEB_PIDS="$(shell_json '" ".join(str(p) for p in s["web_process_pids"])')"
# shellcheck disable=SC2086 # one or more pids
kill -STOP $WEB_PIDS
rig_key Escape
sleep 0.5
"$CLICK" 1300 400
ok=0
rig_wait '[ "$(front_active)" = "['"'"'Below'"'"']" ]' 10 && ok=1
# shellcheck disable=SC2086
kill -CONT $WEB_PIDS
[ "$ok" = 1 ] ||
  rig_assert_eq "$(front_active)" "['Below']" "with the page stuck, Esc frees the screen: a click reaches the window below"
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"

# ------------------------------------- AI chat's approvals wait on the dock
# Presses the pikko-shell button named exactly NAME through AT-SPI (as a
# screen reader would; a keyboard-style press, no pointer).
atspi_press() { # NAME
  python3 - "$1" <<'PY'
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

want = sys.argv[1]


def find(acc, inside):
    name = acc.get_name() or ""
    inside = inside or (acc.get_role_name() == "application" and "pikko" in name.lower())
    if inside and acc.get_role_name() in ("button", "push button") and name == want:
        return acc
    for i in range(acc.get_child_count()):
        c = acc.get_child_at_index(i)
        if c is not None:
            hit = find(c, inside)
            if hit is not None:
                return hit
    return None


hit = find(Atspi.get_desktop(0), False)
if hit is None:
    sys.exit(f"no button {want!r}")
hit.get_action_iface().do_action(0)
PY
}
chat_in_front() { has '^landmark:You asked in AI chat'; }
# The dock shows its own approval; the chat's approval comes behind it.
reply="$(shell_call_as dock '{"id":20,"body":{"call":"agent_ask","args":{"text":"free up space"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the dock's ask"
expect '^push button:Free up\|^button:Free up' 20 "the dock's own approval"
chat="$(shell_call_as command_bar '{"id":21,"body":{"call":"agent_ask","args":{"text":"free up space"}}}')"
rig_assert_eq "$(json_get "$chat" 'j["ok"]["kind"]')" "needs_approval" "AI chat's ask asks first"
sleep 1
if chat_in_front; then
  rig_assert_eq "in front" "waiting" "the chat's approval never replaces the dock's card"
fi
# The dock's next answer takes the front, not the chat approval's place.
reply="$(shell_call_as dock '{"id":22,"body":{"call":"agent_ask","args":{"text":"free up space"}}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the dock's next ask"
sleep 1.5 # the new card's buttons take presses a moment after it shows
if chat_in_front; then
  rig_assert_eq "in front" "waiting" "the dock's next answer comes first"
fi
# Not now on the dock's card: the chat's approval comes up, saying where
# it was asked, still answerable on the dock.
atspi_press "Not now" || rig_assert_eq "not pressed" "pressed" "Not now on the dock's card"
rig_wait chat_in_front 10 || {
  shell_names >&2 || true
  rig_assert_eq "missing" "You asked in AI chat" "the chat's approval was waiting, and now shows"
}
expect '^push button:Free up\|^button:Free up' 5 "with agentd's approve button"
chat_id="$(json_get "$chat" 'j["ok"]["id"]')"
reply="$(shell_call_as dock "{\"id\":23,\"body\":{\"call\":\"agent_decline\",\"args\":{\"id\":\"$chat_id\"}}}")"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" None "the dock answers the chat's approval"
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"
