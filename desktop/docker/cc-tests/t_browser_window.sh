#!/usr/bin/env bash
# CC test (Task 45b): Plutos Browser's window, its chrome and one page, in a
# live pikko-labwc session.
#   - The page views' own checks on real WebKit (apps/browser/tests/webkit.rs):
#     their context and session are never the chrome's, pikko:// never loads
#     in them, no inspector or automation, a file page reads no other file,
#     WebKit's own user agent.
#   - page_loads_in_the_page_area: an address typed in the chrome's address
#     bar opens a local http page; its title reaches browser_state, "Not
#     secure", and the page view sits in the page area below the buttons.
#   - tls_error_has_no_continue: a self-signed local https server; the page
#     is the browser's error page with no link, button or field (the chrome's
#     Back is the way out), and the lock says "error".
#   - refusal_screen_when_sandbox_off: PIKKO_BROWSER_TEST_SANDBOX=off (test
#     hooks only): the window's own check of its web processes fails; no page
#     view is ever made, no web process but the chrome's runs, and the chrome
#     shows the refusal.
#   - plain_refusal_when_probe_child_dies / _says_off: the check that runs
#     in a child before any web view (PIKKO_BROWSER_TEST_PROBE=abort dies as
#     WebKit does when bwrap is blocked; =off reports a web process outside
#     the sandbox): the browser lives on, makes no web view and no web
#     process at all, and shows the plain refusal.
# The browser's test hooks write every browser_state it sends, with what the
# test needs to see (page views, the page's rectangle, the page's controls),
# as JSON lines to $PIKKO_BROWSER_TEST_STATE.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh

TMP="$(mktemp -d /tmp/cc-browser-window.XXXXXX)"
SERVER_PIDS=()
cleanup() {
  local p
  for p in ${SERVER_PIDS[@]+"${SERVER_PIDS[@]}"}; do kill "$p" 2>/dev/null || true; done
  rig_down
  rm -rf "$TMP"
}
trap cleanup EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"

shell_ui_ready
if [ ! -f "$PIKKO_UI_DIST/apps/browser/index.html" ]; then
  echo "t_browser_window: the UI build has no browser page; run desktop/docker/ui-run.sh npm run build:test" >&2
  exit 1
fi

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
BIN="$PWD/desktop/target/debug/pikko-browser"

rig_up

# --- the page views on real WebKit (a build without test hooks) ----------
if ! cargo test -q --manifest-path desktop/Cargo.toml -p pikko-browser --test webkit >"$RIG_OUT/browser-webkit-test.log" 2>&1 ||
  ! grep -qx 'BROWSER WEBKIT TESTS PASSED' "$RIG_OUT/browser-webkit-test.log"; then
  cat "$RIG_OUT/browser-webkit-test.log"
  rig_assert_eq "failed" "passed" "pikko-browser's WebKit test"
fi
grep '^ok ' "$RIG_OUT/browser-webkit-test.log"
# Built after the WebKit test: `cargo test` builds the binary too, without
# the test hooks this test drives it with.
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks

# The browser keeps its lasting session in a folder of this run's own.
export XDG_DATA_HOME="$TMP/data" XDG_CACHE_HOME="$TMP/cache"
STATE="$RIG_OUT/browser-state.jsonl"
BROWSER_PID=""

# browser_start NAME [env VAR=VALUE…]: logs to $RIG_OUT/browser-NAME.log.
browser_start() {
  local name="$1"
  shift
  : >"$STATE"
  PIKKO_BROWSER_TEST_STATE="$STATE" rig_spawn "$@" "$BIN" >"$RIG_OUT/browser-$name.log" 2>&1
  BROWSER_PID="$RIG_LAST_PID"
}

browser_stop() {
  kill "$BROWSER_PID" 2>/dev/null || true
  for _ in $(seq 1 100); do
    kill -0 "$BROWSER_PID" 2>/dev/null || break
    sleep 0.1
  done
  kill -9 "$BROWSER_PID" 2>/dev/null || true
}

# A Python expression over the last line the browser wrote, `s`.
last() {
  python3 -I - "$STATE" "$1" <<'PY'
import json, sys
lines = [l for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
s = json.loads(lines[-1]) if lines else {}
print(eval(sys.argv[2]))
PY
}

# Whether any line so far makes the expression true.
ever() {
  python3 -I - "$STATE" "$1" <<'PY'
import json, sys
for l in open(sys.argv[1], encoding="utf-8"):
    if l.strip():
        s = json.loads(l)
        try:
            if eval(sys.argv[2]):
                sys.exit(0)
        except (KeyError, IndexError, TypeError):
            pass
sys.exit(1)
PY
}

# The WebKit web processes started under a pid (bubblewrap sits between).
web_processes() {
  python3 -I - "$1" <<'PY'
import os, sys
root = int(sys.argv[1])
parent = {}
for d in os.listdir("/proc"):
    if d.isdigit():
        try:
            stat = open(f"/proc/{d}/stat").read()
            parent[int(d)] = int(stat.rsplit(")", 1)[1].split()[1])
        except OSError:
            pass
def under(p):
    while p > 1:
        p = parent.get(p, 0)
        if p == root:
            return True
    return False
n = 0
for p in parent:
    try:
        cmd = open(f"/proc/{p}/cmdline", "rb").read().split(b"\0")[0]
    except OSError:
        continue
    if cmd.endswith(b"WebKitWebProcess") and under(p):
        n += 1
print(n)
PY
}

# --- page_loads_in_the_page_area ---------------------------------------
mkdir -p "$TMP/site"
cat >"$TMP/site/index.html" <<'HTML'
<!doctype html><html><head><meta charset="utf-8"><title>Plutos test page 45b</title></head>
<body style="margin:0;background:#0b6;"><h1>A page on this computer</h1><a href="/other.html">Another page</a></body></html>
HTML
PORT=18451
python3 -I -m http.server --bind 127.0.0.1 --directory "$TMP/site" "$PORT" >"$RIG_OUT/http-server.log" 2>&1 &
SERVER_PIDS+=($!)
rig_wait "python3 -I -c 'import urllib.request; urllib.request.urlopen(\"http://127.0.0.1:$PORT/\")'" 15 ||
  rig_assert_eq "down" "up" "the local http server"

browser_start page
rig_wait 'ever "s[\"state\"][\"refused\"] is False and len(s[\"state\"][\"tabs\"]) == 1"' 30 || {
  cat "$RIG_OUT/browser-page.log" 2>/dev/null || true
  rig_assert_eq "$(cat "$STATE")" "a first state" "the browser starts and says so"
}
rig_assert_eq "$(last 's["page_views"]')" 1 "one page view for the one tab"
# A new window waits in the address bar.
sleep 1
rig_type "http://127.0.0.1:$PORT/"
rig_key Return
if ! rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"title\"] == \"Plutos test page 45b\" and not s[\"state\"][\"tabs\"][0][\"loading\"]"' 30; then
  rig_shot browser-no-page
  cat "$RIG_OUT/browser-page.log" >&2 || true
  rig_assert_eq "$(tail -n 3 "$STATE")" "the page's title" "page_loads_in_the_page_area: the title reaches browser_state"
fi
rig_wait 'ever "s[\"page_rect\"] is not None and s[\"page_rect\"][1] > 0 and s[\"page_rect\"][3] > 100"' 10 ||
  rig_assert_eq "$(last 's.get("page_rect")')" "below the buttons" "page_loads_in_the_page_area: the page sits in the page area"
rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "http://127.0.0.1:$PORT/" "the address is the page's"
rig_assert_eq "$(last 's["state"]["tabs"][0]["security"]')" "not_secure" "an http page is not secure"
# The chrome's web process and at least the page's (WebKit may keep one more
# for the next site).
n_web="$(web_processes "$BROWSER_PID")"
echo "web processes with a page: $n_web"
[ "$n_web" -ge 2 ] || rig_assert_eq "$n_web" "2 or more" "the page has a web process of its own"
rig_shot browser-page
echo "ok page_loads_in_the_page_area"

# --- tls_error_has_no_continue -------------------------------------------
TLS_PORT=18452
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=127.0.0.1" \
  -addext "subjectAltName=IP:127.0.0.1" \
  -keyout "$TMP/key.pem" -out "$TMP/cert.pem" >/dev/null 2>&1
python3 -I - "$TLS_PORT" "$TMP/site" "$TMP/cert.pem" "$TMP/key.pem" >"$RIG_OUT/https-server.log" 2>&1 <<'PY' &
import functools, http.server, ssl, sys
port, root, cert, key = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=root)
httpd = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(cert, key)
httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
httpd.serve_forever()
PY
SERVER_PIDS+=($!)
sleep 1
# Ctrl+L reaches the address bar from the page too (the window's own key).
rig_key ctrl+l
sleep 0.5
rig_type "https://127.0.0.1:$TLS_PORT/"
rig_key Return
if ! rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"security\"] == \"error\" and s[\"state\"][\"tabs\"][0][\"url\"] == \"https://127.0.0.1:'"$TLS_PORT"'/\" and s.get(\"controls\") is not None"' 30; then
  rig_shot browser-no-tls-error
  rig_assert_eq "$(tail -n 3 "$STATE")" "the error page" "tls_error_has_no_continue: the certificate error is shown"
fi
rig_assert_eq "$(last 's["controls"]')" 0 "tls_error_has_no_continue: no link, button or field on the error page"
# The site itself never finished loading (its page has a link; the error
# page has none; `controls` is counted on the document the tab shows at that
# address), and the lock never said secure. While the load is still
# provisional the old page's title shows beside the new address; that is
# not the site.
if ever "s['state']['tabs'][0]['url'].startswith('https:') and (s.get('controls') or 0) > 0"; then
  rig_assert_eq "the page" "never" "tls_error_has_no_continue: the self-signed page never showed"
fi
if ever "s['state']['tabs'][0]['security'] == 'secure'"; then
  rig_assert_eq "secure" "never" "tls_error_has_no_continue: a self-signed site is never called secure"
fi
rig_assert_eq "$(last 's["state"]["tabs"][0]["can_back"]')" True "the chrome's Back leads out"
rig_shot browser-tls-error
echo "ok tls_error_has_no_continue"
browser_stop

# --- refusal_screen_when_sandbox_off ---------------------------------------
browser_start refused env PIKKO_BROWSER_TEST_SANDBOX=off
rig_wait 'ever "s[\"state\"][\"refused\"] is True"' 30 || {
  cat "$RIG_OUT/browser-refused.log" >&2 || true
  rig_assert_eq "$(cat "$STATE")" "refused" "refusal_screen_when_sandbox_off: the chrome is told"
}
sleep 2
rig_assert_eq "$(last 's["page_views"]')" 0 "refusal_screen_when_sandbox_off: no page view exists"
rig_assert_eq "$(last 'len(s["state"]["tabs"])')" 0 "no tabs"
rig_assert_eq "$(web_processes "$BROWSER_PID")" 1 "only the chrome's web process runs"
# Typing an address changes nothing.
rig_type "http://127.0.0.1:$PORT/"
rig_key Return
sleep 2
rig_assert_eq "$(last 's["page_views"]')" 0 "still no page view"
rig_assert_eq "$(web_processes "$BROWSER_PID")" 1 "still only the chrome"
rig_shot browser-refused
echo "ok refusal_screen_when_sandbox_off"
browser_stop

# --- plain_refusal_when_probe_child_dies / plain_refusal_when_probe_says_off --
for how in abort off; do
  browser_start "probe-$how" env PIKKO_BROWSER_TEST_PROBE="$how"
  if ! rig_wait 'ever "s.get(\"plain_refusal\") is True"' 40; then
    cat "$RIG_OUT/browser-probe-$how.log" >&2 || true
    rig_assert_eq "$(cat "$STATE")" "the plain refusal" "plain refusal when the probe child says $how"
  fi
  sleep 2
  kill -0 "$BROWSER_PID" 2>/dev/null || rig_assert_eq "exited" "running" "the browser outlives its probe child ($how)"
  rig_assert_eq "$(web_processes "$BROWSER_PID")" 0 "no web process at all ($how)"
  rig_assert_eq "$(last 's["page_views"]')" 0 "no page view ($how)"
  rig_shot "browser-plain-refusal-$how"
  browser_stop
done
echo "ok plain_refusal_when_probe_child_dies"
echo "ok plain_refusal_when_probe_says_off"
