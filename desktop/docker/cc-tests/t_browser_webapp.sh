#!/usr/bin/env bash
# A ready-made web app (`pikko-browser --web-app ID`): a well-known website in
# a window of its own on Plutos Browser's engine, in a live rig session with
# the test-hooks build. A local server stands in for the site
# (PIKKO_BROWSER_TEST_HOME, 127.0.0.1), and localhost on the same port for
# another site.
#   its_own_program          its bus name and its folders are its own; the
#                            browser's are never made
#   opens_on_its_site        the window opens on the site at once: no empty
#                            tab, no search-engine question
#   a_second_launch_is_the_same_window
#   no_browser_calls         an address, a new tab, a bookmark and a private
#                            window are refused by the host, whatever the
#                            chrome sends
#   a_link_out_opens_in_the_web_browser  a clicked link to another site goes
#                            to Firefox with its address alone, and the app
#                            stays where it was; one with a target leaves no
#                            empty tab behind
#   a_form_out_stays         a sign-in that passes through another site stays,
#                            and the state names that site
#   a_notification_is_the_apps_own  once the site is allowed: sent under the
#                            app's desktop id, with the page's words; a click
#                            on it reaches the page
#   the_sign_in_stays        a cookie is there after the app closed and opened
#                            again, and no other web app has it
#   an_unknown_name_opens_nothing
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh

T="$(mktemp -d /tmp/cc-browser-webapp.XXXXXX)"
APP_PID=""
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$T"' EXIT
diagnostics() {
  for f in app.log requests notes; do
    echo "--- $f" >&2
    tail -n 30 "$T/$f" >&2 2>/dev/null || true
  done
}
fail() { echo "FAIL: $*" >&2; exit 1; }

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
shell_ui_ready
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --locked --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BIN="$PWD/desktop/target/debug/pikko-browser"
ID=org.pikkoos.WebApp.GitHub

# ----- the site ---------------------------------------------------------------
cat >"$T/server.py" <<'PY'
import sys, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG = sys.argv[1]

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def page(self, title, body):
        port = self.server.server_address[1]
        with open(LOG, "a") as f:
            f.write(f"{self.command} {self.headers.get('Host')} {self.path} [{self.headers.get('Cookie', '')}]\n")
        data = f"<!doctype html><title>{title}</title>{body.replace('OTHER', f'http://localhost:{port}')}".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        if self.path == "/sign-in":
            self.send_header("Set-Cookie", "signed-in=yes; Path=/; Max-Age=86400")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/link":
            self.page("link", '<a href="OTHER/away?x=1" autofocus>away</a>')
        elif path == "/target":
            self.page("target", '<a href="OTHER/away?x=2" target="_blank" autofocus>away</a>')
        elif path == "/form":
            self.page("form", '<form method="post" action="OTHER/saml"><button autofocus>Sign in</button></form>')
        elif path == "/notify":
            self.page("notify", """<button autofocus onclick="Notification.requestPermission().then((p) => {
              document.title = p;
              const n = new Notification('New message', { body: 'From Asha <b>now</b>' });
              n.onclick = () => { document.title = 'clicked'; };
            })">Allow</button>""")
        else:
            self.page(path.strip("/") or "home", "<p>page</p>")

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        self.page("saml", "<p>a company's sign-in</p>")

s = ThreadingHTTPServer(("0.0.0.0", 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
PY

# A notification service: it writes down what it is sent and presses the
# default action when $T/press appears.
cat >"$T/notes.py" <<'PY'
import json, os, sys
import dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

OUT, PRESS = sys.argv[1], sys.argv[2]
DBusGMainLoop(set_as_default=True)
I = "org.freedesktop.Notifications"

class N(dbus.service.Object):
    last = 0

    @dbus.service.method(I, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, summary, body, actions, hints, timeout):
        N.last += 1
        with open(OUT, "a") as f:
            f.write(json.dumps({"summary": str(summary), "body": str(body), "actions": [str(a) for a in actions],
                                "desktop_entry": str(hints.get("desktop-entry", ""))}) + "\n")
        return dbus.UInt32(N.last)

    @dbus.service.method(I, in_signature="u")
    def CloseNotification(self, id):
        pass

    @dbus.service.method(I, out_signature="as")
    def GetCapabilities(self):
        return ["actions", "body"]

    @dbus.service.method(I, out_signature="ssss")
    def GetServerInformation(self):
        return ("rig", "plutos", "1", "1.2")

    @dbus.service.signal(I, signature="us")
    def ActionInvoked(self, id, key):
        pass

bus = dbus.SessionBus()
name = dbus.service.BusName(I, bus)
n = N(bus, "/org/freedesktop/Notifications")

def press():
    if os.path.exists(PRESS):
        os.remove(PRESS)
        n.ActionInvoked(dbus.UInt32(N.last), "default")
    return True

GLib.timeout_add(100, press)
GLib.MainLoop().run()
PY

# ----- driving it --------------------------------------------------------------
bt() { # METHOD [ARG…], on the app's own bus name
  python3 -I - "$NAME" "$@" <<'PY'
import sys

import dbus

name, method, args = sys.argv[1], sys.argv[2], sys.argv[3:]
o = dbus.SessionBus().get_object(name, "/org/pikkoos/BrowserTest1")
print(str(getattr(dbus.Interface(o, "org.pikkoos.BrowserTest1"), method)(*args, timeout=60)))
PY
}
st() { # a Python expression over the state `s` and its front tab `t`
  bt State | python3 -I -c 'import json, sys
s = json.load(sys.stdin)["data"]
t = next((x for x in s["tabs"] if x["id"] == s["front"]), None)
print(eval(sys.argv[1]))' "$1"
}
call() { bt Call "{\"id\":1,\"body\":$1}"; }
refused() { case "$(call "$1")" in *"I didn't understand that request."*) ;; *) fail "$1 was taken" ;; esac; }
at() { # PATH: the front page is there, loaded
  rig_wait "[ \"\$(st 't[\"url\"] == \"$1\" and not t[\"loading\"]')\" = True ]" 30 || fail "not at $1: $(st 't')"
}
visit() { bt Eval '' "location.href = '$1'" >/dev/null; at "$1"; }
start() { # APP HOME
  NAME="$1"
  rig_spawn env PATH="$T/bin:$PATH" PIKKO_BROWSER_TEST_HOME="$2" "$BIN" --web-app "$3" >>"$T/app.log" 2>&1
  APP_PID="$RIG_LAST_PID"
  rig_wait 'rig_bus_has session "$NAME" && [ -n "$(bt State)" ]' 60 || fail "$NAME did not start"
}
stop() {
  kill "$APP_PID" 2>/dev/null || true
  rig_wait '! rig_bus_has session "$NAME"' 20 || fail "$NAME did not stop"
}

mkdir -p "$T/bin"
cat >"$T/bin/firefox" <<SH
#!/bin/sh
printf '%s\n' "\$*" >>"$T/firefox"
SH
chmod +x "$T/bin/firefox"

export XDG_DATA_HOME="$T/data" XDG_CACHE_HOME="$T/cache"
rig_up
mkdir -p "$XDG_RUNTIME_DIR/pikko"
echo "WAYLAND_DISPLAY=wayland-7" >"$XDG_RUNTIME_DIR/pikko/apps.env" # as pikko-session-start writes it
rig_mock_systemd
rig_mock_systemd_units
rig_spawn python3 -I "$T/server.py" "$T/requests" >"$T/port"
rig_wait '[ -s "$T/port" ]' 10
SITE="http://127.0.0.1:$(cat "$T/port")"
OTHER="http://localhost:$(cat "$T/port")"
rig_spawn python3 -I "$T/notes.py" "$T/notes" "$T/press" >>"$T/app.log" 2>&1
rig_wait 'rig_bus_has session org.freedesktop.Notifications' 10

start "$ID" "$SITE/" github
at "$SITE/"
rig_assert_eq "$(st 's["web_app"]["name"]')" GitHub "the window is the app's"
rig_assert_eq "$(st 'len(s["tabs"])')" 1 "one page"
[ -d "$XDG_DATA_HOME/pikko/webapps/github" ] || fail "no folder of its own"
[ ! -e "$XDG_DATA_HOME/pikko/browser" ] || fail "it used the browser's own folder"
if rig_bus_has session org.pikkoos.Browser; then fail "it is the browser's program too"; fi
echo "PASS its_own_program"
echo "PASS opens_on_its_site"
rig_shot browser-webapp

"$BIN" --web-app github >>"$T/app.log" 2>&1
kill -0 "$APP_PID" || fail "the first window's program went"
rig_assert_eq "$(st 'len(s["tabs"])')" 1 "still one page"
echo "PASS a_second_launch_is_the_same_window"

refused '{"call":"browser_navigate","args":{"input":"https://example.com/"}}'
refused '{"call":"browser_tab","args":{"op":{"op":"new"}}}'
refused '{"call":"browser_bookmark","args":{"op":{"kind":"toggle"}}}'
refused '{"call":"browser_menu","args":{"item":"new_private_window"}}'
at "$SITE/"
echo "PASS no_browser_calls"

visit "$SITE/link"
rig_key Return
rig_wait '[ -s "$T/firefox" ]' 20 || fail "the link did not reach Firefox: $(st 's["web_app"]')"
rig_assert_eq "$(cat "$T/firefox")" "$OTHER/away?x=1" "Firefox gets the address alone"
at "$SITE/link"
rm "$T/firefox"
visit "$SITE/target"
rig_key Return
rig_wait '[ -s "$T/firefox" ]' 20 || fail "the target link did not reach Firefox"
rig_assert_eq "$(cat "$T/firefox")" "$OTHER/away?x=2" "Firefox gets the address alone"
rig_wait '[ "$(st "len(s[\"tabs\"])")" = 1 ]' 10 || fail "an empty tab was left"
if grep -q "/away" "$T/requests"; then fail "the app itself asked the other site"; fi
echo "PASS a_link_out_opens_in_the_web_browser"

visit "$SITE/form"
rig_key Return
at "$OTHER/saml"
echo "PASS a_form_out_stays"

visit "$SITE/notify"
rig_key Return
rig_wait '[ "$(st "s[\"tools\"][\"ask\"] is not None")" = True ]' 20 || fail "no question about notifications"
[ ! -s "$T/notes" ] || fail "a notification before the yes"
call '{"call":"browser_permission","args":{"allow":true,"remember":true}}' >/dev/null
rig_wait '[ -s "$T/notes" ]' 20 || fail "no notification"
rig_assert_eq "$(python3 -I -c 'import json, sys; n = json.loads(open(sys.argv[1]).readline()); print(n["desktop_entry"], "|", n["summary"], "|", n["actions"][0])' "$T/notes")" \
  "$ID | New message | default" "the notification is the app's own"
touch "$T/press"
rig_wait '[ "$(st "t[\"title\"]")" = clicked ]' 20 || fail "the click did not reach the page: $(st 't["title"]')"
echo "PASS a_notification_is_the_apps_own"

visit "$SITE/sign-in"
stop
start "$ID" "$SITE/again" github
at "$SITE/again"
grep -q "GET .* /again \[signed-in=yes\]" "$T/requests" || fail "the sign-in did not stay"
stop
start org.pikkoos.WebApp.Gmail "$SITE/gmail" gmail
at "$SITE/gmail"
grep -q "GET .* /gmail \[\]" "$T/requests" || fail "another web app has the sign-in"
stop
echo "PASS the_sign_in_stays"

if "$BIN" --web-app ../browser >>"$T/app.log" 2>&1; then fail "an unknown name opened something"; fi
echo "PASS an_unknown_name_opens_nothing"
