#!/usr/bin/env bash
# The helper's `perform` on the Pikko desktop (Task 30): scrolling a list, and
# opening apps through the real shell (the helper never starts a program
# itself). The practice list page and the SP1 test app's .desktop entry.
#   scroll_moves_the_practice_list          helper with `--fake-guard`
#   open_app_launches_the_test_desktop_entry   real shell, real helper
#   unknown_app_name_fails_in_plain_words
#   app_that_is_not_installed_says_so       "That app isn't installed."
# The real helper is let in by the shell's caller check the way agentd is: its
# parent process is named agentd (a link to python3), see cc_lib.sh.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh

TMP="$(mktemp -d /tmp/cc-perform.XXXXXX)"
SESS_PID=""
SESS2_PID=""
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { echo "--- helper stderr"; tail -n 40 "$TMP/sess.err" "$TMP/sess2.err" >&2 2>/dev/null; echo "--- shell log"; tail -n 30 "$RIG_OUT/shell.log" >&2; echo "--- labwc log"; tail -n 30 "$RIG_OUT/labwc.log" >&2; }; exec 7>&- 8<&- 9>&- 10<&- 2>/dev/null; [ -z "$SESS_PID" ] || kill "$SESS_PID" 2>/dev/null || true; [ -z "$SESS2_PID" ] || kill "$SESS2_PID" 2>/dev/null || true; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
PRACTICE=org.pikkoos.CcPractice

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
PROBE="$PWD/core/target/debug/examples/probe"
HELPER="$PWD/core/target/debug/pikko-input-helper"

export PIKKO_LABWC_TEST_SOCK="$TMP/hook.sock"
mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$PRACTICE">
      <action name="MoveTo" x="100" y="60"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML

export GTK_A11Y=atspi
rig_up --trusted --labwc-config "$TMP/cfg"
rig_wait '[ -S "$PIKKO_LABWC_TEST_SOCK" ]' 10 || { echo "no test socket" >&2; exit 1; }
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
export XDG_CONFIG_HOME="$RIG_RUNTIME/config" XDG_DATA_HOME="$RIG_RUNTIME/data" XDG_STATE_HOME="$RIG_RUNTIME/state"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME/applications" "$XDG_STATE_HOME"

# The SP1 test app, as an installed app.
cat >"$XDG_DATA_HOME/applications/org.pikkoos.TestApp.desktop" <<EOF2
[Desktop Entry]
Type=Application
Name=TestApp
Exec=python3 $PWD/desktop/docker/rig/testapp.py Launched
EOF2

# systemd's user manager and the apps' socket, as t_cmdbar sets them up.
rig_mock_systemd
ln -s "$(rig_real_display)" "$RIG_RUNTIME/wayland-1"
# An app's own service runs from the mock, as systemd starts it.
rig_mock_systemd_units
gdbus call --session -d org.freedesktop.systemd1 -o /org/freedesktop/systemd1 \
  -m org.freedesktop.DBus.Mock.AddProperty org.freedesktop.systemd1.Manager \
  Environment "<['HOME=$HOME', 'WAYLAND_DISPLAY=wayland-1']>" >/dev/null
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
echo '[]' >"$PIKKO_PW_DUMP"
shell_start

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.err"
last_win() { jq -c --arg a "$1" 'select(.app_id == $a)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page list --log "$TMP/practice.log" >"$TMP/list.out" 2>&1
rig_wait 'grep -q "^ready" "$TMP/list.out"' 30 || { cat "$TMP/list.out" >&2; echo "list page did not start" >&2; exit 1; }
rig_wait '[ -n "$(last_win "$PRACTICE")" ]' 20 || { cat "$TMP/probe.out" "$TMP/probe.err" >&2; echo "the compositor never listed the page" >&2; exit 1; }
sleep 1

# A helper that stays up between requests; the guard answers from a file.
echo '{}' >"$TMP/guard.json"
mkfifo "$TMP/sess.in" "$TMP/sess.out"
python3 desktop/docker/rig/helper_session.py "$HELPER" --fake-guard "$TMP/guard.json" <"$TMP/sess.in" >"$TMP/sess.out" 2>"$TMP/sess.err" &
SESS_PID=$!
exec 7>"$TMP/sess.in" 8<"$TMP/sess.out"
ask() { printf '%s\n' "$1" >&7; IFS= read -r -t 60 ANSWER <&8; }
answer_kind() { printf '%s' "$ANSWER" | jq -r .kind; }
last_scroll() { grep '^scroll:' "$TMP/practice.log" | tail -n 1 | cut -d: -f2; }

# ---- scroll_moves_the_practice_list
PX="$(field "$PRACTICE" x)"; PY="$(field "$PRACTICE" y)"
ask "{\"op\":\"perform\",\"action\":{\"kind\":\"click\",\"target\":{\"point\":{\"x\":$((PX + 200)),\"y\":$((PY + 150))}},\"button\":\"left\",\"count\":1}}"
rig_assert_eq "$(answer_kind)" "done" "the pointer goes over the list (helper said: $ANSWER)"
: >"$TMP/practice.log"
ask '{"op":"perform","action":{"kind":"scroll","dir":"down","amount":5,"element":null}}'
rig_assert_eq "$(answer_kind)" "done" "scroll down (helper said: $ANSWER)"
rig_wait '[ "$(last_scroll)" -gt 0 ] 2>/dev/null' 5 || { echo "the list never scrolled down" >&2; cat "$TMP/practice.log" >&2; exit 1; }
DOWN="$(last_scroll)"
ask '{"op":"perform","action":{"kind":"scroll","dir":"up","amount":5,"element":null}}'
rig_assert_eq "$(answer_kind)" "done" "scroll up (helper said: $ANSWER)"
rig_wait '[ "$(last_scroll)" -lt "$DOWN" ]' 5 || { echo "the list did not scroll back up from $DOWN" >&2; cat "$TMP/practice.log" >&2; exit 1; }
echo "scroll_moves_the_practice_list OK"

# ---- the real shell, the real helper
# The shell lets in a program called pikko-input-helper whose parent is called
# agentd: a link to python3 with that name stands in for the daemon.
exec 7>&- 8<&-
kill "$SESS_PID" 2>/dev/null || true; wait "$SESS_PID" 2>/dev/null || true; SESS_PID=""
mkdir -p "$TMP/bin"
ln -s "$(command -v python3)" "$TMP/bin/agentd"
cp "$PWD/desktop/docker/rig/helper_session.py" "$TMP/bin/helper_session.py"
mkfifo "$TMP/sess2.in" "$TMP/sess2.out"
"$TMP/bin/agentd" "$TMP/bin/helper_session.py" "$HELPER" <"$TMP/sess2.in" >"$TMP/sess2.out" 2>"$TMP/sess2.err" &
SESS2_PID=$!
exec 9>"$TMP/sess2.in" 10<"$TMP/sess2.out"
open_app() { printf '%s\n' "$(jq -cn --arg n "$1" '{op:"perform",action:{kind:"open_app",name:$n}}')" >&9; IFS= read -r -t 60 ANSWER <&10; }
detail() { printf '%s' "$ANSWER" | jq -r '.value.detail'; }
rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "" ]' 20 || true

# ---- open_app_launches_the_test_desktop_entry
open_app TestApp
rig_assert_eq "$(answer_kind)" "done" "open TestApp (helper said: $ANSWER)"
rig_wait 'grep -q "StartTransientUnit \"app-pikko-org.pikkoos.TestApp@[0-9a-f]\{8\}.service\" \"fail\"" "$RIG_SYSTEMD_CALLS"' 10 ||
  { cat "$RIG_SYSTEMD_CALLS" >&2; rig_assert_eq "no unit" "app-pikko-org.pikkoos.TestApp@*.service" "the shell started TestApp as its own service"; }
apps() { shell_json '[t["app_id"] for t in s["toplevels"]]'; }
rig_wait 'case "$(apps)" in *org.pikkoos.TestApp*) true ;; *) false ;; esac' 20 ||
  rig_assert_eq "$(apps)" "a TestApp window" "TestApp opened a window"
APP_PID="$(pgrep -f 'testapp.py Launched' | head -1)"
rig_assert_eq "$(tr '\0' '\n' <"/proc/$APP_PID/environ" | grep '^WAYLAND_DISPLAY=')" \
  "WAYLAND_DISPLAY=wayland-1" "the app has the apps' socket, not the shell's"
echo "open_app_launches_the_test_desktop_entry OK"

# ---- unknown_app_name_fails_in_plain_words
BEFORE="$(grep -c StartTransientUnit "$RIG_SYSTEMD_CALLS")"
open_app "No Such App Anywhere"
rig_assert_eq "$(answer_kind)" error "an unknown name is refused"
rig_assert_eq "$(detail)" "That app isn't installed." "in plain words"
# A path or a command is never run: the helper turns it away itself.
for bad in "/usr/bin/xterm" "-a evil" "sh -c id"; do
  open_app "$bad"
  rig_assert_eq "$(answer_kind)" error "'$bad' is refused"
  case "$bad" in
    sh*) rig_assert_eq "$(detail)" "That app isn't installed." "a command line is just an unknown name" ;;
    *) rig_assert_eq "$(detail)" "I can't open that." "'$bad' is not an app name" ;;
  esac
done
rig_assert_eq "$(grep -c StartTransientUnit "$RIG_SYSTEMD_CALLS")" "$BEFORE" "nothing was started"
echo "unknown_app_name_fails_in_plain_words OK"

# ---- app_that_is_not_installed_says_so
open_app Firefox
rig_assert_eq "$(answer_kind)" error "an app that is not installed is refused"
rig_assert_eq "$(detail)" "That app isn't installed." "and the words say so"
rig_assert_eq "$(grep -c StartTransientUnit "$RIG_SYSTEMD_CALLS")" "$BEFORE" "nothing was started"
echo "app_that_is_not_installed_says_so OK"

echo "perform OK"
