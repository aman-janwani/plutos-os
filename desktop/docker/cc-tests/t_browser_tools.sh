#!/usr/bin/env bash
# CC test: Plutos Browser's tools (Task 45d) in a live labwc session, with
# WebKit's sandbox on. The browser (built with test hooks) is driven through
# its test bus object, org.pikkoos.BrowserTest1 (src/test_hooks.rs): `Call`
# sends a chrome call as the chrome page would, `State` is the last
# browser_state, `Eval` runs a check in the tab, `Views` lists the window's
# web views. A local server (below) serves the pages. The browser gets a home
# of its own, so ~/Downloads and the profile start empty.
#   download_lists_in_downloads        a free name in ~/Downloads, no .part left, names only in the state
#   pdf_opens_in_viewer                a PDF the person opens is downloaded, then handed to the PDF app
#   reader_runs_in_its_own_world       the page's scripts see no Readability
#   reader_never_loads_in_the_chrome_context
#   reader_page_runs_no_script         scripts are off for the article, on again after it
#   find_highlights_and_counts
#   location_asks_then_remembers       asked per exact origin; remembered only when ticked; a mock
#                                      position reaches a remembered site
#   menu_over_the_page_is_not_in_the_page
#   pdf_named_html_is_not_opened       only a real PDF, named .pdf, goes to the PDF app
#   drive_by_download_asks_first       a download no click led to waits, paused, for "<site> wants to download …";
#                                      a form's POST download arrives whole after "Allow"
#   query_says_prompt                  navigator.permissions.query answers "prompt" before any answer
#   permission_follows_the_committed_page
#                                      a page leaving for a remembered site can't ask in its name
#   frame_without_allow_is_refused     a cross-origin frame without allow= gets nothing
#   private_window_remembers_nothing   no "Remember", and nothing written to the profile
#   webrtc_hides_local_addresses       no ICE candidate names this computer's own address
# shellcheck source-path=SCRIPTDIR
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
set -euo pipefail
cd "$(dirname "$0")/../../.."
# This test needs no Plutos labwc patch: Ubuntu's labwc, the plain socket.
unset RIG_LABWC RIG_TRUSTED
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
trap 'bt_down 2>/dev/null || rig_down' EXIT

shell_ui_ready
if [ ! -f "$PIKKO_UI_DIST/apps/browser/popover/index.html" ]; then
  echo "t_browser_tools: the UI build has no browser popover; run desktop/docker/ui-run.sh npm run build:test" >&2
  exit 1
fi
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BIN="$PWD/desktop/target/debug/pikko-browser"

T="$(mktemp -d /tmp/browser-tools.XXXXXX)"
SERVER_PID=""
bt_down() {
  [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null || true
  rig_down
}

fail() {
  echo "FAIL: $*" >&2
  echo "--- browser log (last 60 lines)" >&2
  tail -n 60 "$T/browser.log" >&2 || true
  exit 1
}

# ----- the pages -------------------------------------------------------------
cat >"$T/pages.py" <<'PY'
import http.server, socketserver, sys

PARA = ("Plutos Browser reads this article in a world of its own. " * 12).strip()
ARTICLE = f"""<!doctype html><html><head><meta charset="utf-8"><title>Plutos test article</title>
<script>document.documentElement.dataset.page = "ran";</script></head>
<body><nav><a href="/">Home</a> <a href="/more">More</a></nav>
<article><h1>Plutos test article</h1>
<p>{PARA}</p><p>{PARA}</p>
<p><img src="/missing.png" onerror="document.body.dataset.ran = 'yes'" alt="A picture that is not there"></p>
<script>document.body.dataset.ran = "yes";</script>
<p>{PARA}</p><p>{PARA}</p></article>
<footer>Footer links</footer></body></html>"""
PLAIN = """<!doctype html><html><head><meta charset="utf-8"><title>Plain</title></head>
<body><p>apple banana apple cherry Apple</p><p>Nothing else here.</p></body></html>"""
WHERE = """<!doctype html><html><head><meta charset="utf-8"><title>waiting</title></head><body>
<p>Where are you?</p><script>
navigator.permissions.query({name: "geolocation"}).then((s) => { document.documentElement.dataset.perm = s.state; });
navigator.geolocation.getCurrentPosition(() => { document.title = "located"; }, (e) => { document.title = "error " + e.code; });
</script></body></html>"""
QUERY = """<!doctype html><html><head><meta charset="utf-8"><title>query</title></head><body><script>
navigator.permissions.query({name: "geolocation"}).then((s) => { document.documentElement.dataset.perm = s.state; });
</script></body></html>"""
def go_to(path):
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>leaving</title></head><body>
<script>location.href = "{path}";</script></body></html>"""
def evil(port):
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>evil</title></head><body><script>
location.href = "http://127.0.0.1:{port}/slow";
setTimeout(() => navigator.geolocation.getCurrentPosition(
  () => {{ document.title = "stolen"; }}, (e) => {{ document.title = "error " + e.code; }}), 300);
</script></body></html>"""
def frame_top(port):
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>frame waiting</title></head><body>
<iframe src="http://localhost:{port}/frame-inner"></iframe><script>
addEventListener("message", (e) => {{ document.title = "frame " + e.data; }});
</script></body></html>"""
FRAME_INNER = """<!doctype html><html><head><meta charset="utf-8"></head><body><script>
const r = {};
const done = () => { if (Object.keys(r).length === 3) parent.postMessage(`geo=${r.geo};cam=${r.cam};note=${r.note}`, "*"); };
navigator.geolocation.getCurrentPosition(() => { r.geo = "ok"; done(); }, (e) => { r.geo = e.code; done(); });
if (navigator.mediaDevices) {
  navigator.mediaDevices.getUserMedia({video: true}).then(() => { r.cam = "ok"; done(); }, (e) => { r.cam = e.name; done(); });
} else { r.cam = "none"; done(); }
if (window.Notification) {
  Promise.resolve(Notification.requestPermission()).then((p) => { r.note = p; done(); }, (e) => { r.note = e.name; done(); });
} else { r.note = "none"; done(); }
</script></body></html>"""
NOT_PDF = "<html><body>This is not a PDF.</body></html>"
POST_PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>posting</title></head><body>
<form method="post" action="/post-file"><input name="a" value="1"></form>
<script>document.forms[0].submit();</script></body></html>"""
RTC = """<!doctype html><html><head><meta charset="utf-8"><title>rtc waiting</title></head><body><script>
const out = [];
const report = () => { if (!document.title.startsWith("rtc [")) document.title = "rtc " + JSON.stringify(out); };
if (!window.RTCPeerConnection) { document.title = "rtc unsupported"; } else {
  const pc = new RTCPeerConnection({iceServers: []});
  pc.createDataChannel("x");
  pc.onicecandidate = (e) => { if (e.candidate) { if (e.candidate.candidate) out.push(e.candidate.candidate); } else report(); };
  pc.createOffer().then((o) => pc.setLocalDescription(o));
  setTimeout(report, 5000);
}
</script></body></html>"""
PDF = (b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n"
       b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n")

class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, body, kind, extra=()):
        if isinstance(body, str):
            body = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        p = self.path.split("?")[0]
        port = self.server.server_address[1]
        if p == "/article":
            self.send(ARTICLE, "text/html; charset=utf-8")
        elif p == "/plain":
            self.send(PLAIN, "text/html; charset=utf-8")
        elif p == "/where":
            self.send(WHERE, "text/html; charset=utf-8")
        elif p == "/file":
            self.send("hello notes\n", "text/plain", [("Content-Disposition", 'attachment; filename="notes.txt"')])
        elif p == "/doc.pdf" or p == "/doc2.pdf":
            self.send(PDF, "application/pdf")
        elif p == "/fake.pdf":
            self.send(NOT_PDF, "application/pdf", [("Content-Disposition", 'inline; filename="x.html"')])
        elif p == "/named-html":
            self.send(PDF, "application/pdf", [("Content-Disposition", 'inline; filename="y.html"')])
        elif p == "/query":
            self.send(QUERY, "text/html; charset=utf-8")
        elif p in ("/auto", "/auto2", "/autopdf"):
            target = {"/auto": "/drive", "/auto2": "/drive2", "/autopdf": "/doc2.pdf"}[p]
            self.send(go_to(target), "text/html; charset=utf-8")
        elif p == "/drive":
            self.send("drive-by\n", "text/plain", [("Content-Disposition", 'attachment; filename="drive.txt"')])
        elif p == "/drive2":
            self.send("drive-by\n", "text/plain", [("Content-Disposition", 'attachment; filename="drive2.txt"')])
        elif p == "/evil":
            self.send(evil(port), "text/html; charset=utf-8")
        elif p == "/slow":
            import time
            time.sleep(5)
            self.send("<!doctype html><title>slow page</title><p>Arrived.</p>", "text/html; charset=utf-8")
        elif p == "/frame-top":
            self.send(frame_top(port), "text/html; charset=utf-8")
        elif p == "/frame-inner":
            self.send(FRAME_INNER, "text/html; charset=utf-8")
        elif p == "/post-page":
            self.send(POST_PAGE, "text/html; charset=utf-8")
        elif p == "/rtc":
            self.send(RTC, "text/html; charset=utf-8")
        else:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()

    def do_POST(self):
        size = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(size).decode()
        if self.path == "/post-file":
            self.send("posted " + body + "\n", "text/plain", [("Content-Disposition", 'attachment; filename="posted.txt"')])
        else:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()

class S(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True

s = S(("127.0.0.1", 0), H)
with open(sys.argv[1], "w") as f:
    f.write(str(s.server_address[1]))
s.serve_forever()
PY
python3 -I "$T/pages.py" "$T/port" &
SERVER_PID=$!
rig_wait '[ -s "$T/port" ]' 10 || fail "the page server did not start"
PORT="$(cat "$T/port")"
SITE="http://127.0.0.1:$PORT"

# ----- the browser's own home, and a stand-in for the PDF app ---------------
H="$T/home"
mkdir -p "$H/Downloads" "$H/.local/share/applications" "$H/.config" "$H/.cache"
printf 'old notes\n' >"$H/Downloads/notes.txt"
cat >"$T/fake-viewer.sh" <<SH
#!/bin/sh
printf '%s\n' "\$@" >>"$T/viewer-args"
SH
chmod +x "$T/fake-viewer.sh"
cat >"$H/.local/share/applications/plutos-test-viewer.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Test viewer
Exec=$T/fake-viewer.sh %f
MimeType=application/pdf;
DESKTOP
printf '[Default Applications]\napplication/pdf=plutos-test-viewer.desktop\n' >"$H/.config/mimeapps.list"
SITES="$H/.local/share/pikko/browser/sites.sqlite"

# ----- driving it ------------------------------------------------------------
bt() {
  python3 -I - "$@" <<'PY'
import sys

import dbus

method, args = sys.argv[1], sys.argv[2:]
bus = dbus.SessionBus()
o = bus.get_object("org.pikkoos.Browser", "/org/pikkoos/BrowserTest1")
out = getattr(dbus.Interface(o, "org.pikkoos.BrowserTest1"), method)(*args, timeout=60)
print(str(out))
PY
}
# A Python expression over the state's data `s` (and the views `v`).
st() {
  bt State | python3 -I -c 'import json, sys; e = json.load(sys.stdin); s = e["data"]; print(eval(sys.argv[1]))' "$1"
}
views() {
  bt Views | python3 -I -c 'import json, sys; v = json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"
}
call() {
  local reply
  reply="$(bt Call "{\"id\":1,\"body\":$1}")"
  case "$reply" in *'"err"'*) [ "$(python3 -I -c 'import json,sys; print(json.loads(sys.argv[1]).get("err"))' "$reply")" = None ] || fail "call $1: $reply" ;; esac
}
ev() { bt Eval "$1" "$2"; }
go() {
  call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$1\"}}"
  rig_wait "[ \"\$(st 's[\"tabs\"][0][\"url\"] == \"$1\" and not s[\"tabs\"][0][\"loading\"]')\" = True ]" 30 || fail "$1 did not load"
}
menu() { call "{\"call\":\"browser_menu\",\"args\":{\"item\":\"$1\"}}"; }

# The rig has no location service: a test-hooks position stands in (Chennai).
export PIKKO_BROWSER_TEST_POSITION="13.08,80.27"
start_browser() { # HOME [ARG…]
  local home="$1"
  shift
  rig_spawn env HOME="$home" XDG_DATA_HOME="$home/.local/share" XDG_CONFIG_HOME="$home/.config" \
    XDG_CACHE_HOME="$home/.cache" "$BIN" "$@" >>"$T/browser.log" 2>&1
  BROWSER_PID="$RIG_LAST_PID"
}
viewer_calls() { [ -f "$T/viewer-args" ] && wc -l <"$T/viewer-args" | tr -d ' ' || echo 0; }

rig_up
start_browser "$H"
rig_wait 'rig_bus_has session org.pikkoos.Browser && [ -n "$(bt State)" ]' 60 || fail "the browser did not start"
# A new window's one tab shows nothing yet (its address is "", Task 45b's
# rule: about:blank is never shown as an address).
rig_wait '[ "$(st "len(s[\"tabs\"]) == 1 and s[\"tabs\"][0][\"url\"] == \"\"")" = True ]' 30 || fail "no first tab"

# ----- menu_over_the_page_is_not_in_the_page ---------------------------------
go "$SITE/plain"
before="$(ev '' 'document.documentElement.outerHTML.length + ":" + document.querySelectorAll("*").length')"
menu show
rig_wait '[ "$(st "s[\"tools\"][\"popover\"]")" = menu ]' 10 || fail "the menu did not open"
rig_wait '[ "$(views "[x[\"visible\"] for x in v if x[\"role\"] == \"popover\"]")" = "[True]" ]' 20 ||
  fail "no popover view shows: $(bt Views)"
rig_assert_eq "$(views '[x["context"] for x in v if x["role"] == "popover"][0]')" chrome "the popover is in the chrome's context"
rig_assert_eq "$(views '[x["uri"] for x in v if x["role"] == "popover"][0]')" "pikko://app/browser/popover/index.html" "the popover's page"
rig_assert_eq "$(views '[x["context"] for x in v if x["role"] == "page"][0]')" page "the page is in its own context"
# It lies over the page area, and the page never changed.
over='p = [x for x in v if x["role"] == "page"][0]; q = [x for x in v if x["role"] == "popover"][0]
print(q["y"] >= p["y"] and q["x"] >= p["x"] and q["x"] + q["w"] <= p["x"] + p["w"] + 1 and q["y"] + q["h"] <= p["y"] + p["h"] + 1)'
rig_assert_eq "$(bt Views | python3 -I -c "import json, sys; v = json.load(sys.stdin)
$over")" True "the popover lies over the page"
after="$(ev '' 'document.documentElement.outerHTML.length + ":" + document.querySelectorAll("*").length')"
rig_assert_eq "$after" "$before" "the menu put nothing into the page"
rig_assert_eq "$(ev '' 'document.querySelector("[role=menu]") === null')" true "no menu in the page"
menu close
rig_wait '[ "$(st "s[\"tools\"][\"popover\"]")" = None ]' 10 || fail "the menu did not close"
rig_assert_eq "$(views '[x["visible"] for x in v if x["role"] == "popover"]')" "[False]" "the popover is hidden"
echo "PASS menu_over_the_page_is_not_in_the_page"

# ----- find_highlights_and_counts --------------------------------------------
menu find
rig_wait '[ "$(st "s[\"tools\"][\"find\"] is not None")" = True ]' 10 || fail "no find bar"
call '{"call":"browser_find","args":{"text":"apple","backwards":false}}'
rig_wait '[ "$(st "(s[\"tools\"][\"find\"][\"count\"], s[\"tools\"][\"find\"][\"found\"])")" = "(3, True)" ]' 10 ||
  fail "find counted $(st 's["tools"]["find"]')"
# WebKit selects the match it shows (its highlight is drawn by the browser).
rig_assert_eq "$(ev '' 'window.getSelection().toString().toLowerCase()')" '"apple"' "the match is selected"
call '{"call":"browser_find","args":{"text":"durian","backwards":false}}'
rig_wait '[ "$(st "(s[\"tools\"][\"find\"][\"count\"], s[\"tools\"][\"find\"][\"found\"])")" = "(0, False)" ]' 10 ||
  fail "a missing word: $(st 's["tools"]["find"]')"
call '{"call":"browser_find","args":{"text":"","backwards":false}}'
rig_wait '[ "$(st "s[\"tools\"][\"find\"]")" = None ]' 10 || fail "the find bar did not close"
echo "PASS find_highlights_and_counts"

# ----- download_lists_in_downloads -------------------------------------------
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/file\"}}"
rig_wait '[ "$(st "[(d[\"name\"], d[\"state\"]) for d in s[\"tools\"][\"downloads\"]]")" = "[('"'"'notes (1).txt'"'"', '"'"'done'"'"')]" ]' 30 ||
  fail "downloads: $(st 's["tools"]["downloads"]')"
rig_assert_eq "$(cat "$H/Downloads/notes (1).txt")" "hello notes" "the download's bytes"
rig_assert_eq "$(cat "$H/Downloads/notes.txt")" "old notes" "the file already there is untouched"
[ -z "$(find "$H/Downloads" -name '*.part' -o -name '*.wkdownload')" ] || fail "a working file was left: $(ls -la "$H/Downloads")"
[ ! -x "$H/Downloads/notes (1).txt" ] || fail "a download is executable"
state_json="$(bt State)"
case "$state_json" in *"$H"* | *"/Downloads"*) fail "a path reached the chrome: $state_json" ;; esac
rig_assert_eq "$(st 's["tabs"][0]["url"]')" "$SITE/plain" "a download leaves the page where it was"
echo "PASS download_lists_in_downloads"

# ----- pdf_opens_in_viewer ----------------------------------------------------
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/doc.pdf\"}}"
rig_wait '[ -s "$T/viewer-args" ]' 30 || fail "the PDF app was not started: $(st 's["tools"]["downloads"]')"
rig_assert_eq "$(cat "$T/viewer-args")" "$H/Downloads/doc.pdf" "the PDF app got the downloaded file"
rig_assert_eq "$(head -c 8 "$H/Downloads/doc.pdf")" "%PDF-1.4" "the PDF's bytes"
rig_assert_eq "$(st '[d["name"] for d in s["tools"]["downloads"] if d["state"] == "done"]')" "['notes (1).txt', 'doc.pdf']" "both in the list"
echo "PASS pdf_opens_in_viewer"

# ----- pdf_named_html_is_not_opened -------------------------------------------
# A server says application/pdf but names the file x.html and sends HTML: it
# is kept as x.pdf and never opened.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/fake.pdf\"}}"
rig_wait '[ "$(st "[d[\"state\"] for d in s[\"tools\"][\"downloads\"] if d[\"name\"] == \"x.pdf\"]")" = "['"'"'done'"'"']" ]' 30 ||
  fail "fake PDF: $(st 's["tools"]["downloads"]')"
rig_assert_eq "$(st '[d["note"] for d in s["tools"]["downloads"] if d["name"] == "x.pdf"][0]')" "Not opened: this isn't a PDF file." "says why"
[ ! -e "$H/Downloads/x.html" ] || fail "the server's name was used"
sleep 1
rig_assert_eq "$(viewer_calls)" 1 "the fake PDF was not opened"
# A real PDF named y.html is kept as y.pdf and goes to the PDF app.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/named-html\"}}"
rig_wait '[ "$(viewer_calls)" = 2 ]' 30 || fail "the real PDF was not opened: $(st 's["tools"]["downloads"]')"
rig_assert_eq "$(tail -n 1 "$T/viewer-args")" "$H/Downloads/y.pdf" "opened as y.pdf"
echo "PASS pdf_named_html_is_not_opened"

# ----- drive_by_download_asks_first -------------------------------------------
# The person opens /auto; the page itself moves on to a download nobody clicked.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/auto\"}}"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to download drive.txt." ]' 20 ||
  fail "no download question: $(st 's["tools"]["ask"]')"
rig_assert_eq "$(st 's["tools"]["ask"]["can_remember"]')" False "a download question has no Remember"
[ ! -e "$H/Downloads/drive.txt" ] && [ -z "$(find "$H/Downloads" -name 'drive*')" ] || fail "downloaded before the answer"
call '{"call":"browser_permission","args":{"allow":true,"remember":false}}'
rig_wait '[ "$(cat "$H/Downloads/drive.txt" 2>/dev/null)" = drive-by ]' 30 || fail "the allowed download did not arrive"
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/auto2\"}}"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to download drive2.txt." ]' 20 || fail "no second question"
call '{"call":"browser_permission","args":{"allow":false,"remember":false}}'
# A PDF no click led to is not opened, nor kept, when refused.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/autopdf\"}}"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to download doc2.pdf." ]' 20 || fail "no PDF question"
call '{"call":"browser_permission","args":{"allow":false,"remember":false}}'
sleep 2
[ -z "$(find "$H/Downloads" -name 'drive2*' -o -name 'doc2*')" ] || fail "a refused download arrived: $(ls "$H/Downloads")"
rig_assert_eq "$(viewer_calls)" 2 "a PDF nobody clicked was not opened"
# A form's POST that answers with a file: "Allow" lets WebKit's own download
# go on, so the posted form is not sent again and the file is whole.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/post-page\"}}"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to download posted.txt." ]' 20 ||
  fail "no question for the POST download: $(st 's["tools"]["ask"]')"
call '{"call":"browser_permission","args":{"allow":true,"remember":false}}'
rig_wait '[ "$(cat "$H/Downloads/posted.txt" 2>/dev/null)" = "posted a=1" ]' 30 ||
  fail "the POST download did not arrive whole: $(cat "$H/Downloads/posted.txt" 2>/dev/null)"
# A question still open when the tab moves on is dropped, its download cancelled.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"$SITE/auto2\"}}"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to download drive2.txt." ]' 20 || fail "no question to drop"
go "$SITE/plain"
rig_wait '[ "$(st "s[\"tools\"][\"ask\"]")" = None ]' 10 || fail "the question outlived the page"
sleep 1
[ -z "$(find "$H/Downloads" -name 'drive2*')" ] || fail "a dropped download arrived"
echo "PASS drive_by_download_asks_first"

# ----- reader_runs_in_its_own_world -------------------------------------------
go "$SITE/article"
rig_assert_eq "$(ev '' 'document.documentElement.dataset.page')" '"ran"' "the page's own script ran"
rig_assert_eq "$(bt ReaderParse)" '{"title":"Plutos test article"}' "Readability read the article"
rig_assert_eq "$(ev '' 'typeof Readability')" '"undefined"' "the page's world has no Readability"
rig_assert_eq "$(ev '' 'Object.keys(window).filter((k) => /readab/i.test(k)).length')" 0 "no Readability global in the page"
echo "t_browser_tools: in the reader world after the read, typeof Readability is $(ev plutos-reader 'typeof Readability')"
echo "PASS reader_runs_in_its_own_world"

# ----- reader_page_runs_no_script ---------------------------------------------
menu reader
rig_wait '[ "$(st "s[\"tools\"][\"reader\"] and not s[\"tabs\"][0][\"loading\"]")" = True ]' 20 || fail "no reader view"
rig_assert_eq "$(st 's["tabs"][0]["url"]')" "$SITE/article" "the tab keeps its address"
rig_assert_eq "$(views '[x["scripts"] for x in v if x["role"] == "page"][0]')" False "the page's scripts are off for the article"
rig_assert_eq "$(ev '' 'document.querySelector("meta[http-equiv=Content-Security-Policy]") !== null')" true "the article's policy"
sleep 1
rig_assert_eq "$(ev '' 'document.body.dataset.ran ?? null')" null "no script ran in the article"
rig_assert_eq "$(ev '' 'document.documentElement.dataset.page ?? null')" null "the page's script is not in the article"
echo "PASS reader_page_runs_no_script"

# ----- reader_never_loads_in_the_chrome_context -------------------------------
rig_assert_eq "$(views '[(x["context"], x["uri"]) for x in v if x["role"] == "page"][0]')" "('page', '$SITE/article')" "the article is in the tab's own view"
rig_assert_eq "$(views '[x["uri"] for x in v if x["role"] == "chrome"][0]')" "pikko://app/browser/index.html" "the chrome is unchanged"
rig_assert_eq "$(views 'all(x["uri"].startswith("pikko://app/browser/") for x in v if x["role"] != "page")')" True "no chrome view holds the article"
# Scripts are on again with the next navigation.
go "$SITE/article"
rig_wait '[ "$(st "s[\"tools\"][\"reader\"]")" = False ]' 10 || fail "reader view stayed on"
rig_assert_eq "$(views '[x["scripts"] for x in v if x["role"] == "page"][0]')" True "scripts are on again"
rig_assert_eq "$(ev '' 'document.documentElement.dataset.page')" '"ran"' "scripts run again after reader view"
echo "PASS reader_never_loads_in_the_chrome_context"

# ----- query_says_prompt ------------------------------------------------------
go "$SITE/query"
rig_wait '[ "$(ev "" "document.documentElement.dataset.perm ?? null")" != null ]' 10 || fail "the query never answered"
grep 'permission query' "$T/browser.log" | tail -n 3 >&2 || echo "t_browser_tools: the browser's query handler never ran" >&2
rig_assert_eq "$(ev '' 'document.documentElement.dataset.perm')" '"prompt"' "a site never answered is told prompt"
echo "PASS query_says_prompt"

# ----- location_asks_then_remembers -------------------------------------------
go "$SITE/where"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to know your location." ]' 20 ||
  fail "no question: $(st 's["tools"]["ask"]')"
echo "t_browser_tools: navigator.permissions.query says $(ev '' 'document.documentElement.dataset.perm ?? null') while the question is open"
rig_assert_eq "$(st 's["tabs"][0]["title"]')" waiting "nothing was answered before the person"
call '{"call":"browser_permission","args":{"allow":true,"remember":true}}'
rig_wait '[ "$(st "s[\"tools\"][\"ask\"]")" = None ]' 10 || fail "the bar stayed"
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" = located ]' 10 || fail "the allowed site got no position: $(st 's["tabs"][0]["title"]')"
rig_assert_eq "$(python3 -I -c 'import sqlite3, sys; print(sqlite3.connect(sys.argv[1]).execute("select origin, kind, allow from permissions").fetchall())' "$SITES")" \
  "[('http://127.0.0.1:$PORT', 'location', 1)]" "remembered for the exact origin"
# The next visit is not asked, and the site sees the answer.
go "$SITE/where"
sleep 2
echo "t_browser_tools: navigator.permissions.query says $(ev '' 'document.documentElement.dataset.perm ?? null') on the next visit"
rig_assert_eq "$(st 's["tools"]["ask"]')" None "a remembered site is not asked again"
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" = located ]' 10 || fail "the remembered answer did not reach the site: $(st 's["tabs"][0]["title"]')"
# The same server under another name is another site: asked again. Not
# remembered: nothing is kept.
go "http://localhost:$PORT/where"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://localhost:$PORT wants to know your location." ]' 20 ||
  fail "another origin was not asked: $(st 's["tools"]["ask"]')"
call '{"call":"browser_permission","args":{"allow":false,"remember":false}}'
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" = "error 1" ]' 10 || fail "the refusal did not reach the site"
rig_assert_eq "$(python3 -I -c 'import sqlite3, sys; print(sqlite3.connect(sys.argv[1]).execute("select count(*) from permissions").fetchone()[0])' "$SITES")" 1 "an answer not ticked is not kept"
echo "PASS location_asks_then_remembers"

# ----- permission_follows_the_committed_page ----------------------------------
# A page on localhost leaves for 127.0.0.1 (location remembered as allowed),
# whose answer takes five seconds, and asks for the location meanwhile, from
# its own document. It is refused, and nobody is asked in 127.0.0.1's name.
call "{\"call\":\"browser_navigate\",\"args\":{\"input\":\"http://localhost:$PORT/evil\"}}"
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" = "error 1" ]' 5 || fail "the leaving page was not refused: $(st 's["tabs"][0]["title"]')"
rig_assert_eq "$(st 's["tools"]["ask"]')" None "nothing was asked in another site's name"
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" = "slow page" ]' 20 || fail "the slow page never came"
echo "PASS permission_follows_the_committed_page"

# ----- frame_without_allow_is_refused -----------------------------------------
# 127.0.0.1 may know the location (remembered); a frame from localhost inside
# it, given no allow=, gets neither the location, the camera nor notifications.
go "$SITE/frame-top"
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" != "frame waiting" ]' 20 || fail "the frame never answered"
title="$(st 's["tabs"][0]["title"]')"
echo "t_browser_tools: the frame got: $title"
rig_assert_eq "$title" "frame geo=1;cam=NotAllowedError;note=denied" "a frame without allow= gets nothing"
rig_assert_eq "$(st 's["tools"]["ask"]')" None "nothing was asked for the frame"
echo "PASS frame_without_allow_is_refused"

# ----- webrtc_hides_local_addresses ------------------------------------------
go "$SITE/rtc"
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" != "rtc waiting" ]' 15 || fail "the WebRTC page never answered"
rtc="$(st 's["tabs"][0]["title"]')"
grep 'pikko-browser: feature' "$T/browser.log" | sort -u >&2 || echo "t_browser_tools: no mDNS feature found in this WebKit" >&2
echo "t_browser_tools: $rtc"
if [ "$rtc" = "rtc unsupported" ]; then
  # Ubuntu's WebKitGTK is built without WebRTC: a page has no
  # RTCPeerConnection, so there are no candidates and no address to leak.
  echo "t_browser_tools: this WebKit has no WebRTC (no RTCPeerConnection): nothing to leak"
  rtc="rtc []"
fi
python3 -I -c '
import ipaddress, json, sys
found = json.loads(sys.argv[1][len("rtc "):])
for c in found:
    parts = c.split()
    addr = parts[4] if len(parts) > 4 else ""
    try:
        ipaddress.ip_address(addr)
    except ValueError:
        continue  # a .local name, not an address
    sys.exit(1)
print(f"t_browser_tools: {len(found)} candidates, no local address")
' "$rtc" || fail "a candidate names this computer's address: $rtc"
echo "PASS webrtc_hides_local_addresses"

# ----- private_window_remembers_nothing ---------------------------------------
kill "$BROWSER_PID"
rig_wait '! rig_bus_has session org.pikkoos.Browser' 20 || fail "the browser did not stop"
P="$T/private-home"
mkdir -p "$P/.local/share" "$P/.config" "$P/.cache"
start_browser "$P" --private-window
rig_wait 'rig_bus_has session org.pikkoos.Browser && [ -n "$(bt State)" ]' 60 || fail "the private browser did not start"
go "$SITE/where"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\")")" = "http://127.0.0.1:$PORT wants to know your location." ]' 20 ||
  fail "no question in the private window: $(st 's["tools"]["ask"]')"
rig_assert_eq "$(st 's["tools"]["ask"]["can_remember"]')" False "no Remember in a private window"
# Even a call that asks to remember keeps nothing.
call '{"call":"browser_permission","args":{"allow":true,"remember":true}}'
rig_wait '[ "$(st "s[\"tabs\"][0][\"title\"]")" = located ]' 10 || fail "the private answer did not reach the site"
menu zoom_in
rig_wait '[ "$(st "s[\"tools\"][\"zoom\"]")" = 1.1 ]' 10 || fail "no zoom in the private window"
go "$SITE/where"
rig_wait '[ "$(st "(s[\"tools\"][\"ask\"] or {}).get(\"text\") is not None")" = True ]' 20 || fail "the private window remembered the answer"
[ -z "$(find "$P" -name 'sites.sqlite*')" ] || fail "the private window wrote $(find "$P" -name 'sites.sqlite*')"
echo "PASS private_window_remembers_nothing"

echo "ALL BROWSER TOOLS TESTS PASSED"
