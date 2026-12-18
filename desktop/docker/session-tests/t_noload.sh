#!/usr/bin/env bash
# Session test: web views load nothing from outside pikko://. The test page,
# opened with PIKKO_TESTPAGE_PROBE=noload, tries fetch("https://example.com"),
# <img src="http://10.0.2.2/x.png">, location = "file:///etc/passwd",
# location = "http://10.0.2.2/" and window.open("pikko://shell/dock/").
# Expected: the http navigation is refused by the host's policy and logged
# in refused_loads; the page's file:// navigation is refused even earlier,
# by WebKit itself (pikko is not a local scheme: "Not allowed to load local
# resource"), so it never reaches the policy or refused_loads; the test
# checks it never loaded (a host-initiated file:// load does reach the
# policy; pikko-web-host's WebKit test checks that one is logged). No pop-up
# surface appears, the page stays as it was, and
# no TCP socket belongs to WebKitNetworkProcess (what `ss -tnp` would show;
# read from /proc, the rig has no iproute2). Then pikko-web-host's WebKit
# test checks the pikko:// scheme itself: the CSP and no-store headers on
# pikko://shell/testpage/index.html, 404 for everything else, the bridge
# and events.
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

shell_build
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-web-host --tests
rig_up
PIKKO_TESTPAGE_PROBE=noload shell_start
shell_test OpenTestPage

refused='shell_json "s[\"refused_loads\"]"'
if ! rig_wait "$refused | grep -qF \"'http://10.0.2.2/'\"" 30; then
  cat "$RIG_OUT/shell.log"
  rig_assert_eq "$(shell_json 's["refused_loads"]')" "['http://10.0.2.2/']" \
    "the http navigation is refused and logged"
fi
if shell_json 's["refused_loads"]' | grep -qF 'file://'; then
  rig_assert_eq "$(shell_json 's["refused_loads"]')" "no file:// entry" \
    "WebKit refuses the page's file:// navigation before the host's policy"
fi
for uri in https://example.com http://10.0.2.2/x.png; do
  if shell_json 's["refused_loads"]' | grep -qF "'$uri'"; then
    rig_assert_eq "$uri" "never requested" "CSP stops subresources before any request"
  fi
done

# Give anything that slipped through time to connect, then look.
sleep 2
rig_assert_eq "$(shell_json 'len(s["surfaces"])')" 1 "window.open made no pop-up surface"
rig_assert_eq "$(shell_json 's["surfaces"][0]["visible"]')" True "the test page is still shown"
rig_shot noload
rig_assert_eq "$(rig_pixel noload 720 450)" "#0E1116" "the page stayed where it was"

NET_PIDS="$(pgrep -u "$(id -u)" -f WebKitNetworkProcess || true)"
[ -n "$NET_PIDS" ] || rig_assert_eq "none" "a WebKitNetworkProcess" "the network process runs"
# shellcheck disable=SC2086,SC2046 # one or more pids
sockets="$(proc_tcp_sockets $NET_PIDS $SHELL_PID $(shell_json '" ".join(map(str, s["web_process_pids"]))'))"
rig_assert_eq "$sockets" "" "no TCP socket belongs to WebKit's network process, the web process or the host"

# The scheme, bridge and events, on a real WebKit view (needs the rig's display).
if ! cargo test -q --manifest-path desktop/Cargo.toml -p pikko-web-host --test webkit >"$RIG_OUT/webkit-test.log" 2>&1 ||
  ! grep -qx 'WEBKIT TESTS PASSED' "$RIG_OUT/webkit-test.log"; then
  cat "$RIG_OUT/webkit-test.log"
  rig_assert_eq "failed" "passed" "pikko-web-host's WebKit test"
fi
