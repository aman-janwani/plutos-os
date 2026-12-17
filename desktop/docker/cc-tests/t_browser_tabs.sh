#!/usr/bin/env bash
# Plutos Browser (Task 45c): tabs come back after a crash, typing in the address
# bar sends nothing, a link with a target opens a tab, and a replaced WebKitGTK
# shows the restart bar. The browser is driven through its test-hooks control
# folder (PIKKO_BROWSER_TEST_CONTROL): each NNNN.json there is one call, as the
# chrome would send it, and the browser writes NNNN.reply and state.json.
#   crash_restores_tabs
#   suggestions_never_leave_the_computer
#   link_with_target_opens_a_tab_not_a_window
#   library_change_shows_restart_bar
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-btabs.XXXXXX)"
trap 'rc=$?; [ "$rc" -eq 0 ] || { echo "--- browser log"; tail -n 60 "$TMP/browser.log" >&2 || true; echo "--- state"; cat "$TMP/ctl/state.json" >&2 || true; }; rig_down; rm -rf "$TMP"' EXIT
: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"

cargo build --quiet --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BROWSER="$PWD/desktop/target/debug/pikko-browser"

CTL="$TMP/ctl"
LIB="$TMP/lib/libwebkitgtk-6.0.so.4"
mkdir -p "$CTL" "$TMP/lib" "$TMP/pages" "$TMP/home"
printf 'old' >"$LIB"
export HOME="$TMP/home" XDG_DATA_HOME="$TMP/home/.local/share" XDG_CACHE_HOME="$TMP/home/.cache"
SESSION="$XDG_DATA_HOME/pikko/browser/session.json"

for n in one two three child; do
  printf '<!doctype html><title>Page %s</title><p>%s</p>\n' "$n" "$n" >"$TMP/pages/$n.html"
done
printf '<!doctype html><title>Opener</title><a id="a" href="/child.html" target="_blank">Open the child</a>\n' >"$TMP/pages/opener.html"

# One small server: pages from a folder, or (--proxy) a proxy that answers
# nothing and counts every request it sees into a file.
cat >"$TMP/serve.py" <<'PY'
import http.server, os, sys, threading
mode, root, portfile = sys.argv[1], sys.argv[2], sys.argv[3]
lock = threading.Lock()
class Pages(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=root, **k)
    def log_message(self, *a):
        pass
class Proxy(http.server.BaseHTTPRequestHandler):
    def count(self):
        with lock:
            n = int(open(root).read() or 0) + 1
            open(root, "w").write(str(n))
        self.send_error(502)
    do_GET = do_POST = do_HEAD = do_CONNECT = do_OPTIONS = count
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages if mode == "pages" else Proxy)
open(portfile, "w").write(str(s.server_address[1]))
s.serve_forever()
PY
echo 0 >"$TMP/proxy.count"

rig_up
rig_spawn python3 "$TMP/serve.py" pages "$TMP/pages" "$TMP/pages.port"
rig_spawn python3 "$TMP/serve.py" proxy "$TMP/proxy.count" "$TMP/proxy.port"
rig_wait '[ -s "$TMP/pages.port" ] && [ -s "$TMP/proxy.port" ]' 10 || { echo "the servers did not start" >&2; exit 1; }
BASE="http://127.0.0.1:$(cat "$TMP/pages.port")"
PROXY="http://127.0.0.1:$(cat "$TMP/proxy.port")"

SEQ=0
BROWSER_PID=""
# Each test after the first starts from an empty profile, so it never waits
# on the tabs an earlier test left behind.
fresh_profile() { rm -rf "$XDG_DATA_HOME/pikko/browser" "$XDG_CACHE_HOME/pikko/browser"; }
start_browser() { # [proxy]
  rm -f "$CTL/state.json"
  rig_spawn env PIKKO_BROWSER_TEST_CONTROL="$CTL" PIKKO_BROWSER_TEST_LIBRARY="$LIB" \
    PIKKO_BROWSER_TEST_POLL_MS=200 ${1:+PIKKO_BROWSER_TEST_PROXY="$1"} \
    "$BROWSER" >>"$TMP/browser.log" 2>&1
  BROWSER_PID=$RIG_LAST_PID
  rig_wait '[ -f "$CTL/state.json" ]' 60 || { echo "the browser did not start" >&2; exit 1; }
}
stop_browser() {
  kill "$BROWSER_PID" 2>/dev/null || true
  wait "$BROWSER_PID" 2>/dev/null || true
}
call() { # JSON → the reply's JSON
  # The count lives in a file: call runs in a subshell ($(...)).
  SEQ=$(($(cat "$TMP/seq" 2>/dev/null || echo 0) + 1))
  echo "$SEQ" >"$TMP/seq"
  local f
  f="$(printf '%s/%04d' "$CTL" "$SEQ")"
  printf '%s' "$1" >"$f.tmp"
  mv "$f.tmp" "$f.json"
  rig_wait '[ -f "$f.reply" ]' 20 || { echo "no reply to $1" >&2; exit 1; }
  cat "$f.reply"
}
ok() { # JSON: the call must succeed
  local r
  r="$(call "$1")"
  [ "$(jq -r '.err' <<<"$r")" = null ] || { echo "refused: $1: $r" >&2; exit 1; }
  jq -c '.ok' <<<"$r"
}
state() { jq -r "$1" "$CTL/state.json"; }
navigate() { ok "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$1\"}}" >/dev/null; }
new_tab() { ok '{"call":"browser_tab","args":{"op":{"op":"new"}}}' >/dev/null; }
front_title() { jq -r '.front as $f | .tabs[] | select(.id == $f) | .title' "$CTL/state.json"; }
wait_front_title() { rig_wait "[ \"\$(front_title)\" = \"$1\" ]" 20 || { echo "the front tab never showed '$1' (it shows '$(front_title)')" >&2; exit 1; }; }

# ---- crash_restores_tabs
start_browser
rig_assert_eq "$(state '.windows')" 1 "one window"
navigate "$BASE/one.html"
wait_front_title "Page one"
navigate "$BASE/two.html"
wait_front_title "Page two"
new_tab
navigate "$BASE/three.html"
wait_front_title "Page three"
new_tab
navigate "$BASE/child.html"
wait_front_title "Page child"
SECOND="$(state '.tabs[1].id')"
ok "{\"call\":\"browser_tab\",\"args\":{\"op\":{\"op\":\"switch\",\"id\":$SECOND}}}" >/dev/null
rig_assert_eq "$(state '.tabs | length')" 3 "three tabs"
rig_assert_eq "$(state '[.tabs[0].back[]] | join(" ")')" "$BASE/one.html" "the first tab's back list"
shape() { jq -c '.front as $f | {urls: [.tabs[].url], back: [.tabs[].back], front: ([.tabs[].id] | index($f))}' "$CTL/state.json"; }
rig_assert_eq "$(state '.front')" "$SECOND" "the second tab is in front"
want="$(shape)"
# The session file is written on every tab change; wait for the last one.
rig_wait '[ "$(jq -r ".windows[0].front" "$SESSION")" = 1 ] && [ "$(jq -r ".windows[0].tabs | length" "$SESSION")" = 3 ]' 10 \
  || { echo "session.json never caught up" >&2; exit 1; }
kill -9 "$BROWSER_PID"
wait "$BROWSER_PID" 2>/dev/null || true
start_browser
rig_wait '[ "$(state ".tabs | length")" = 3 ]' 20 || { echo "the tabs did not come back" >&2; exit 1; }
rig_assert_eq "$(shape)" "$want" "same tabs, front tab and back lists after kill -9"
wait_front_title "Page three"
stop_browser

# ---- suggestions_never_leave_the_computer
fresh_profile
start_browser "$PROXY"
# The proxy is really in use: a page load goes through it.
navigate "http://proxy-check.invalid/"
rig_wait '[ "$(cat "$TMP/proxy.count")" -ge 1 ]' 20 || { echo "the page session does not use the test proxy" >&2; exit 1; }
sleep 1
before="$(cat "$TMP/proxy.count")"
text=""
for letter in p l u t o s o r b i; do
  text="$text$letter"
  r="$(ok "{\"call\":\"browser_suggest\",\"args\":{\"text\":\"$text\"}}")"
  jq -e 'type == "array"' <<<"$r" >/dev/null || { echo "browser_suggest answered $r" >&2; exit 1; }
done
sleep 2
rig_assert_eq "$(cat "$TMP/proxy.count")" "$before" "no request while ten letters were typed"
stop_browser

# ---- link_with_target_opens_a_tab_not_a_window
fresh_profile
start_browser
navigate "$BASE/opener.html"
wait_front_title "Opener"
n="$(state '.tabs | length')"
OPENER="$(state '.front')"
at="$(state "[.tabs[].id] | index($OPENER)")"
ok '{"test":"click","id":"a"}' >/dev/null
rig_wait "[ \"\$(state '.tabs | length')\" = $((n + 1)) ]" 20 || { echo "no tab was opened" >&2; exit 1; }
rig_wait "[ \"\$(state '.tabs[$((at + 1))].url')\" = \"$BASE/child.html\" ]" 20 \
  || { echo "the new tab is not right after its opener: $(state '[.tabs[].url]')" >&2; exit 1; }
rig_assert_eq "$(state '.windows')" 1 "still one window"
stop_browser

# ---- library_change_shows_restart_bar
fresh_profile
start_browser
rig_assert_eq "$(state '.restart')" false "no restart bar at first"
printf 'new' >"$LIB.dpkg-new"
mv "$LIB.dpkg-new" "$LIB"
rig_wait '[ "$(state ".restart")" = true ]' 10 || { echo "the restart bar never showed" >&2; exit 1; }
stop_browser

echo "t_browser_tabs ok"
