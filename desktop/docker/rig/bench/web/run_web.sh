#!/usr/bin/env bash
# The web bench (Task 44h): five tasks on local pages (serve.py, tasks.json),
# each run in a real Firefox read two ways:
#   bridge  Firefox as every browser is read today: the accessibility bridge
#           (AT-SPI), with the site's rights. The Plutos add-on is not
#           installed.
#   addon   Firefox with the Plutos add-on and its native host, as the
#           pikko-browser package installs them: the add-on builds the page's
#           tree in the tab and hands it to the helper (Task 44c/44d); the
#           bridge still reads the window around it.
# Each run is its own `pikko do` session on a fresh Firefox profile, with
# agentd's bench log on, the helper sampled at 10 Hz (sample_helper.py) and
# Firefox's whole process tree at 2 Hz (sample_tree.py). report_web.py then
# prints the tables.
#
#   run_web.sh [--runs 3] [--modes bridge,addon] [--tasks id,id]
#              [--model script|local] [--out DIR]
#
#   --model script  (the default) agentd's scripted pretend model
#                   (cc-tests/scripts/bench-web-<task>.json, the same for both
#                   ways): it answers at once, so a step's time is the
#                   reading, building, acting and settling alone.
#   --model local   the on-device model Task 39 measured (rig/offline/model.lock:
#                   Qwen3-4B, llama.cpp, on this computer's processor), with
#                   "This device only" on. Needs PAP_WEB_MODEL=DIR, filled by
#                   rig/offline/fetch_model.sh DIR while the network is on. No
#                   money is spent and nothing leaves the computer.
#
# Inside the rig image with Firefox ESR (firefox.Dockerfile), after the UI
# builds (npm run build, npm run build:test, and the add-on's scripts:
# PIKKO_UI_ONLY=addon node build.mjs) and os/pikko-labwc/build-run.sh
# --test-hooks:
#   RIG_IMAGE=pikko-rig-webbench desktop/docker/rig-run.sh desktop/docker/rig/bench/web/run_web.sh
#
# The core programs are built with optimisation (opt-level 2, debug
# assertions kept: agentd's pretend model needs them) into their own target
# folder, so the times are not a debug build's.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../../../.." && pwd)"
cd "$REPO"

usage() {
  sed -n '2,/^set -euo pipefail$/p' "$0" | sed '$d' | grep -v '^# shellcheck' | sed 's/^# \{0,1\}//' >&2
  exit 2
}

runs=3 modes=bridge,addon tasks="" model=script out=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --runs) runs="${2:-}"; shift 2 ;;
    --modes) modes="${2:-}"; shift 2 ;;
    --tasks) tasks="${2:-}"; shift 2 ;;
    --model) model="${2:-}"; shift 2 ;;
    --out) out="${2:-}"; shift 2 ;;
    -h | --help) usage ;;
    *) echo "run_web: unknown option $1" >&2; usage ;;
  esac
done
[[ "$runs" =~ ^[0-9]+$ ]] && [ "$runs" -ge 1 ] || { echo "run_web: --runs takes a number from 1" >&2; exit 2; }
IFS=, read -r -a MODES <<<"$modes"
for m in "${MODES[@]}"; do
  case "$m" in bridge | addon) ;; *) echo "run_web: no way called $m (bridge, addon)" >&2; exit 2 ;; esac
done
case "$model" in
  script) ;;
  local)
    [ -n "${PAP_WEB_MODEL:-}" ] || { echo "run_web: --model local needs PAP_WEB_MODEL=DIR (rig/offline/fetch_model.sh DIR)" >&2; exit 2; }
    ;;
  *) echo "run_web: --model is script or local" >&2; exit 2 ;;
esac
command -v firefox-esr >/dev/null || { echo "run_web: no firefox-esr here: run in the image from firefox.Dockerfile" >&2; exit 1; }
for d in /usr/libexec/pikko /usr/lib/mozilla/native-messaging-hosts /usr/share/pikko/firefox /etc/firefox/policies; do
  [ -w "$d" ] || { echo "run_web: $d isn't writable: run in the image from firefox.Dockerfile" >&2; exit 1; }
done

TASKS_JSON="$HERE/tasks.json"
TASK_LINES="$(python3 - "$TASKS_JSON" "$tasks" <<'PY'
import json, sys
tasks = json.load(open(sys.argv[1]))["tasks"]
ids = [t["id"] for t in tasks]
if sys.argv[2]:
    pick = [w for w in sys.argv[2].split(",") if w]
    bad = [w for w in pick if w not in ids]
    if bad:
        sys.exit(f"run_web: no task called {', '.join(bad)} (there are: {', '.join(ids)})")
    tasks = [t for t in tasks if t["id"] in pick]
else:
    tasks = [t for t in tasks if not t.get("probe")]
for t in tasks:
    print(f"{t['id']}\t{t['page']}\t{t['goal']}")
PY
)"

if [ -z "$out" ]; then
  out="$HERE/out/$(date -u +%Y%m%d-%H%M%S)-$model"
fi
mkdir -p "$out"
OUT="$(cd "$out" && pwd)"
[ ! -s "$OUT/runs.jsonl" ] || { echo "run_web: $OUT already holds a bench; give another --out" >&2; exit 2; }
mkdir -p "$OUT/samples" "$OUT/dump" "$OUT/pagelog" "$OUT/events"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/web-bench.XXXXXX")"
PORT=18470
SITE="http://localhost:$PORT"
RUN_TIMEOUT="${PAP_WEB_RUN_TIMEOUT:-300}"
[ "$model" = local ] && RUN_TIMEOUT="${PAP_WEB_RUN_TIMEOUT:-900}"
END_PHASES="Done HandedOver GaveUp Stopped LimitReached"
SCRIPTS="$REPO/desktop/docker/cc-tests/scripts"

# shellcheck source=../../../cc-tests/lib.sh
. "$REPO/desktop/docker/cc-tests/lib.sh"

FF_PID="" AGENTD_PID="" HSAMP="" FSAMP="" CC_WATCH_PID=""
stop_pid() { [ -z "$1" ] || { kill "$1" 2>/dev/null || true; wait "$1" 2>/dev/null || true; }; }
cleanup() {
  stop_pid "$HSAMP"
  stop_pid "$FSAMP"
  stop_pid "$CC_WATCH_PID"
  stop_pid "$FF_PID"
  stop_pid "$AGENTD_PID"
  rig_down 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# ---------------------------------------------------------------- builds

: "${RIG_LABWC:=/src/os/pikko-labwc/out/test/usr/bin/labwc}"
export RIG_LABWC RIG_TRUSTED=1
[ -x "$RIG_LABWC" ] || { echo "run_web: no test-hook labwc at $RIG_LABWC (os/pikko-labwc/build-run.sh --test-hooks)" >&2; exit 1; }
for f in page.js background.js; do
  [ -f desktop/ui/dist-addon/pap/$f ] || { echo "run_web: build the add-on's scripts first (PIKKO_UI_ONLY=addon node build.mjs)" >&2; exit 1; }
done
# shellcheck source=../../rig.sh
. "$REPO/desktop/docker/rig/rig.sh"
# shellcheck source=../../../session-tests/shell.sh
. "$REPO/desktop/docker/session-tests/shell.sh"
shell_build
CT="$REPO/core/target/web-bench"
(
  export CARGO_TARGET_DIR="$CT" CARGO_PROFILE_DEV_OPT_LEVEL=2 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
  cargo build --quiet --locked --manifest-path core/Cargo.toml -p pikko-cli
  cargo build --quiet --locked --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
  cargo build --quiet --locked --manifest-path core/Cargo.toml -p agentd --features test-hooks
  cargo build --quiet --locked --release --manifest-path core/Cargo.toml -p pikko-browser-host
)
PIKKO="$CT/debug/pikko"
AGENTD_BIN="$CT/debug/agentd"
export PIKKO

# The package's files, from this checkout (build-deb.sh's layout).
install -m 0755 "$CT/release/pikko-browser-host" /usr/libexec/pikko/pikko-browser-host
install -m 0644 desktop/browser/org.pikkoos.browser_host.json /usr/lib/mozilla/native-messaging-hosts/
desktop/browser/stage-extension.sh "$TMP/xpi"
if [ -n "${PAP_WEB_DIAG:-}" ]; then
  # Diagnostics only: the staged add-on's background says on Firefox's
  # console what it sends and hears (never committed, never shipped).
  python3 - "$TMP/xpi/pap/background.js" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
subs = [
    ("function toHelper(msg) {", "function toHelper(msg) {\n  console.log('papdiag to helper', JSON.stringify(msg).slice(0, 160), JSON.stringify(msg).length, !!helper);"),
    ("function fromHelper(raw) {", "function fromHelper(raw) {\n  console.log('papdiag from helper', JSON.stringify(raw).slice(0, 160));"),
    ("function connected(port) {", "function connected(port) {\n  console.log('papdiag page port', port.name, JSON.stringify(port.sender && {url: port.sender.url, frameId: port.sender.frameId, tab: port.sender.tab && {active: port.sender.tab.active, url: port.sender.tab.url}}));"),
    ("async function consider(tab) {", "async function consider(tab) {\n  console.log('papdiag consider', tab.id, tab.active, tab.status, tab.url, JSON.stringify([...allowed]));"),
]
for a, b in subs:
    if a in s:
        s = s.replace(a, b, 1)
    else:
        print("papdiag: no", a, file=sys.stderr)
s = s.replace("} catch {\n    injecting.delete(id);", "} catch (e) {\n    console.log('papdiag inject failed', String(e));\n    injecting.delete(id);", 1)
open(p, "w").write(s)
PY
fi
rm -f /usr/share/pikko/firefox/*.xpi
(cd "$TMP/xpi" && zip -q -X -r /usr/share/pikko/firefox/pikko-browser.xpi .)
(cd desktop/browser/theme && zip -q -X -r /usr/share/pikko/firefox/pikko-theme.xpi .)

policies() { # MODE: the shipped policy; on the bridge way without the page tools
  python3 - "$1" desktop/browser/policies.json /etc/firefox/policies/policies.json <<'PY'
import json, sys
mode, src, dst = sys.argv[1:]
p = json.load(open(src))
if mode == "bridge":
    del p["policies"]["ExtensionSettings"]["browser@pikkoos.org"]
json.dump(p, open(dst + ".tmp", "w"), indent=1)
import os; os.replace(dst + ".tmp", dst)
PY
}

# ---------------------------------------------------------------- the desktop

export GTK_A11Y=atspi
rig_up --trusted --outputs 1
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
echo '[]' >"$TMP/pw-dump.json"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
# Firefox and the site may be read and used: no run waits on a first-use
# question, and both ways have the same rights.
cat >>"$XDG_CONFIG_HOME/pikko/pap-rights.toml" <<TOML

[apps.firefox]
see = true
see_text = true
act = true
teach = true

[sites."$SITE"]
browser = "firefox"
see = true
see_text = true
act = true
teach = true
TOML
shell_start
CONFIG="$XDG_RUNTIME_DIR/pikko/config.toml"
mkdir -p "$(dirname "$CONFIG")"
"$PIKKO" screen-access on >/dev/null 2>&1 || true
rig_spawn python3 -I "$HERE/serve.py" "$PORT" "$TMP/page.log"
rig_wait 'python3 -I -c "import urllib.request; urllib.request.urlopen(\"http://127.0.0.1:'"$PORT"'/favicon.ico\", timeout=2)"' 20 \
  || { echo "run_web: the pages' server did not start" >&2; exit 1; }

if [ "$model" = local ]; then
  # shellcheck source=../../offline/model.lock
  . "$REPO/desktop/docker/rig/offline/model.lock"
  LLAMA="$PAP_WEB_MODEL/$LLAMA_DIR"
  [ -x "$LLAMA/llama-server" ] && [ -f "$PAP_WEB_MODEL/$MODEL_FILE" ] \
    || { echo "run_web: no model in $PAP_WEB_MODEL" >&2; exit 1; }
  THREADS="$(nproc)"
  [ "$THREADS" -le 8 ] || THREADS=8
  rig_spawn env LD_LIBRARY_PATH="$LLAMA" "$LLAMA/llama-server" -m "$PAP_WEB_MODEL/$MODEL_FILE" --alias "$MODEL_ID" \
    --host 127.0.0.1 --port 11434 --jinja --reasoning off -c "${PAP_WEB_CTX:-16384}" -np 1 \
    -t "$THREADS" --no-ui --offline >"$OUT/llama-server.log" 2>&1
  rig_wait 'python3 -I -c "import urllib.request,sys; sys.exit(0 if urllib.request.urlopen(\"http://127.0.0.1:11434/health\", timeout=2).status == 200 else 1)"' 300 \
    || { echo "run_web: the model's server did not come up" >&2; tail -n 20 "$OUT/llama-server.log" >&2; exit 1; }
fi

python3 - "$OUT/meta.json" "$model" "$runs" "$modes" "$(printf '%s\n' "$TASK_LINES" | cut -f1 | paste -sd, -)" \
  "$(firefox-esr --version 2>/dev/null || echo unknown)" <<'PY'
import datetime, json, sys
out, model, runs, modes, tasks, ff = sys.argv[1:]
cpu = mem = None
for line in open("/proc/cpuinfo"):
    if line.startswith("model name"):
        cpu = line.split(":", 1)[1].strip(); break
for line in open("/proc/meminfo"):
    if line.startswith("MemTotal:"):
        mem = round(int(line.split()[1]) / 1024 / 1024, 1)
json.dump({"model": model, "runs": int(runs), "modes": modes.split(","), "tasks": tasks.split(","),
           "firefox": ff, "build": "opt-level 2, debug assertions on",
           "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
           "machine": f"{cpu}, {mem} GB RAM"}, open(out, "w"), indent=1)
PY

# ---------------------------------------------------------------- one run

set_pap() { # MODE TASK RUN
  cat >"$CONFIG" <<TOML
[pap]
text_loop = true
bench_log = "$OUT/steps.jsonl"
bench_task = "$1.$2"
bench_run = $3
TOML
}

start_agentd() { # TASK MODE RUN
  stop_pid "$AGENTD_PID"
  AGENTD_PID=""
  # The last session's helper, if it outlived its agentd.
  pkill -u "$(id -u)" -f "$CT/debug/pikko-input-helper" 2>/dev/null || true
  rm -f "$XDG_RUNTIME_DIR/pikko/agentd.sock"
  local args=(--fake-system --fake-cloud)
  if [ "$model" = script ]; then
    args+=(--fake-vision-script "$SCRIPTS/bench-web-$1.json" --fake-vision-dump "$OUT/dump/$2-$1-$3"
      --fake-vision-text "(pretend description)")
  fi
  "$AGENTD_BIN" "${args[@]}" >>"$OUT/agentd.log" 2>&1 &
  AGENTD_PID=$!
  rig_wait '[ -S "$XDG_RUNTIME_DIR/pikko/agentd.sock" ]' 15 || { echo "run_web: agentd did not start" >&2; exit 1; }
  rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
  if [ "$model" = local ]; then
    "$PIKKO" device-only on >/dev/null
    "$PIKKO" models set local_agent_model "$MODEL_ID" >/dev/null
  fi
}

firefox_up() { # MODE PAGE: a fresh profile; Firefox in a unit of its own, as the dock starts it
  local profile="$TMP/profile-$RANDOM$RANDOM"
  mkdir -p "$profile"
  cat >"$profile/user.js" <<'JS'
user_pref("xpinstall.signatures.required", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("startup.homepage_welcome_url", "");
user_pref("startup.homepage_welcome_url.additional", "");
user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("browser.tabs.warnOnClose", false);
user_pref("app.update.disabledForTesting", true);
user_pref("extensions.autoDisableScopes", 0);
user_pref("network.dns.disableIPv6", true);
user_pref("browser.translations.automaticallyPopup", false);
JS
  # No hidden new-tab page waiting in the window. Firefox keeps one by
  # default; the bridge reads it as a hidden document as big as the page,
  # so every step counts the window as thin and sends a picture, and a
  # browser without the pixels right is then hidden from every action (a
  # finding of this bench, written up in the design). PAP_WEB_PRELOAD=1
  # keeps Firefox's default.
  [ -n "${PAP_WEB_PRELOAD:-}" ] || echo 'user_pref("browser.newtab.preload", false);' >>"$profile/user.js"
  # With PAP_WEB_DIAG, the browser's console (the add-on's errors among it)
  # goes to Firefox's output.
  [ -z "${PAP_WEB_DIAG:-}" ] || printf '%s\n' 'user_pref("devtools.console.stdout.chrome", true);' \
    'user_pref("devtools.console.stdout.content", true);' >>"$profile/user.js"
  # The window opens maximised. Firefox draws its own title bar, and a
  # window that isn't maximised has a shadow around it: its accessibility
  # frame then sits that far inside the compositor's window, the helper
  # can't match the two, and the window is hidden whole on both ways (a
  # finding of this bench, written up in the design). Maximised, there is
  # no shadow.
  [ -n "${PAP_WEB_UNMAXIMISED:-}" ] || cat >"$profile/xulstore.json" <<'JSON'
{"chrome://browser/content/browser.xhtml": {"main-window": {"sizemode": "maximized"}}}
JSON
  policies "$1"
  : >"$TMP/ff.out"
  # The unit is written before Firefox runs (the same pid: exec), and
  # Firefox's window says app id "firefox" (--name), as the image's does.
  bash -c 'printf "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-pikko-firefox@%x.service\n" $$ >"$PIKKO_TEST_CGROUP_DIR/$$"
    exec env GNOME_ACCESSIBILITY=1 MOZ_ENABLE_WAYLAND=1 firefox-esr --name firefox --no-remote --profile "$1" "$2"' \
    ff "$profile" "$SITE$2" >"$TMP/ff.out" 2>&1 &
  FF_PID=$!
  local pg="$2"
  rig_wait 'grep -qx "get:$pg" "$TMP/page.log"' 90 || { echo "run_web: Firefox never loaded $pg" >&2; tail -n 30 "$TMP/ff.out" >&2; return 1; }
  rig_wait '[ "$(ff_windows)" -ge 1 ]' 60 \
    || { echo "run_web: no Firefox window (toplevels: $(shell_json "[(t['app_id'], t['title']) for t in s['toplevels']]"))" >&2; return 1; }
  sleep 3 # the page's accessibility tree is built by then
}

host_io() { # the native host's sockets and bytes through it (PAP_WEB_DIAG)
  local h
  for h in $(pgrep -u "$(id -u)" -f /usr/libexec/pikko/pikko-browser-host || true); do
    echo "host $h, parent $(ps -o ppid= -p "$h" | tr -d ' '), $(find "/proc/$h/fd" -lname 'socket:*' 2>/dev/null | wc -l) socket(s):" \
      "$(grep -E '^(rchar|wchar|syscr|syscw)' "/proc/$h/io" 2>/dev/null | tr '\n' ' ')" >&2
  done
}

ff_windows() { shell_json "len([t for t in s['toplevels'] if t['app_id'] == 'firefox'])"; }

diag() { # LABEL (PAP_WEB_DIAG=1): the windows, the accessibility apps' top levels, a picture
  echo "--- diag $1: toplevels"
  shell_json "s['toplevels']" || true
  echo "--- diag $1: processes"
  ps -o pid,ppid,comm --ppid "$FF_PID" -p "$FF_PID" || true
  echo "--- diag $1: accessibility apps and their windows"
  python3 - <<'PY' || true
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi
d = Atspi.get_desktop(0)
for i in range(d.get_child_count()):
    app = d.get_child_at_index(i)
    if app is None:
        continue
    print("app", repr(app.get_name()), "pid", app.get_process_id())
    for j in range(app.get_child_count()):
        w = app.get_child_at_index(j)
        if w is None:
            continue
        st = w.get_state_set()
        print("   ", w.get_role_name(), repr(w.get_name()), "showing" if st.contains(Atspi.StateType.SHOWING) else "-",
              "active" if st.contains(Atspi.StateType.ACTIVE) else "-")
PY
  rig_shot "diag-$1" 2>/dev/null || true
}

firefox_down() {
  stop_pid "$FF_PID"
  FF_PID=""
  pkill -u "$(id -u)" -f pikko-browser-host 2>/dev/null || true
}

record() { # TASK MODE RUN PHASE SECS QUESTIONS
  python3 - "$TASKS_JSON" "$TMP/page.log" "$TMP/events.jsonl" "$OUT/dump/$2-$1-$3" "$OUT/runs.jsonl" \
    "$END_PHASES" "$model" "$@" <<'PY'
import fnmatch, glob, json, os, sys
spec, log, events, dump, runs, ends, model, task, mode, run, phase, secs, asked = sys.argv[1:]
t = next(t for t in json.load(open(spec))["tasks"] if t["id"] == task)
ok = t["success"]
lines = [l.rstrip("\n") for l in open(log)] if os.path.exists(log) else []
seen = lambda pat: any(fnmatch.fnmatchcase(l, pat) for l in lines)
missing = [m for m in ok.get("log", []) if not seen(m)]
unwanted = [m for m in ok.get("log_not", []) if seen(m)]
for prefix in ok.get("only", []):
    unwanted += [l for l in lines if l.startswith(prefix) and l not in ok.get("log", [])]
said = ""
for line in open(events):
    try:
        e = json.loads(line)
    except ValueError:
        continue
    if e.get("type") == "session":
        said = (e.get("data") or {}).get("text") or said
answer_ok = True
shown = None
if ok.get("answer"):
    answer_ok = ok["answer"] in said
    if model == "script":
        # The pretend model always says it: count it only if it was shown.
        shown = any(ok["answer"] in open(f, errors="replace").read()
                    for f in glob.glob(os.path.join(dump, "*.txt")))
        answer_ok = answer_ok and shown
# The add-on's tree, not the bridge's, reached the model: the page's node
# holds the add-on's root, a generic node named as the page is (pap-web
# names its root after the document's title); the bridge puts the page's
# own parts there.
import re
def addon_seen(text):
    lines = text.splitlines()
    for a, b in zip(lines, lines[1:]):
        m = re.search(r' web page "([^"]*)"', a)
        if m and f' generic "{m.group(1)}"' in b:
            return True
    return False
addon_tree = any(addon_seen(open(f, errors="replace").read()) for f in glob.glob(os.path.join(dump, "*.txt")))
end_ok = ok.get("end") is None or phase == ok["end"]
line = {"task": task, "mode": mode, "run": int(run), "phase": phase or "None",
        "success": phase in ends.split() and end_ok and not missing and not unwanted and answer_ok,
        "missing": missing, "unwanted": unwanted, "answer_shown": shown, "secs": round(float(secs), 1),
        "questions": int(asked), "addon_tree": addon_tree if model == "script" else None, "said": said[:300]}
with open(runs, "a") as f:
    f.write(json.dumps(line) + "\n")
print(f"run_web: {mode} {task} run {run}: {line['phase']}, {'success' if line['success'] else 'failed'}"
      + (f" (missing {', '.join(missing)})" if missing else "")
      + (f" (unwanted {', '.join(unwanted)})" if unwanted else "")
      + ("" if shown is not False else " (the answer was never shown)")
      + f"; add-on tree: {line['addon_tree']}", file=sys.stderr)
PY
}

secs_now() { python3 -c 'import time; print(time.monotonic())'; }

run_one() { # TASK PAGE GOAL MODE RUN
  local task="$1" page="$2" goal="$3" mode="$4" run="$5"
  local events="$TMP/events.jsonl" phase="" asked=0 rc=0 t0 id said
  : >"$TMP/page.log"
  set_pap "$mode" "$task" "$run"
  if ! firefox_up "$mode" "$page"; then
    firefox_down
    jq -nc --arg t "$task" --arg m "$mode" --argjson r "$run" \
      '{task: $t, mode: $m, run: $r, phase: "NoPage", success: false, secs: 0, questions: 0}' >>"$OUT/runs.jsonl"
    return 0
  fi
  [ -z "${PAP_WEB_DIAG:-}" ] || diag "$mode-$task-$run"
  start_agentd "$task" "$mode" "$run"
  cc_watch "$events"
  python3 "$HERE/../sample_helper.py" --name pikko-input-helper --parent "$AGENTD_PID" \
    --out "$OUT/samples/helper-$mode-$task-$run.jsonl" --wait 30 &
  HSAMP=$!
  python3 "$HERE/sample_tree.py" --pid "$FF_PID" --out "$OUT/samples/firefox-$mode-$task-$run.jsonl" &
  FSAMP=$!
  t0="$(secs_now)"
  # The departures board starts boarding a few seconds into the session.
  python3 -I -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$PORT/start', timeout=5)" || true
  said="$("$PIKKO" "do" "$goal" 2>&1)" || rc=$?
  if [ "$rc" -eq 3 ] && cc_answer_start "$said" >/dev/null; then
    local deadline=$(($(date +%s) + RUN_TIMEOUT)) probed=""
    while :; do
      if [ -n "${PAP_WEB_DIAG:-}" ] && [ -z "$probed" ] && [ "$(date +%s)" -ge $((deadline - RUN_TIMEOUT + 4)) ]; then
        probed=1
        echo "--- diag $mode-$task-$run: the browser's way in, 4 s into the session" >&2
        ls -la "$XDG_RUNTIME_DIR/pikko/pap/" >&2 2>/dev/null || echo "(no pap folder)" >&2
        host_io
      fi
      phase="$(cc_phase "$events")"
      case " $END_PHASES " in *" $phase "*) break ;; esac
      if [ "$model" = local ] && [ "$phase" = Paused ]; then
        # The model asked the person something: nobody answers here.
        "$PIKKO" stop >/dev/null 2>&1 || true
        rig_wait 'case " $END_PHASES " in *" $(cc_phase "$events") "*) true ;; *) false ;; esac' 20 || true
        phase="$(cc_phase "$events")"
        break
      fi
      if [ "$(date +%s)" -ge "$deadline" ]; then
        "$PIKKO" stop >/dev/null 2>&1 || true
        phase=Timeout
        break
      fi
      id="$("$PIKKO" pending --ids 2>/dev/null | head -n 1 || true)"
      if [ -n "$id" ]; then
        asked=$((asked + 1))
        "$PIKKO" pending 2>/dev/null | head -n 3 | sed "s/^/run_web: $mode $task run $run asks: /" >&2 || true
        "$PIKKO" approve "$id" >/dev/null 2>&1 || true
      fi
      sleep 0.5
    done
  else
    echo "run_web: pikko do didn't ask to start (exit $rc): $said" >&2
    phase=NotStarted
  fi
  [ -z "${PAP_WEB_DIAG:-}" ] || { echo "--- diag $mode-$task-$run: at the end" >&2; host_io; }
  local secs
  secs="$(python3 -c "import time; print(time.monotonic() - $t0)")"
  stop_pid "$HSAMP"; HSAMP=""
  stop_pid "$FSAMP"; FSAMP=""
  stop_pid "$CC_WATCH_PID"; CC_WATCH_PID=""
  cp "$TMP/page.log" "$OUT/pagelog/$mode-$task-$run.log"
  cp "$events" "$OUT/events/$mode-$task-$run.jsonl"
  record "$task" "$mode" "$run" "$phase" "$secs" "$asked"
  firefox_down
  mkdir -p "$OUT/firefox"
  cp "$TMP/ff.out" "$OUT/firefox/$mode-$task-$run.log"
}

# ---------------------------------------------------------------- the runs

# Runs alternate between the two ways (bridge, addon, bridge, ...), so a
# slow minute on a shared machine falls on both.
while IFS=$'\t' read -r task page goal; do
  for ((run = 1; run <= runs; run++)); do
    for mode in "${MODES[@]}"; do
      run_one "$task" "$page" "$goal" "$mode" "$run"
    done
  done
done <<<"$TASK_LINES"
stop_pid "$AGENTD_PID"
AGENTD_PID=""

python3 "$HERE/report_web.py" "$OUT" | tee "$OUT/report.md"
echo "run_web: everything is in $OUT" >&2
