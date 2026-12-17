#!/usr/bin/env bash
# Open in Firefox against a real Firefox (Task 45j), not part of the cc suite
# (it needs the image from firefox-real.Dockerfile; see there). A normal
# Firefox window is open on the person's default profile; Plutos Browser's
# hand-off then asks systemd (the rig's mock, which runs the unit's ExecStart
# with exactly its Environment) for `firefox --private-window <address>`.
#   private_window_joins_the_running_firefox  the address opens in the
#       running Firefox (its window list, read over Marionette, has it), in a
#       private window, and the normal window stays a normal one
# Prints "REAL FIREFOX OK" on success.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
unset RIG_LABWC RIG_TRUSTED
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

command -v firefox >/dev/null || { echo "FAIL: no firefox in this image" >&2; exit 1; }
firefox --version || true

TMP="$(mktemp -d /tmp/ff-real.XXXXXX)"
trap 'rig_down; rm -rf "$TMP"' EXIT

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --locked --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BROWSER="$PWD/desktop/target/debug/pikko-browser"

rig_up
# Here the apps draw on the rig's one socket (Firefox needs a real one).
mkdir -p "$XDG_RUNTIME_DIR/pikko"
echo "WAYLAND_DISPLAY=$WAYLAND_DISPLAY" >"$XDG_RUNTIME_DIR/pikko/apps.env"
export HOME="$TMP/home" MOZ_ENABLE_WAYLAND=1
mkdir -p "$HOME" "$TMP/www"
echo '<!doctype html><title>Plutos private</title><p>private' >"$TMP/www/private.html"
PORT=18765
rig_spawn python3 -m http.server --bind 127.0.0.1 --directory "$TMP/www" "$PORT" >"$TMP/http.log" 2>&1

# The normal window, on the default profile, with Marionette on (and its
# chrome scope, to ask each window whether it is private).
MOZ_REMOTE_ALLOW_SYSTEM_ACCESS=1 rig_spawn firefox --marionette --remote-allow-system-access >"$TMP/firefox.log" 2>&1

cat >"$TMP/windows.py" <<'PY'
"""Prints Firefox's windows as JSON: [[address, private], ...] (Marionette)."""
import json
import socket
import sys
import time

def read(f):
    n = b""
    while True:
        c = f.read(1)
        if not c:
            raise EOFError("marionette closed")
        if c == b":":
            break
        n += c
    return json.loads(f.read(int(n)))

end = time.time() + 120
while True:
    try:
        s = socket.create_connection(("127.0.0.1", 2828), timeout=10)
        break
    except OSError:
        if time.time() > end:
            sys.exit("marionette never answered")
        time.sleep(1)
f = s.makefile("rb")
read(f)
mid = 0

def cmd(name, params):
    global mid
    mid += 1
    body = json.dumps([0, mid, name, params]).encode()
    s.sendall(str(len(body)).encode() + b":" + body)
    while True:
        r = read(f)
        if r[0] == 1 and r[1] == mid:
            if r[2]:
                raise RuntimeError(f"{name}: {r[2]}")
            return r[3]

cmd("WebDriver:NewSession", {"capabilities": {}})
cmd("Marionette:SetContext", {"value": "chrome"})
script = """
const { PrivateBrowsingUtils } = ChromeUtils.importESModule(
  "resource://gre/modules/PrivateBrowsingUtils.sys.mjs");
const out = [];
for (const w of Services.wm.getEnumerator("navigator:browser")) {
  for (const b of w.gBrowser.browsers) {
    out.push([b.currentURI.spec, PrivateBrowsingUtils.isWindowPrivate(w)]);
  }
}
return out;
"""
out = cmd("WebDriver:ExecuteScript", {"script": script, "args": []})["value"]
cmd("WebDriver:DeleteSession", {})
print(json.dumps(out))
PY

private="http://127.0.0.1:$PORT/private.html"
windows() { python3 -I "$TMP/windows.py"; }
has() { windows | python3 -I -c 'import json,sys; w=json.load(sys.stdin); sys.exit(0 if [sys.argv[1], sys.argv[2] == "1"] in w else 1)' "$1" "$2"; }
# A normal (not private) window is open, whatever it shows. (Under
# Marionette, Firefox opens its home page, not the address it was started
# with.)
normal_open() { windows | python3 -I -c 'import json,sys; w=json.load(sys.stdin); sys.exit(0 if any(not p for _, p in w) else 1)'; }

rig_wait "normal_open" 120 || { echo "windows: $(windows || true)"; tail -30 "$TMP/firefox.log"; echo "FAIL: the normal window never showed" >&2; exit 1; }
echo "ok: a normal Firefox window is open"

rig_mock_systemd
rig_mock_systemd_units
"$BROWSER" --test-firefox menu --private "$private"
if ! rig_wait "has '$private' 1" 60; then
  echo "windows: $(windows || true)"
  cat "$RIG_SYSTEMD_CALLS" >&2 || true
  tail -30 "$TMP/firefox.log"
  echo "FAIL: the address never opened privately in the running Firefox" >&2
  exit 1
fi
normal_open || { echo "FAIL: the first window is no longer a normal one: $(windows)" >&2; exit 1; }
echo "windows: $(windows)"
echo "ok: private_window_joins_the_running_firefox"
echo "REAL FIREFOX OK"
