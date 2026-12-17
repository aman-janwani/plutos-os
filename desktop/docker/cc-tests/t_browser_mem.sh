#!/usr/bin/env bash
# Plutos Browser, Task 45f: tabs sleep, and what they cost.
#   CC browser_mem              the tests below (run with PIKKO_DOCKER_MEMORY=8g)
#   t_browser_mem.sh --report   five local pages, PSS per busy tab and the
#                               network process (the numbers in design section 5)
#
# The tabs here are the sleep rig (apps/browser/examples/sleep-rig.rs): the
# browser's page context, its sleep.rs and the core's SleepPolicy, with tabs
# opened by this script, until the browser's own tabs (Task 45c) take them in.
# It names itself pikko-browser, so pikko-mem counts it as the Browser group.
# Pages come from desktop/docker/web-pages/heavy, each tab on its own
# loopback address (127.0.0.N) so each is a site of its own.
#
# woken_tab_keeps_history          an idle tab sleeps, its process ends, a click
#                                  brings back its page and its back list, with
#                                  the note "Reloaded to save memory"
# typed_text_stays_awake           a page that asks before closing (text typed
#                                  into it) is never put to sleep
# runaway_tab_stopped              a page that grows without end is stopped by
#                                  WebKit's limit and shows the stopped page with
#                                  Reload; the other tabs and the browser live on
# browser_mem_stays_under_budget   in an 8 GB container: ten heavy tabs one by
#                                  one, never more than 6 awake; with 5 busy tabs
#                                  pikko-mem's Browser group is under 1.5 GB PSS;
#                                  the browser is never killed
#
# Measured 17 December 2026 on the Ubuntu test PC (--report, release build,
# 8 GB container, WebKitGTK 2.52.6, software rendering): PSS per busy tab
# p50 185 MB, max 582 MB (article 41, images 39, hold 150 MB: 185, hold
# 300 MB: 334, a 20,000-row table: 582); network process 14 MB; the browser's
# own process 64 MB. Five tabs holding 150 MB each: Browser group 1,045 to
# 1,050 MB.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# Nothing here uses pikko-labwc's protocols: its test build when it is built,
# else its stock build (Ubuntu's own wlroots crashes now and then, see ci.yml),
# else Ubuntu's labwc.
unset RIG_TRUSTED
if [ ! -x "${RIG_LABWC:-/nonexistent}" ]; then
  RIG_LABWC="$PWD/os/pikko-labwc/out/stock/usr/bin/labwc"
  [ -x "$RIG_LABWC" ] || unset RIG_LABWC
fi

REPORT=0
[ "${1:-}" = --report ] && REPORT=1

BUDGET_MB=1536
STOPPED="This page used too much memory, so it was stopped."
RELOADED="Reloaded to save memory"
PORT=8765

TMP="$(mktemp -d /tmp/browser-mem.XXXXXX)"
APP_PID=""
cleanup() {
  [ -n "$APP_PID" ] && kill "$APP_PID" 2>/dev/null
  rig_down
  rm -rf "$TMP"
}
trap cleanup EXIT

# What the package will ship is a release build; measure that.
cargo build -q --release --locked --manifest-path desktop/Cargo.toml \
  -p pikko-browser --example sleep-rig
cargo build -q --release --locked --manifest-path desktop/Cargo.toml -p pikko-session --bin pikko-mem
APP="$PWD/desktop/target/release/examples/sleep-rig"
MEM="$PWD/desktop/target/release/pikko-mem"

python3 -m http.server "$PORT" --bind 0.0.0.0 --directory desktop/docker/web-pages/heavy \
  >"$TMP/http.log" 2>&1 &
RIG_PIDS+=("$!")
rig_wait "curl -sf http://127.0.0.1:$PORT/hold.html" 10 || { echo "FAIL: page server did not start"; exit 1; }

rig_up

url() { echo "http://127.0.0.$1:$PORT/$2"; }

DIR="$TMP/rig"
SEQ=0
# start_app [ENV=VALUE…]: a fresh sleep rig, waiting for its first state.
start_app() {
  stop_app
  rm -rf "$DIR"
  mkdir -p "$DIR"
  mkfifo "$DIR/cmd"
  SEQ=0
  env SLEEP_RIG_DIR="$DIR" "$@" "$APP" >>"$RIG_OUT/sleep-rig.log" 2>&1 &
  APP_PID=$!
  rig_wait '[ -s "$DIR/state.json" ]' 30 || { echo "FAIL: the sleep rig did not start"; tail -n 30 "$RIG_OUT/sleep-rig.log"; exit 1; }
}
stop_app() {
  if [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; then
    printf 'quit\n' >"$DIR/cmd" &
    rig_wait '! kill -0 "$APP_PID"' 10 || kill -9 "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
  APP_PID=""
}
# cmd WORDS…: one command, waiting until the rig has done it.
cmd() {
  SEQ=$((SEQ + 1))
  printf '%s\n' "$*" >"$DIR/cmd"
  rig_wait "[ \"\$(jq -r .seq '$DIR/state.json' 2>/dev/null)\" -ge $SEQ ]" 20 \
    || { echo "FAIL: the rig did not do: $*"; exit 1; }
}
st() { jq -r "$1" "$DIR/state.json"; }
tab() { st ".tabs[] | select(.id == $1) | $2"; }
awake_count() { st '[.tabs[] | select(.awake)] | length'; }
fail() {
  echo "FAIL $*"
  echo "--- state"
  jq -c '.tabs[] | {id, awake, front, title, url, note, asks, playing}' "$DIR/state.json" || true
  echo "--- the app's processes (pid name PSS kB)"
  if [ -n "$APP_PID" ]; then procs || true; fi
  echo "--- rig log"
  grep -v '^MESA' "$RIG_OUT/sleep-rig.log" | tail -n 30 || true
  exit 1
}
# The app's processes: "pid name pss_kb", for the app and everything below it.
procs() {
  python3 - "$APP_PID" <<'PY'
import os
import sys

root = int(sys.argv[1])
parent, name = {}, {}
for d in os.listdir("/proc"):
    if not d.isdigit():
        continue
    try:
        st = open(f"/proc/{d}/status").read()
    except OSError:
        continue
    f = dict(l.split(":\t", 1) for l in st.splitlines() if ":\t" in l)
    parent[int(d)] = int(f["PPid"].strip())
    name[int(d)] = f["Name"].strip()


def below(p):
    for _ in range(64):
        if p == root:
            return True
        p = parent.get(p, 0)
        if p == 0:
            return False
    return False


for p in sorted(parent):
    if not below(p):
        continue
    pss = 0
    try:
        for l in open(f"/proc/{p}/smaps_rollup"):
            if l.startswith("Pss:"):
                pss = int(l.split()[1])
    except OSError:
        pass
    print(p, name[p], pss)
PY
}
web_pids() { procs | awk '$2 == "WebKitWebProces" { print $1 }'; }
web_count() { web_pids | wc -l; }
app_alive() { kill -0 "$APP_PID" 2>/dev/null; }

# --- the measurement -----------------------------------------------------
if [ "$REPORT" = 1 ]; then
  start_app
  printf '%s\n' "page pid pss_mb" >"$TMP/report"
  n=10
  for page in "article.html|article ready" "table.html|table ready" "images.html|images ready" \
    "hold.html?mb=150|hold 150" "hold.html?mb=300|hold 300"; do
    path="${page%%|*}" title="${page#*|}"
    n=$((n + 1))
    before="$(web_pids | tr '\n' ' ')"
    cmd open "$(url "$n" "$path")"
    id="$(st '.front')"
    rig_wait "[ \"\$(jq -r '.tabs[] | select(.id == $id) | .title' '$DIR/state.json')\" = '$title' ]" 60 \
      || fail "report: $path did not finish"
    sleep 3
    new=""
    for p in $(web_pids); do
      case " $before " in *" $p "*) ;; *) new="$new $p" ;; esac
    done
    echo "$path:$new" >>"$TMP/new"
  done
  echo "Settling 20 s with five busy tabs."
  sleep 20
  procs >"$TMP/procs"
  echo "--- the app's processes (pid name PSS kB)"
  cat "$TMP/procs"
  echo "--- PSS per busy tab (its web process)"
  : >"$TMP/tabs"
  while IFS= read -r line; do
    path="${line%%:*}"
    for p in ${line#*:}; do
      kb="$(awk -v p="$p" '$1 == p { print $3 }' "$TMP/procs")"
      [ -n "$kb" ] || continue
      echo "$path pid $p: $((kb / 1024)) MB"
      echo "$kb" >>"$TMP/tabs"
    done
  done <"$TMP/new"
  sort -n "$TMP/tabs" -o "$TMP/tabs"
  count="$(wc -l <"$TMP/tabs")"
  p50="$(awk -v n="$count" 'NR == int((n + 1) / 2) { print int($1 / 1024) }' "$TMP/tabs")"
  max="$(tail -n 1 "$TMP/tabs" | awk '{ print int($1 / 1024) }')"
  net="$(awk '$2 == "WebKitNetworkPr" { s += $3 } END { print int(s / 1024) }' "$TMP/procs")"
  ui="$(awk -v p="$APP_PID" '$1 == p { print int($3 / 1024) }' "$TMP/procs")"
  echo "--- summary"
  echo "busy tabs: $count, PSS p50 $p50 MB, max $max MB"
  echo "network process: $net MB; browser process (UI): $ui MB"
  "$MEM" --json | jq -c '{browser_mb: .groups_mb.browser, sentence}'
  echo "machine: $(nproc) CPUs, $(awk '/MemTotal/ { print int($2 / 1024) }' /proc/meminfo) MB; cgroup limit: $(cat /sys/fs/cgroup/memory.max 2>/dev/null || echo none)"
  echo "WebKitGTK: $(pkg-config --modversion webkitgtk-6.0 2>/dev/null || echo unknown); software rendering (rig.env)"
  exit 0
fi

# --- woken_tab_keeps_history ---------------------------------------------
# Only the ticks this test asks for.
start_app SLEEP_RIG_TICK_MS=3600000
cmd open "$(url 2 'hold.html?mb=1&p=1')"
rig_wait '[ "$(tab 1 .title)" = "hold 1" ]' 30 || fail "woken_tab_keeps_history: first page"
cmd go 1 "$(url 2 'hold.html?mb=1&p=2')"
rig_wait '[ "$(tab 1 .title)" = "hold 1" ] && tab 1 .url | grep -q "p=2"' 30 \
  || fail "woken_tab_keeps_history: second page"
cmd open "$(url 3 article.html)"
rig_wait '[ "$(tab 2 .title)" = "article ready" ]' 30 || fail "woken_tab_keeps_history: second tab"
rig_wait '[ "$(web_count)" -ge 2 ]' 20 || fail "woken_tab_keeps_history: two web processes"
before="$(web_count)"
# Nine minutes in the background: still awake.
cmd advance 540000
cmd tick
sleep 1
[ "$(tab 1 .awake)" = true ] || fail "woken_tab_keeps_history: asleep after 9 minutes"
# Ten: asleep, and its process gone.
cmd advance 60000
cmd tick
rig_wait '[ "$(tab 1 .awake)" = false ]' 15 || fail "woken_tab_keeps_history: awake after 10 minutes"
rig_wait '[ "$(web_count)" -lt '"$before"' ]' 20 \
  || fail "woken_tab_keeps_history: its web process lives on ($(web_count) of $before)"
[ "$(tab 2 .awake)" = true ] || fail "woken_tab_keeps_history: the front tab slept"
# The click: the same page, the same back list, and the note.
cmd front 1
rig_wait '[ "$(tab 1 .awake)" = true ] && [ "$(tab 1 .title)" = "hold 1" ]' 30 \
  || fail "woken_tab_keeps_history: did not wake"
tab 1 .url | grep -q 'p=2' || fail "woken_tab_keeps_history: woke on another page"
tab 1 '.back[-1]' | grep -q 'p=1' || fail "woken_tab_keeps_history: lost its back list"
[ "$(tab 1 .note)" = "$RELOADED" ] || fail "woken_tab_keeps_history: no note"
# Going back works from the restored list.
cmd back 1
rig_wait 'tab 1 .url | grep -q "p=1"' 20 || fail "woken_tab_keeps_history: back"
echo "PASS woken_tab_keeps_history"

# --- typed_text_stays_awake ----------------------------------------------
start_app SLEEP_RIG_TICK_MS=3600000
cmd open "$(url 4 leave.html)"
rig_wait '[ "$(tab 1 .title)" = leave ]' 30 || fail "typed_text_stays_awake: page"
# The window is mapped and focused before the keys come.
sleep 2
rig_type "unsent words"
rig_wait '[ "$(tab 1 .title)" = "leave unsent words" ]' 20 || fail "typed_text_stays_awake: typing"
cmd open "$(url 5 article.html)"
cmd advance 700000
cmd tick
rig_wait '[ "$(tab 1 .asks)" = true ]' 15 || fail "typed_text_stays_awake: never asked"
[ "$(tab 1 .awake)" = true ] || fail "typed_text_stays_awake: put to sleep"
[ "$(tab 1 .title)" = "leave unsent words" ] || fail "typed_text_stays_awake: text lost"
cmd advance 700000
cmd tick
sleep 2
[ "$(tab 1 .awake)" = true ] || fail "typed_text_stays_awake: asleep at the second look"
echo "PASS typed_text_stays_awake"

# A tab playing sound stays awake, when the rig can play sound at all.
start_app SLEEP_RIG_TICK_MS=3600000
cmd open "$(url 6 sound.html)"
rig_wait '[ "$(tab 1 .title)" = "sound waiting" ]' 30 || fail "sound_tab_stays_awake: page"
sleep 2
rig_type "s"
if rig_wait '[ "$(tab 1 .playing)" = true ]' 20; then
  cmd open "$(url 7 article.html)"
  cmd advance 700000
  cmd tick
  sleep 3
  [ "$(tab 1 .awake)" = true ] || fail "sound_tab_stays_awake: put to sleep"
  echo "PASS sound_tab_stays_awake"
else
  echo "SKIP sound_tab_stays_awake: WebKit never said the page plays (title: $(tab 1 .title)); the policy test covers it"
fi

# --- runaway_tab_stopped -------------------------------------------------
start_app
cmd open "$(url 8 'hold.html?mb=50')"
rig_wait '[ "$(tab 1 .title)" = "hold 50" ]' 30 || fail "runaway_tab_stopped: first tab"
cmd open "$(url 9 article.html)"
rig_wait '[ "$(tab 2 .title)" = "article ready" ]' 30 || fail "runaway_tab_stopped: second tab"
cmd open "$(url 10 grow.html)"
if ! rig_wait '[ "$(tab 3 .stopped)" = true ]' 120; then
  fail "runaway_tab_stopped: the growing page was never stopped (title $(tab 3 .title))"
fi
app_alive || fail "runaway_tab_stopped: the browser died"
[ "$(tab 3 .note)" = "$STOPPED" ] || fail "runaway_tab_stopped: no note"
rig_wait '[ "$(tab 3 .page)" = stopped ]' 15 || fail "runaway_tab_stopped: the stopped page is not shown"
tab 3 .reload | grep -q 'grow.html' || fail "runaway_tab_stopped: no Reload"
if [ "$(tab 1 .title)" != "hold 50" ] || [ "$(tab 1 .awake)" != true ]; then fail "runaway_tab_stopped: tab 1 harmed"; fi
if [ "$(tab 2 .title)" != "article ready" ] || [ "$(tab 2 .awake)" != true ]; then fail "runaway_tab_stopped: tab 2 harmed"; fi
cmd front 1
cmd front 2
sleep 1
if [ "$(tab 1 .title)" != "hold 50" ] || [ "$(tab 2 .title)" != "article ready" ]; then fail "runaway_tab_stopped: other tabs"; fi
echo "PASS runaway_tab_stopped"

# --- browser_mem_stays_under_budget --------------------------------------
limit="$(cat /sys/fs/cgroup/memory.max 2>/dev/null || echo max)"
if [ "$limit" != 8589934592 ]; then
  fail "browser_mem_stays_under_budget: needs PIKKO_DOCKER_MEMORY=8g (memory.max is $limit)"
fi
start_app
# Ten heavy tabs, one by one. The first five hold 300 to 100 MB; the last
# five, which stay awake, hold 150 MB each and keep drawing.
sizes=(300 250 200 150 100 150 150 150 150 150)
for i in "${!sizes[@]}"; do
  mb="${sizes[$i]}"
  cmd open "$(url $((20 + i)) "hold.html?mb=$mb")"
  id="$(st .front)"
  rig_wait "[ \"\$(tab $id .title)\" = 'hold $mb' ]" 60 || fail "browser_mem_stays_under_budget: tab $id ($mb MB)"
  # The policy runs on every new tab; give a try_close time to answer.
  rig_wait '[ "$(awake_count)" -le 6 ] && [ "$(st "[.tabs[] | select(.asking)] | length")" -eq 0 ]' 15 \
    || fail "browser_mem_stays_under_budget: $(awake_count) awake after tab $id"
  app_alive || fail "browser_mem_stays_under_budget: the browser died at tab $id"
  echo "tab $id ($mb MB): $(awake_count) awake, $(web_count) web processes"
done
[ "$(awake_count)" -le 6 ] || fail "browser_mem_stays_under_budget: $(awake_count) awake"
rig_wait '[ "$(web_count)" -le 7 ]' 20 || fail "browser_mem_stays_under_budget: $(web_count) web processes for 6 awake tabs"
# Five busy tabs: the oldest awake one sleeps too.
oldest="$(st '[.tabs[] | select(.awake and (.front | not))] | sort_by(.last_shown_ms) | .[0].id')"
cmd sleep "$oldest"
rig_wait '[ "$(awake_count)" -eq 5 ]' 15 || fail "browser_mem_stays_under_budget: tab $oldest did not sleep"
rig_wait '[ "$(web_count)" -le 6 ]' 20 || fail "browser_mem_stays_under_budget: $(web_count) web processes for 5 awake tabs"
sleep 15
procs >"$TMP/procs"
cat "$TMP/procs"
json="$("$MEM" --json)"
echo "$json" | jq -c '{groups_mb, sentence}'
browser_mb="$(echo "$json" | jq -r .groups_mb.browser)"
[ "$browser_mb" -gt 0 ] || fail "browser_mem_stays_under_budget: pikko-mem found no Browser group"
for id in $(st '.tabs[] | select(.awake) | .id'); do
  case "$(tab "$id" .title)" in "hold "*) ;; *) fail "browser_mem_stays_under_budget: tab $id is not busy" ;; esac
done
app_alive || fail "browser_mem_stays_under_budget: the browser died"
if [ "$browser_mb" -ge "$BUDGET_MB" ]; then
  fail "browser_mem_stays_under_budget: Browser group $browser_mb MB >= $BUDGET_MB MB"
fi
echo "PASS browser_mem_stays_under_budget (Browser group $browser_mb MB with 5 busy tabs)"
