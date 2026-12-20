#!/usr/bin/env bash
# Plutos Browser's tracker list, EasyPrivacy (ADR-0037), on a live
# pikko-labwc session with the test-hooks browser build. The pinned list is
# fetched and checked against its sha256, and turned into WebKit's rules, as
# the package build does (desktop/apps/browser/data/easyprivacy/easyprivacy.sh);
# the browser reads the result (PIKKO_BROWSER_FILTERS). Every load goes
# through a local proxy (PIKKO_BROWSER_TEST_PROXY) that answers for every
# host and writes down each request, so nothing leaves this computer and the
# test sees what the browser asked for.
#   easyprivacy_compiles        (the browser compiles the whole list and puts
#                                it on, tens of thousands of rules)
#   ordinary_page_loads         (a news page loads, with its own photo)
#   known_trackers_are_blocked  (the page's scorecardresearch.com image and
#                                google-analytics.com script never reach the
#                                proxy)
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-browser-easyprivacy.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  echo "--- browser log (last 30 lines)" >&2
  tail -n 30 "$TMP/browser.log" >&2 2>/dev/null || true
  echo "--- proxy requests" >&2
  cat "$TMP/requests.jsonl" >&2 2>/dev/null || true
  echo "--- labwc log" >&2
  tail -n 20 "$RIG_OUT/labwc.log" >&2 2>/dev/null || true
}

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"

# ---- the list, as the package build makes it
# Kept in the rig's build volume by its sha256, so it is fetched once.
TRACKER_LIST_PROFILE=dev EASYPRIVACY_CACHE="$PWD/desktop/target/easyprivacy-cache" \
  desktop/apps/browser/data/easyprivacy/easyprivacy.sh build "$TMP/list"
[ -s "$TMP/list/trackers.json" ] || { echo "no trackers.json was made" >&2; exit 1; }

cargo build --quiet --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BROWSER="$PWD/desktop/target/debug/pikko-browser"
export PIKKO_BROWSER_FILTERS="$TMP/list/trackers.json"

# ---- the proxy: every host, one JSON line per request
cat >"$TMP/proxy.py" <<'PY'
import json, sys, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG = sys.argv[1]
GIF = bytes.fromhex("47494638396101000100800000000000ffffff21f90401000000002c00000000010001000002024401003b")
PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>Today</title>
<script src="http://www.google-analytics.com/analytics.js"></script></head>
<body><h1>Today</h1><img src="/photo.gif" alt="A photo">
<img src="http://b.scorecardresearch.com/p?c1=2&c2=1" alt=""></body></html>"""

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, body, ctype):
        data = body if isinstance(body, bytes) else body.encode()
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        host = (u.netloc or self.headers.get("Host", "")).split(":")[0]
        with open(LOG, "a") as f:
            f.write(json.dumps({"host": host, "path": u.path}) + "\n")
        if u.path == "/today.html":
            self.send(PAGE, "text/html; charset=utf-8")
        elif u.path.endswith(".js"):
            self.send("/* js */", "text/javascript")
        else:
            self.send(GIF, "image/gif")

srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
print(srv.server_address[1], flush=True)
srv.serve_forever()
PY
: >"$TMP/requests.jsonl"

rig_up --trusted
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
export XDG_DATA_HOME="$HOME/.local/share" XDG_CACHE_HOME="$HOME/.cache"
mkdir -p "$HOME"

rig_spawn python3 "$TMP/proxy.py" "$TMP/requests.jsonl" >"$TMP/port"
rig_wait '[ -s "$TMP/port" ]' 10 || { echo "the proxy did not start" >&2; exit 1; }
PIKKO_BROWSER_TEST_PROXY="http://127.0.0.1:$(head -n 1 "$TMP/port")"
export PIKKO_BROWSER_TEST_PROXY
from_host() { jq -c --arg h "$1" 'select(.host == $h)' "$TMP/requests.jsonl" 2>/dev/null; }

rig_spawn "$BROWSER" "http://news.plutos-test.example/today.html" >"$TMP/browser.log" 2>&1

# ---- easyprivacy_compiles
rig_wait 'grep -q "pikko-browser: tracker list trackers-[0-9a-f]* on (" "$TMP/browser.log"' 180 \
  || { echo "the tracker list never went on" >&2; exit 1; }
RULES="$(sed -n 's/.*pikko-browser: tracker list trackers-[0-9a-f]* on (\([0-9]*\) rules).*/\1/p' "$TMP/browser.log" | head -n 1)"
[ "${RULES:-0}" -gt 40000 ] || { echo "only ${RULES:-0} rules are on; EasyPrivacy has tens of thousands" >&2; exit 1; }
if grep -q "tracker list refused\|tracker list not compiled\|tracker list not read" "$TMP/browser.log"; then
  echo "the browser refused the list" >&2
  exit 1
fi
echo "easyprivacy_compiles OK ($RULES rules)"

# ---- ordinary_page_loads
rig_wait '[ -n "$(from_host news.plutos-test.example | jq -r "select(.path == \"/photo.gif\")")" ]' 60 \
  || { echo "the ordinary page or its own photo never loaded" >&2; exit 1; }
rig_assert_eq "$(from_host news.plutos-test.example | jq -r 'select(.path == "/today.html") | .path' | head -n 1)" \
  /today.html "the page itself loaded"
echo "ordinary_page_loads OK"

# ---- known_trackers_are_blocked
sleep 3
rig_assert_eq "$(from_host b.scorecardresearch.com | grep -c . || true)" 0 \
  "scorecardresearch.com's image never reached the network"
rig_assert_eq "$(from_host www.google-analytics.com | grep -c . || true)" 0 \
  "google-analytics.com's script never reached the network"
echo "known_trackers_are_blocked OK"

echo "browser_easyprivacy OK"
