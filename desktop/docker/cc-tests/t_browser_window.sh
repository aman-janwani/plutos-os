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
#   - address_typed_during_the_check_opens_after_it,
#     address_bar_keeps_the_committed_page, mixed_content_clears_the_lock: a
#     local https server whose certificate the test hooks trust for
#     127.0.0.1 only (PIKKO_BROWSER_TEST_TRUST), with the window's own check
#     held for a few seconds (PIKKO_BROWSER_TEST_CHECK_DELAY_MS). A page that
#     sends the tab to a server that never answers leaves the bar on its own
#     address and lock until something else commits.
#   - refusal_screen_when_sandbox_off: PIKKO_BROWSER_TEST_SANDBOX=off (test
#     hooks only): the window's own check of its web processes runs and is
#     told the sandbox is off (checked(Refuse)); an address typed during the
#     check never opens; no page view is ever made, no web process but the
#     chrome's runs, and the chrome shows the refusal.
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
# The first-run question (Task 45c) is answered already, so a new window's
# keys go to the address bar, as this test types there at once.
mkdir -p "$XDG_DATA_HOME/pikko/browser"
printf duckduckgo >"$XDG_DATA_HOME/pikko/browser/search-engine"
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

# --- a trusted local https site, and a server that never answers -----------
GOOD_PORT=18453
HANG_PORT=18454
mkdir -p "$TMP/good"
cat >"$TMP/good/index.html" <<'HTML'
<!doctype html><html><head><meta charset="utf-8"><title>Secure test page</title></head><body>A secure page.</body></html>
HTML
cat >"$TMP/good/move.html" <<HTML
<!doctype html><html><head><meta charset="utf-8"><title>Moving page</title></head><body>
<script>setTimeout(() => { location = "http://127.0.0.1:$HANG_PORT/elsewhere"; }, 500);</script></body></html>
HTML
# Mixed content needs a host that is not this computer's loopback (http to
# 127.0.0.1 counts as trustworthy): the container's own address.
MIXED_PORT=18455
OWN_IP="$(python3 -I -c 'import socket; print(socket.gethostbyname(socket.gethostname()))')"
mkdir -p "$TMP/plain"
python3 -I -m http.server --bind 0.0.0.0 --directory "$TMP/plain" "$MIXED_PORT" >"$RIG_OUT/mixed-server.log" 2>&1 &
SERVER_PIDS+=($!)
cat >"$TMP/good/spa.html" <<'HTML'
<!doctype html><html><head><meta charset="utf-8"><title>One-page app</title></head><body>
<a href="#part3">Part 3</a>
<script>
setTimeout(() => history.pushState({}, "", "/spa/next"), 800);
setTimeout(() => { location.hash = "part2"; }, 1600);
</script></body></html>
HTML
cat >"$TMP/good/replace.html" <<HTML
<!doctype html><html><head><meta charset="utf-8"><title>Replacing page</title></head><body>
<script>setTimeout(() => { location = "http://127.0.0.1:$HANG_PORT/page-did"; }, 5000);</script></body></html>
HTML
cat >"$TMP/good/mixed.html" <<HTML
<!doctype html><html><head><meta charset="utf-8"><title>Mixed page</title></head><body>
<img src="http://$OWN_IP:$MIXED_PORT/pixel.png" alt=""></body></html>
HTML
python3 -I - "$GOOD_PORT" "$TMP/good" "$TMP/cert.pem" "$TMP/key.pem" >"$RIG_OUT/good-server.log" 2>&1 <<'PY' &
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
python3 -I - "$HANG_PORT" >"$RIG_OUT/hang-server.log" 2>&1 <<'PY' &
import socket, sys, time
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1])))
s.listen(16)
held = []
while True:
    c, _ = s.accept()
    held.append(c)
    print("connected", flush=True)
PY
SERVER_PIDS+=($!)
sleep 1

# --- address_typed_during_the_check_opens_after_it -------------------------
browser_start trusted env PIKKO_BROWSER_TEST_TRUST="127.0.0.1=$TMP/cert.pem" PIKKO_BROWSER_TEST_CHECK_DELAY_MS=5000
rig_wait 'ever "s.get(\"gate\") == \"checking\""' 30 ||
  rig_assert_eq "$(cat "$STATE")" "checking" "the window says it is checking"
sleep 1
rig_type "https://127.0.0.1:$GOOD_PORT/"
rig_key Return
sleep 1
rig_assert_eq "$(last 's["gate"]')" checking "still checking when the address was typed"
if ! rig_wait 'ever "s[\"state\"][\"tabs\"] and s[\"state\"][\"tabs\"][0][\"title\"] == \"Secure test page\" and not s[\"state\"][\"tabs\"][0][\"loading\"]"' 40; then
  rig_shot browser-no-typed-page
  rig_assert_eq "$(tail -n 3 "$STATE")" "the secure page" "address_typed_during_the_check_opens_after_it"
fi
rig_assert_eq "$(last 's["state"]["tabs"][0]["security"]')" secure "a trusted https page is secure"
echo "ok address_typed_during_the_check_opens_after_it"

# --- address_bar_keeps_the_committed_page ----------------------------------
MOVE="https://127.0.0.1:$GOOD_PORT/move.html"
rig_key ctrl+l
sleep 0.5
rig_type "$MOVE"
rig_key Return
rig_wait "grep -q connected '$RIG_OUT/hang-server.log'" 30 ||
  rig_assert_eq "no connection" "the page moved on" "the page sent the tab to the server that never answers"
sleep 3
python3 -I - "$STATE" "$MOVE" "$HANG_PORT" <<'PY' || rig_assert_eq "spoofed" "kept" "address_bar_keeps_the_committed_page"
import json, sys
path, move, hang = sys.argv[1], sys.argv[2], sys.argv[3]
lines = [json.loads(l) for l in open(path, encoding="utf-8") if l.strip()]
tabs = [(s["state"]["tabs"] or [{}])[0] for s in lines]
start = next(i for i, t in enumerate(tabs) if t.get("url") == move and t.get("title") == "Moving page")
bad = [t for t in tabs if f":{hang}" in t.get("url", "")]
after = [t for t in tabs[start:] if t.get("url") != move or t.get("security") != "secure"]
if bad or after:
    print("bar left the committed page:", bad[:2], after[:2], file=sys.stderr)
    sys.exit(1)
PY
rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "$MOVE" "the bar keeps the page that is on screen"
echo "ok address_bar_keeps_the_committed_page"

# --- mixed_content_clears_the_lock -----------------------------------------
rig_key ctrl+l
sleep 0.5
rig_type "https://127.0.0.1:$GOOD_PORT/mixed.html"
rig_key Return
rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"title\"] == \"Mixed page\" and not s[\"state\"][\"tabs\"][0][\"loading\"]"' 30 ||
  rig_assert_eq "$(tail -n 2 "$STATE")" "the mixed page" "the mixed page loads"
sleep 2
echo "mixed content from $OWN_IP"
if grep -q 'GET /pixel.png' "$RIG_OUT/mixed-server.log"; then
  rig_assert_eq "$(last 's["state"]["tabs"][0]["security"]')" not_secure "mixed_content_clears_the_lock: http content shown on an https page"
else
  rig_assert_eq "$(last 's["state"]["tabs"][0]["security"]')" secure "mixed_content_clears_the_lock: nothing insecure was loaded"
fi
echo "ok mixed_content_clears_the_lock"

# --- same_page_navigation_updates_the_bar (pushState, a hash, back) --------
SPA="https://127.0.0.1:$GOOD_PORT/spa.html"
NEXT="https://127.0.0.1:$GOOD_PORT/spa/next"
rig_key ctrl+l
sleep 0.5
rig_type "$SPA"
rig_key Return
rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"url\"] == \"'"$NEXT"'\" and s[\"state\"][\"tabs\"][0][\"security\"] == \"secure\""' 20 ||
  rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "$NEXT" "same_page_navigation_updates_the_bar: pushState"
rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"url\"] == \"'"$NEXT#part2"'\" and s[\"state\"][\"tabs\"][0][\"security\"] == \"secure\""' 20 ||
  rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "$NEXT#part2" "same_page_navigation_updates_the_bar: a hash"
# A hash link followed from the keyboard (a person's own step, so WebKit
# keeps its history entry; the entries the script added are skipped by Back).
sleep 0.5
rig_key Tab
rig_key Return
rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"url\"] == \"'"$NEXT#part3"'\""' 10 ||
  rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "$NEXT#part3" "same_page_navigation_updates_the_bar: a hash link"
sleep 0.5
rig_key alt+Left
# Back goes to an earlier entry of this page (which one is WebKit's call:
# it may skip entries a script added); the bar follows it.
rig_wait 'last "s[\"state\"][\"tabs\"][0][\"url\"]" | grep -qxE "'"$SPA|$NEXT|$NEXT#part2"'"' 10 ||
  rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "an earlier entry" "same_page_navigation_updates_the_bar: back within the page"
rig_assert_eq "$(last 's["state"]["tabs"][0]["title"]')" "One-page app" "back within the page loads nothing"
rig_assert_eq "$(last 's["state"]["tabs"][0]["security"]')" secure "the lock stays as committed"
echo "ok same_page_navigation_updates_the_bar"

# --- typed_address_cleared_when_replaced ----------------------------------
REPLACE="https://127.0.0.1:$GOOD_PORT/replace.html"
TYPED="http://127.0.0.1:$HANG_PORT/typed"
rig_key ctrl+l
sleep 0.5
rig_type "$REPLACE"
rig_key Return
rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"title\"] == \"Replacing page\" and not s[\"state\"][\"tabs\"][0][\"loading\"]"' 20 ||
  rig_assert_eq "$(tail -n 2 "$STATE")" "the replacing page" "the replacing page loads"
# Typed before the page's own move (5 s after it loaded): it never answers.
rig_key ctrl+l
sleep 0.3
rig_type "$TYPED"
rig_key Return
rig_wait 'ever "s[\"state\"][\"tabs\"][0][\"url\"] == \"'"$TYPED"'\" and s[\"state\"][\"tabs\"][0][\"security\"] == \"not_secure\""' 10 ||
  rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "$TYPED" "the typed address shows while it loads"
# The page's own move replaces the typed load; neither commits.
rig_wait 'last "s[\"state\"][\"tabs\"][0][\"url\"]" | grep -qx "'"$REPLACE"'"' 15 ||
  rig_assert_eq "$(last 's["state"]["tabs"][0]["url"]')" "$REPLACE" "typed_address_cleared_when_replaced: the committed page's address is back"
rig_assert_eq "$(last 's["state"]["tabs"][0]["security"]')" secure "and its lock"
echo "ok typed_address_cleared_when_replaced"
browser_stop

# --- refusal_screen_when_sandbox_off ---------------------------------------
browser_start refused env PIKKO_BROWSER_TEST_SANDBOX=off PIKKO_BROWSER_TEST_CHECK_DELAY_MS=4000
rig_wait 'ever "s.get(\"gate\") == \"checking\""' 30 ||
  rig_assert_eq "$(cat "$STATE")" "checking" "the window's own check runs"
sleep 1
# Typed during the check: it must never open.
rig_type "http://127.0.0.1:$PORT/"
rig_key Return
rig_wait 'ever "s[\"state\"][\"refused\"] is True"' 30 || {
  cat "$RIG_OUT/browser-refused.log" >&2 || true
  rig_assert_eq "$(cat "$STATE")" "refused" "refusal_screen_when_sandbox_off: the chrome is told"
}
sleep 2
rig_assert_eq "$(last 's["page_views"]')" 0 "refusal_screen_when_sandbox_off: no page view exists"
rig_assert_eq "$(last 'len(s["state"]["tabs"])')" 0 "no tabs"
rig_assert_eq "$(last 's["check_views"]')" 1 "the window's own check ran and said off (checked(Refuse))"
rig_assert_eq "$(last 's["gate"]')" refused "the gate is shut"
if ever "any(t.get('url') for t in s['state']['tabs'])"; then
  rig_assert_eq "opened" "never" "an address typed during a failed check never opens"
fi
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
