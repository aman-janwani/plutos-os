#!/usr/bin/env bash
# Open in Firefox from the real pikko-browser binary (Task 45j). Firefox is
# never the browser's child: the browser asks systemd for a unit of its own
# (StartTransientUnit "app-pikko-firefox-<rand>.service", as the shell starts
# apps), and fails closed when it can't have one. The rig has no user
# manager, so a systemd mock on the session bus (rig_mock_systemd_units)
# starts the unit's ExecStart with exactly its Environment. A fake `firefox`
# records the words it got (NUL after each), its parent and its environment.
#   no_unit_no_firefox                  no systemd to make the unit: "Firefox
#                                       couldn't be started apart from Plutos
#                                       Browser, so it wasn't opened.", and no
#                                       firefox runs
#   firefox_gets_the_apps_socket        Firefox's WAYLAND_DISPLAY is the apps'
#                                       socket from pikko/apps.env (wayland-7),
#                                       never the browser's own; it
#                                       gets this launch's activation token; no
#                                       PIKKO_ or PLUTOS_ variable reaches it
#   no_apps_socket_no_firefox           no pikko/apps.env: "Plutos can't find
#                                       the screen connection for apps, so
#                                       Firefox wasn't opened.", and no unit
#   firefox_is_not_in_the_browsers_unit the unit is Firefox's own
#                                       (app-pikko-firefox-*.service), and
#                                       firefox's parent is the user manager
#                                       (the mock), never pikko-browser
#   menu_runs_firefox_with_the_address  the page's address, and only it, is
#                                       Firefox's one argument (a sign-in
#                                       written into the address is dropped);
#                                       no PIKKO_ variable reaches Firefox
#   private_window_goes_private         from a private window: --private-window
#                                       and the address, nothing else
#   not_a_web_page_never_runs_firefox   file:, about: and an "address" that is an
#                                       option ("-P") never start Firefox
#   firefox_missing_says_so             no firefox on PATH: "Firefox isn't
#                                       installed.", and no unit is asked for
#   refusal_screen_button_opens_firefox the refusal screen's button: Firefox
#                                       alone, or with the address asked for
#   hung_systemd_gives_up               a user manager that doesn't answer: the
#                                       browser gives up after 10 s with the
#                                       no-unit words, and nothing starts
# The menu item, the known-sites bar and the refusal screen's button all call
# one function, compat::open_in_firefox (open_firefox for the refusal screen).
# Until Task 45b's window and 45d's menu are on this branch, each case calls
# that function through the test-hooks flag
#   pikko-browser --test-firefox menu|refusal [--private] [ADDRESS]
# and the integration replaces the flag with a click on the item.
# Ubuntu's own labwc is enough: nothing here needs pikko-labwc's protocols.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
unset RIG_LABWC RIG_TRUSTED
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-browser-firefox.XXXXXX)"
trap 'rig_down; rm -rf "$TMP"' EXIT

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --locked --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BROWSER="$PWD/desktop/target/debug/pikko-browser"

fail() { echo "FAIL: $*" >&2; exit 1; }

# The fake firefox: each run appends its words to $TMP/got (NUL after each),
# its parent's pid to $TMP/parent, its environment to $TMP/env, and a line
# to $TMP/runs (last, so a reader that sees it sees the rest).
mkdir -p "$TMP/bin" "$TMP/empty"
cat >"$TMP/bin/firefox" <<EOF
#!/bin/sh
for a in "\$@"; do printf '%s\\0' "\$a"; done >>'$TMP/got'
echo "\$PPID" >>'$TMP/parent'
env >'$TMP/env'
echo run >>'$TMP/runs'
EOF
chmod 755 "$TMP/bin/firefox"

reset_fake() { rm -f "$TMP/got" "$TMP/runs" "$TMP/parent" "$TMP/env"; }

# Things only the browser has: they must never reach Firefox.
export PIKKO_BROWSER_SECRET_FOR_TEST=never-in-firefox
export PLUTOS_PAP_SECRET_FOR_TEST=never-in-firefox

# The browser with the fake firefox first on PATH.
browser() { PATH="$TMP/bin:$PATH" "$BROWSER" --test-firefox "$@"; }

# Waits for the fake to have run, and fails unless it ran exactly once.
ran_once() {
  local _ n
  for _ in $(seq 1 100); do
    [ -s "$TMP/runs" ] && break
    sleep 0.1
  done
  [ -s "$TMP/runs" ] || fail "firefox never ran"
  sleep 0.2
  n="$(wc -l <"$TMP/runs")"
  [ "$n" -eq 1 ] || fail "firefox ran $n times"
}

# The fake's words, one per line (call ran_once first).
got() {
  if [ -f "$TMP/got" ]; then tr '\0' '\n' <"$TMP/got"; fi
}

expect_eq() { # GOT WANT WHAT
  [ "$1" = "$2" ] || fail "$3: got [$1], want [$2]"
}

units() { grep -c 'StartTransientUnit' "$RIG_SYSTEMD_CALLS" 2>/dev/null || true; }

rig_up
# The browser runs on the rig's own socket; the apps' socket, as
# pikko-session-start writes it, is another one.
APPS=wayland-7
[ "${WAYLAND_DISPLAY:-}" = "$APPS" ] && APPS=wayland-8
mkdir -p "$XDG_RUNTIME_DIR/pikko"
APPS_ENV="$XDG_RUNTIME_DIR/pikko/apps.env"
echo "WAYLAND_DISPLAY=$APPS" >"$APPS_ENV"

# no_unit_no_firefox (no systemd on the session bus yet)
reset_fake
if out="$(browser menu 'https://example.com/' 2>&1)"; then
  fail "no systemd, yet the browser said it opened Firefox ($out)"
fi
expect_eq "$out" "Firefox couldn't be started apart from Plutos Browser, so it wasn't opened." "no unit"
sleep 0.5
if [ -e "$TMP/runs" ]; then fail "no unit, yet firefox ran"; fi
echo "ok: no_unit_no_firefox"

rig_mock_systemd
MANAGER="$RIG_LAST_PID"
rig_mock_systemd_units

# firefox_is_not_in_the_browsers_unit
reset_fake
browser menu 'https://example.com/'
ran_once
expect_eq "$(units)" 1 "one unit asked for"
grep -q 'StartTransientUnit "app-pikko-firefox-[0-9a-f]\{8\}.service" "fail"' "$RIG_SYSTEMD_CALLS" ||
  { cat "$RIG_SYSTEMD_CALLS" >&2; fail "Firefox's unit is not its own app-pikko-firefox-*.service"; }
expect_eq "$(cat "$TMP/parent")" "$MANAGER" "firefox's parent is the user manager"
echo "ok: firefox_is_not_in_the_browsers_unit"

# firefox_gets_the_apps_socket
reset_fake
browser menu --token tok-cc-1 'https://example.com/'
ran_once
expect_eq "$(grep '^WAYLAND_DISPLAY=' "$TMP/env")" "WAYLAND_DISPLAY=$APPS" "Firefox is on the apps' socket, not the browser's ${WAYLAND_DISPLAY:-}"
expect_eq "$(grep '^XDG_ACTIVATION_TOKEN=' "$TMP/env")" "XDG_ACTIVATION_TOKEN=tok-cc-1" "this launch's token"
if grep -qE '^(PIKKO|PLUTOS)_' "$TMP/env"; then fail "a Plutos variable reached Firefox: $(grep -E '^(PIKKO|PLUTOS)_' "$TMP/env")"; fi
echo "ok: firefox_gets_the_apps_socket"

# no_apps_socket_no_firefox
reset_fake
before="$(units)"
mv "$APPS_ENV" "$APPS_ENV.away"
if out="$(browser menu 'https://example.com/' 2>&1)"; then
  fail "no apps' socket, yet the browser said it opened Firefox"
fi
mv "$APPS_ENV.away" "$APPS_ENV"
expect_eq "$out" "Plutos can't find the screen connection for apps, so Firefox wasn't opened." "no apps' socket"
expect_eq "$(units)" "$before" "no unit without the apps' socket"
sleep 0.3
if [ -e "$TMP/runs" ]; then fail "no apps' socket, yet firefox ran"; fi
echo "ok: no_apps_socket_no_firefox"

# menu_runs_firefox_with_the_address
reset_fake
browser menu 'https://me:secret@example.com/a b?q=1#top'
ran_once
expect_eq "$(got)" 'https://example.com/a%20b?q=1#top' "menu: the address alone"
if grep -q secret "$TMP/got"; then fail "the sign-in in the address reached Firefox"; fi
echo "ok: menu_runs_firefox_with_the_address"

# private_window_goes_private
reset_fake
browser menu --private 'https://example.com/'
ran_once
expect_eq "$(got)" $'--private-window\nhttps://example.com/' "private: a private window"
echo "ok: private_window_goes_private"

# not_a_web_page_never_runs_firefox
before="$(units)"
for address in 'file:///etc/passwd' 'about:blank' '-P' '--private-window' 'javascript:alert(1)'; do
  reset_fake
  if out="$(browser menu "$address" 2>&1)"; then
    fail "$address: the browser said it opened Firefox ($out)"
  fi
  sleep 0.3
  if [ -e "$TMP/runs" ]; then fail "$address: firefox ran"; fi
done
expect_eq "$(units)" "$before" "no unit for an address that isn't a web page's"
echo "ok: not_a_web_page_never_runs_firefox"

# firefox_missing_says_so
reset_fake
before="$(units)"
for private in "" --private; do
  # shellcheck disable=SC2086 # an empty $private is no word at all
  if out="$(PATH="$TMP/empty" "$BROWSER" --test-firefox menu $private 'https://example.com/' 2>&1)"; then
    fail "no firefox, yet the browser said it opened it ($private)"
  fi
  expect_eq "$out" "Firefox isn't installed." "missing firefox $private"
done
expect_eq "$(units)" "$before" "no unit when Firefox is missing"
echo "ok: firefox_missing_says_so"

# refusal_screen_button_opens_firefox
reset_fake
browser refusal
ran_once
expect_eq "$(got)" "" "refusal, no address: Firefox alone"
reset_fake
browser refusal 'https://example.com/asked'
ran_once
expect_eq "$(got)" 'https://example.com/asked' "refusal with the address asked for"
reset_fake
browser refusal --private
ran_once
expect_eq "$(got)" '--private-window' "refusal in a private window"
reset_fake
browser refusal 'file:///etc/passwd'
ran_once
expect_eq "$(got)" "" "refusal with a file address: Firefox alone, never the file"
echo "ok: refusal_screen_button_opens_firefox"

# hung_systemd_gives_up (last: the mock answers nothing for 30 s)
python3 - <<'PY2'
import dbus
bus = dbus.SessionBus()
mock = dbus.Interface(bus.get_object("org.freedesktop.systemd1", "/org/freedesktop/systemd1"),
                      "org.freedesktop.DBus.Mock")
mock.AddMethod("org.freedesktop.systemd1.Manager", "StartTransientUnit", "ssa(sv)a(sa(sv))", "o",
               "import time\ntime.sleep(30)\nret = '/org/freedesktop/systemd1/job/9'")
PY2
reset_fake
start="$(date +%s)"
if out="$(browser menu 'https://example.com/' 2>&1)"; then
  fail "systemd never answered, yet the browser said it opened Firefox"
fi
took=$(($(date +%s) - start))
expect_eq "$out" "Firefox couldn't be started apart from Plutos Browser, so it wasn't opened." "hung systemd"
[ "$took" -ge 9 ] && [ "$took" -le 20 ] || fail "gave up after ${took}s, want about 10"
if [ -e "$TMP/runs" ]; then fail "hung systemd, yet firefox ran"; fi
echo "ok: hung_systemd_gives_up"
