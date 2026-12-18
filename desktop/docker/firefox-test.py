"""Plutos's Firefox files against a real Firefox (desktop/docker/firefox.Dockerfile).

Starts Firefox ESR headless on a new profile with the pikko-browser .deb installed,
then over WebDriver BiDi (Firefox's own remote protocol) checks that:
  - the policy file is read: every policy in it is active, none has an error;
  - both add-ons are force-installed and enabled (Plutos page tools, Plutos theme);
  - Firefox records the data the page tools say they send (the page's content);
  - the add-on reaches the native-messaging host (the same call the popup makes)
    and the host answers: with no agentd, the assistant is "off";
  - the host refuses a message it doesn't know.
Prints "FIREFOX TEST OK" and exits 0 only if all of them pass.
"""

import json
import os
import subprocess
import sys
import tempfile
import time

import websocket

POLICIES = "/etc/firefox/policies/policies.json"
HOST = "org.pikkoos.browser_host"
ADDON = "browser@pikkoos.org"
THEME = "theme@pikkoos.org"
# The add-on's internal id is random per profile unless set before it installs.
ADDON_UUID = "6f1f6b4e-3c1a-4b8e-9a51-5d0c1a2b7e01"
PORT = 9222

failures = []


def check(ok, what, got=None):
    if ok:
        print(f"ok   {what}")
    else:
        print(f"FAIL {what}" + (f": {got!r}" if got is not None else ""))
        failures.append(what)


class Bidi:
    def __init__(self, url):
        # No Origin header: Firefox's remote agent refuses one that isn't its own.
        self.ws = websocket.create_connection(url, timeout=60, suppress_origin=True)
        self.next = 0

    def call(self, method, **params):
        self.next += 1
        self.ws.send(json.dumps({"id": self.next, "method": method, "params": params}))
        while True:
            msg = json.loads(self.ws.recv())
            if msg.get("id") != self.next:
                continue  # an event
            if msg.get("type") == "error":
                raise RuntimeError(f"{method}: {msg.get('error')}: {msg.get('message')}")
            return msg["result"]

    def evaluate(self, context, expression):
        r = self.call(
            "script.evaluate",
            expression=expression,
            target={"context": context},
            awaitPromise=True,
        )
        if r.get("type") == "exception":
            raise RuntimeError(r["exceptionDetails"].get("text"))
        return r["result"].get("value")


def policy_schema():
    """The policy names this Firefox accepts: the properties of the policy schema
    (modules/policies/policies-schema.json) in its omni.ja. The browser's own
    omni.ja (browser/omni.ja) holds it; the top-level one is looked in too.
    omni.ja is an optimised jar (its directory comes first), which Python's
    zipfile can't open; unzip reads it (with a warning, so its status is ignored)."""
    import glob
    jars = glob.glob("/usr/lib/firefox*/browser/omni.ja") + glob.glob("/usr/lib/firefox*/omni.ja")
    for omni in jars:
        out = subprocess.run(["unzip", "-p", omni, "modules/policies/policies-schema.json"],
                             capture_output=True).stdout
        if not out:
            continue
        names = set(json.loads(out).get("properties", {}))
        if names:
            return names
    raise RuntimeError("no policy schema in Firefox's omni.ja (looked in %s)" % ", ".join(jars))


def main():
    # The installed files.
    with open(POLICIES, encoding="utf-8") as f:
        wanted = sorted(json.load(f)["policies"])
    # Every policy is one this Firefox knows: its schema is in omni.ja.
    known = policy_schema()
    unknown = [p for p in wanted if p not in known]
    check(not unknown, "every policy in policies.json is one this Firefox knows", unknown)
    manifest_path = f"/usr/lib/mozilla/native-messaging-hosts/{HOST}.json"
    with open(manifest_path, encoding="utf-8") as f:
        manifest = json.load(f)
    check(manifest.get("allowed_extensions") == [ADDON], "only Plutos's add-on may use the host",
          manifest.get("allowed_extensions"))
    check(os.access(manifest.get("path", ""), os.X_OK), "the host program is installed", manifest.get("path"))

    profile = tempfile.mkdtemp(prefix="pikko-ff-")
    with open(os.path.join(profile, "user.js"), "w", encoding="utf-8") as f:
        f.write('user_pref("xpinstall.signatures.required", false);\n')
        f.write('user_pref("extensions.webextensions.uuids", %s);\n' % json.dumps(json.dumps({ADDON: ADDON_UUID})))
        f.write('user_pref("browser.shell.checkDefaultBrowser", false);\n')
        # The policy engine's messages (errors included) go to the browser
        # console, and from there to this log.
        f.write('user_pref("browser.policies.loglevel", "warn");\n')
        f.write('user_pref("devtools.console.stdout.chrome", true);\n')
    log = open(os.path.join(profile, "firefox.log"), "w+", encoding="utf-8")
    ff = subprocess.Popen(
        ["firefox-esr", "--headless", "--no-remote", "--profile", profile,
         f"--remote-debugging-port={PORT}",
         # Lets the remote agent open the add-on's own (moz-extension://) page,
         # which it refuses otherwise. Test-only: Pikko never starts Firefox so.
         "--remote-allow-system-access", "about:blank"],
        stdout=log, stderr=subprocess.STDOUT,
    )
    try:
        bidi = None
        for _ in range(120):
            try:
                bidi = Bidi(f"ws://127.0.0.1:{PORT}/session")
                break
            except OSError:
                time.sleep(0.5)
        if bidi is None:
            raise RuntimeError("Firefox's remote agent never answered")
        bidi.call("session.new", capabilities={})
        ctx = bidi.call("browsingContext.getTree")["contexts"][0]["context"]

        # The add-ons: force-installed by the policy, so they arrive soon after start.
        page = f"moz-extension://{ADDON_UUID}/popup.html"
        loaded = False
        last = None
        for _ in range(30):
            try:
                bidi.call("browsingContext.navigate", context=ctx, url=page, wait="complete")
                last = "typeof browser: " + repr(bidi.evaluate(ctx, "typeof browser"))
                if last.endswith("'object'"):
                    loaded = True
                    break
            except RuntimeError as e:
                last = str(e)
            time.sleep(1)
        if not loaded:
            print("     last answer:", last)
        check(loaded, "Plutos page tools is installed and its popup page loads")
        if loaded:
            status = bidi.evaluate(ctx, f"browser.runtime.sendNativeMessage('{HOST}', {{type: 'status'}})"
                                        ".then(r => JSON.stringify(r))")
            check(status and json.loads(status) == {"type": "status", "assistant": "off"},
                  "the add-on reaches the host, which says the assistant is off (no agentd here)", status)
            other = bidi.evaluate(ctx, f"browser.runtime.sendNativeMessage('{HOST}', {{type: 'run', cmd: 'ls'}})"
                                       ".then(r => JSON.stringify(r))")
            check(other and json.loads(other).get("type") == "error",
                  "the host refuses a message it doesn't know", other)
        bidi.call("session.end")
    finally:
        ff.terminate()
        try:
            ff.wait(timeout=20)
        except subprocess.TimeoutExpired:
            ff.kill()

    # The policy engine logged no warning or error (an unknown or malformed policy).
    log.seek(0)
    policy_lines = [l.strip() for l in log if "olic" in l and ("rror" in l or "arn" in l or "gnor" in l)]
    check(not policy_lines, "Firefox's policy engine reported no problem", policy_lines[:5])

    # Both add-ons, enabled, as Firefox recorded them.
    try:
        with open(os.path.join(profile, "extensions.json"), encoding="utf-8") as f:
            addons = {a["id"]: a for a in json.load(f)["addons"]}
    except (OSError, ValueError, KeyError) as e:
        addons = {}
        check(False, "Firefox wrote its add-on list", str(e))
    for aid, name in ((ADDON, "Plutos page tools"), (THEME, "the Plutos theme")):
        a = addons.get(aid, {})
        check(a.get("active") is True, f"{name} is installed and enabled",
              {k: a.get(k) for k in ("active", "userDisabled", "appDisabled", "location")} if a else "not installed")
    # "Summarise this page" hands the page's text to the native host, which Mozilla
    # counts as data sent outside the browser: Firefox must list it for the person.
    said = (addons.get(ADDON, {}).get("userPermissions") or {}).get("data_collection")
    check(said == ["websiteContent"], "Firefox lists the website content Plutos page tools sends", said)

    if failures:
        log.seek(0)
        print("--- firefox log (last 40 lines)")
        print("".join(log.readlines()[-40:]))
        print(f"FIREFOX TEST FAILED ({len(failures)})")
        return 1
    print("FIREFOX TEST OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
