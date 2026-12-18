#!/usr/bin/env bash
# Session test: the shell skeleton. pikko-shell (test hooks) starts under
# rig_up with no surface open; OpenTestPage() opens the test page on a
# layer surface; the page paints the ink token only once its own
# surface_ready call has had its reply, so the centre pixel is ink; a
# second test page shares the first one's web process (one WebKitWebProcess
# for every view); CallAs runs envelopes through the views' decode +
# permission + handler path, and a malformed or refused envelope replies
# {err} and counts in bridge_errors. Writes PSS readings to
# $RIG_OUT/skeleton-mem.txt.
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

INK="$(sed -n 's/^ *--ground: *\(#[0-9A-Fa-f]\{6\}\);.*/\1/p' desktop/ui/src/lib/tokens.css | tr 'a-f' 'A-F')"
rig_assert_eq "$INK" "#0E1116" "tokens.css defines --ground as the dark ground"

shell_build
rig_up
shell_start

rig_assert_eq "$(shell_json 'len(s["surfaces"])')" 0 "no surface exists until one is opened"
rig_assert_eq "$(shell_json 'len(s["web_process_pids"])')" 0 "no web process before the first view"

shell_test OpenTestPage
if ! rig_wait 'shell_json "[x[\"visible\"] for x in s[\"surfaces\"]]" | grep -qx "\[True\]"' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(shell_state)" "one visible test page" "OpenTestPage shows the test page"
fi
rig_assert_eq "$(shell_json 's["surfaces"][0]["kind"]')" test_page "the surface is the test page"
rig_assert_eq "$(shell_json 's["surfaces"][0]["has_view"]')" True "the test page has a web view"
rig_assert_eq "$(shell_json 's["surfaces"][0]["output"]')" HEADLESS-1 "it is on the only output"

# The page is peach until its surface_ready call is answered, then ink.
if ! rig_wait 'rig_shot skeleton && [ "$(rig_pixel skeleton 720 450)" = "$INK" ]' 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(rig_pixel skeleton 720 450)" "$INK" "the test page's centre is ink after surface_ready replied"
fi

shell_test OpenTestPage
if ! rig_wait '[ "$(shell_json "sum(x[\"visible\"] for x in s[\"surfaces\"])")" = 2 ]' 30; then
  rig_assert_eq "$(shell_state)" "two visible test pages" "a second test page opens"
fi
rig_assert_eq "$(shell_json 'len(s["web_process_pids"])')" 1 "two views share one web process"
WEB_PIDS="$(shell_json '" ".join(map(str, s["web_process_pids"]))')"

# CallAs: the same decode + permission + handler path as the page's view.
reply="$(shell_call_as test_page '{"id":7,"body":{"call":"surface_ready"}}')"
rig_assert_eq "$(json_get "$reply" 'j["id"], j["err"]')" "(7, None)" "surface_ready from the test page is answered"
rig_assert_eq "$(json_get "$reply" 'sorted(j)')" "['err', 'id', 'ok']" "the reply is a Reply"

before="$(shell_json 's["bridge_errors"]')"
reply="$(shell_call_as test_page '{"id":1,"body":{"call":"surface_ready"},"x":1}')"
rig_assert_eq "$(json_get "$reply" 'j["ok"] is None and bool(j["err"])')" True "an unknown field is refused with {err}"
rig_assert_eq "$(shell_json 's["bridge_errors"]')" "$((before + 1))" "a malformed envelope counts as a bridge error"

reply="$(shell_call_as test_page '{"id":2,"body":{"call":"agent_tiers"}}')"
rig_assert_eq "$(json_get "$reply" 'j["err"]')" "not allowed: agent" "the test page may not call the agent namespace"
rig_assert_eq "$(shell_json 's["bridge_errors"]')" "$((before + 2))" "a refused call counts too"

# The surface comes from the host: an unknown surface name is an error, not a guess.
if shell_call_as dock_or_anything '{"id":3,"body":{"call":"surface_ready"}}' >/dev/null 2>&1; then
  rig_assert_eq "answered" "a D-Bus error" "CallAs with an unknown surface"
fi

# Nothing was refused or loaded from elsewhere by the plain test page.
rig_assert_eq "$(shell_json 's["refused_loads"]')" "[]" "the test page loads nothing from outside pikko://"

{
  echo "debug build, rig (pixman, cairo), two test pages open"
  echo "host_kb=$(rig_mem "$SHELL_PID")"
  # shellcheck disable=SC2086 # one or more pids
  echo "web_kb=$(rig_mem $WEB_PIDS)"
  # shellcheck disable=SC2046 # one or more pids
  echo "net_kb=$(rig_mem $(pgrep -u "$(id -u)" -f WebKitNetworkProcess || true))"
  echo "labwc_kb=$(rig_mem "$RIG_LABWC_PID")"
} >"$RIG_OUT/skeleton-mem.txt"
