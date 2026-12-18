#!/usr/bin/env bash
# Plutos Browser, Task 45f: tabs sleep, and what they cost.
#   CC browser_mem              the tests below (run with PIKKO_DOCKER_MEMORY=8g)
#   t_browser_mem.sh --report   five local pages, PSS per busy tab and the
#                               network process (the numbers in design section 5)
# BROWSER_MEM_ONLY="name …" runs only those tests (the budget test needs 8g).
#
# The tabs here are the sleep rig (apps/browser/examples/sleep-rig.rs): the
# browser's page context, its sleep.rs, its web process extension
# (pikko-browser-pages, which reports each page's memory) and the core's
# SleepPolicy, with tabs opened by this script, until the browser's own tabs
# (Task 45c) take them in. It names itself pikko-browser, so pikko-mem counts
# it as the Browser group. Pages come from desktop/docker/web-pages/heavy
# (served by web-pages/serve.py), each tab on its own loopback address
# (127.0.0.N) so each is a site of its own.
#
# woken_tab_keeps_history          an idle tab sleeps, its process ends, a click
#                                  brings back its page and its back list, with
#                                  the note "Reloaded to save memory"
# typed_text_stays_awake           text typed into a page with no beforeunload
#                                  keeps it awake
# space_scroll_does_not_keep_awake keys that only scroll a page are not text:
#                                  the tab still sleeps
# sound_tab_stays_awake            a tab playing sound stays awake
# muted_video_stays_awake          a muted video that plays keeps its tab awake
# call_without_sound_stays_awake   camera and microphone on, no sound: awake
# upload_stays_awake               a tab sending a body stays awake
# woken_form_page_is_not_sent_again  a page that came from a POST is never sent
#                                  again by waking: "Reload to send the form
#                                  again?", and only Reload sends it
# same_site_worker_survives_sleep  two tabs of one site share a shared worker
#                                  and a service worker; ending the first tab's
#                                  process, outright or by sleep, leaves the
#                                  other's workers running (WebKit doesn't run
#                                  them in a page's process)
# front_heavy_page_is_left_alone   the 20,000-row table (about 580 MB) in front:
#                                  never stopped, no notice
# front_tab_over_the_limit_gets_a_notice  a page over 1,024 MB in front gets
#                                  "This page is using a lot of memory" and is
#                                  never stopped; sent to the back, it is, after
#                                  30 s of grace
# runaway_tab_stopped              a page that grows without end in the back is
#                                  stopped, and its page shows Reload; the other
#                                  tabs and the browser live on
# runaway_stopped_without_extension  with the memory watch missing, the browser
#                                  says so and WebKit's own limit (1.5 times)
#                                  stops the growing page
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
# shellcheck disable=SC2034 # used inside rig_wait's quoted commands
HEAVY="This page is using a lot of memory"
RESUBMIT="Reload to send the form again?"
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
cargo build -q --release --locked --manifest-path desktop/Cargo.toml -p pikko-browser --example sleep-rig
cargo build -q --release --locked --manifest-path desktop/Cargo.toml -p pikko-browser-pages --lib
cargo build -q --release --locked --manifest-path desktop/Cargo.toml -p pikko-session --bin pikko-mem
APP="$PWD/desktop/target/release/examples/sleep-rig"
MEM="$PWD/desktop/target/release/pikko-mem"
# WebKit loads every library in the folder: only ours goes in.
EXT="$TMP/extensions"
mkdir -p "$EXT"
cp "$PWD/desktop/target/release/libpikko_browser_pages.so" "$EXT/"

python3 desktop/docker/web-pages/serve.py "$PORT" >"$TMP/http.log" 2>&1 &
RIG_PIDS+=("$!")
rig_wait "curl -sf http://127.0.0.1:$PORT/hold.html" 10 || { echo "FAIL: page server did not start"; exit 1; }
posts() { curl -sf "http://127.0.0.1:$PORT/posts"; }

rig_up

url() { echo "http://127.0.0.$1:$PORT/$2"; }
want() { [ -z "${BROWSER_MEM_ONLY:-}" ] || [[ " $BROWSER_MEM_ONLY " == *" $1 "* ]]; }

DIR="$TMP/rig"
SEQ=0
# start_app [ENV=VALUE…]: a fresh sleep rig, waiting for its first state.
start_app() {
  stop_app
  rm -rf "$DIR"
  mkdir -p "$DIR"
  mkfifo "$DIR/cmd"
  SEQ=0
  env SLEEP_RIG_DIR="$DIR" SLEEP_RIG_EXTENSIONS="$EXT" "$@" "$APP" >>"$RIG_OUT/sleep-rig.log" 2>&1 &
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
# title_num ID: the first number in the tab's title after WORD (e.g. "shared").
title_num() { tab "$1" .title | sed -n "s/.*$2 \([0-9][0-9]*\).*/\1/p"; }
fail() {
  echo "FAIL $*"
  echo "--- state"
  jq -c '.tabs[] | {id, awake, front, title, url, note, asks, typed, playing, capturing, uploading, memory_kb}' "$DIR/state.json" || true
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
# stays_awake NAME ID: ID, in the back, is still awake after 11 idle minutes.
stays_awake() {
  cmd advance 700000
  cmd tick
  sleep 3
  [ "$(tab "$2" .awake)" = true ] || fail "$1: put to sleep"
  echo "PASS $1"
}

# --- the measurement -----------------------------------------------------
if [ "$REPORT" = 1 ]; then
  start_app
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
  echo "--- what each page reported (the extension's own PSS)"
  jq -r '.tabs[] | "\(.title): \((.memory_kb // 0) / 1024 | floor) MB"' "$DIR/state.json"
  echo "--- summary"
  echo "busy tabs: $count, PSS p50 $p50 MB, max $max MB"
  echo "network process: $net MB; browser process (UI): $ui MB"
  "$MEM" --json | jq -c '{browser_mb: .groups_mb.browser, sentence}'
  echo "machine: $(nproc) CPUs, $(awk '/MemTotal/ { print int($2 / 1024) }' /proc/meminfo) MB; cgroup limit: $(cat /sys/fs/cgroup/memory.max 2>/dev/null || echo none)"
  echo "WebKitGTK: $(pkg-config --modversion webkitgtk-6.0 2>/dev/null || echo unknown); software rendering (rig.env)"
  exit 0
fi

# --- woken_tab_keeps_history ---------------------------------------------
if want woken_tab_keeps_history; then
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
fi

# --- typed_text_stays_awake ----------------------------------------------
if want typed_text_stays_awake; then
  start_app SLEEP_RIG_TICK_MS=3600000
  cmd open "$(url 4 notes.html)"
  rig_wait '[ "$(tab 1 .title)" = notes ]' 30 || fail "typed_text_stays_awake: page"
  # The window is mapped and focused before the keys come.
  sleep 2
  rig_type "unsent words"
  rig_wait '[ "$(tab 1 .title)" = "notes unsent words" ]' 20 || fail "typed_text_stays_awake: typing"
  [ "$(tab 1 .typed)" = true ] || fail "typed_text_stays_awake: the keys were not seen"
  cmd open "$(url 5 article.html)"
  stays_awake typed_text_stays_awake 1
  [ "$(tab 1 .title)" = "notes unsent words" ] || fail "typed_text_stays_awake: text lost"
fi

# --- space_scroll_does_not_keep_awake ------------------------------------
if want space_scroll_does_not_keep_awake; then
  start_app SLEEP_RIG_TICK_MS=3600000
  cmd open "$(url 11 article.html)"
  rig_wait '[ "$(tab 1 .title)" = "article ready" ]' 30 || fail "space_scroll_does_not_keep_awake: page"
  sleep 2
  rig_type "   jk"
  rig_key Page_Down
  rig_key Down
  sleep 1
  [ "$(tab 1 .typed)" = false ] || fail "space_scroll_does_not_keep_awake: scrolling counted as text"
  cmd open "$(url 12 article.html)"
  cmd advance 700000
  cmd tick
  rig_wait '[ "$(tab 1 .awake)" = false ]' 15 || fail "space_scroll_does_not_keep_awake: kept awake"
  echo "PASS space_scroll_does_not_keep_awake"
fi

# --- sound_tab_stays_awake -----------------------------------------------
if want sound_tab_stays_awake; then
  start_app SLEEP_RIG_TICK_MS=3600000
  cmd open "$(url 6 sound.html)"
  rig_wait '[ "$(tab 1 .title)" = "sound waiting" ]' 30 || fail "sound_tab_stays_awake: page"
  sleep 2
  rig_type "s"
  rig_wait '[ "$(tab 1 .playing)" = true ]' 20 \
    || fail "sound_tab_stays_awake: never played (title: $(tab 1 .title))"
  cmd open "$(url 7 article.html)"
  stays_awake sound_tab_stays_awake 1
fi

# --- muted_video_stays_awake ---------------------------------------------
if want muted_video_stays_awake; then
  start_app SLEEP_RIG_TICK_MS=3600000
  cmd open "$(url 40 muted.html)"
  rig_wait '[ "$(tab 1 .title)" = "muted playing" ]' 30 \
    || fail "muted_video_stays_awake: the video never played (title: $(tab 1 .title))"
  rig_wait '[ "$(tab 1 .playing)" = true ]' 10 || fail "muted_video_stays_awake: not seen as playing"
  cmd open "$(url 41 article.html)"
  stays_awake muted_video_stays_awake 1
fi

# --- call_without_sound_stays_awake --------------------------------------
if want call_without_sound_stays_awake; then
  # The rig's mock camera and microphone, allowed when asked.
  start_app SLEEP_RIG_TICK_MS=3600000 SLEEP_RIG_MOCK_CAPTURE=1
  cmd open "$(url 42 call.html)"
  rig_wait '[ "$(tab 1 .title)" = "call on" ]' 30 \
    || fail "call_without_sound_stays_awake: no call (title: $(tab 1 .title))"
  rig_wait '[ "$(tab 1 .capturing)" = true ]' 10 || fail "call_without_sound_stays_awake: capture not seen"
  if [ "$(tab 1 .playing)" = true ]; then echo "note: the muted call counts as playing media too"; fi
  cmd open "$(url 43 article.html)"
  stays_awake call_without_sound_stays_awake 1
fi

# --- upload_stays_awake --------------------------------------------------
if want upload_stays_awake; then
  start_app SLEEP_RIG_TICK_MS=3600000
  cmd open "$(url 44 upload.html)"
  rig_wait '[ "$(tab 1 .uploading)" = true ]' 30 \
    || fail "upload_stays_awake: the upload was not seen (title: $(tab 1 .title))"
  cmd open "$(url 45 article.html)"
  stays_awake upload_stays_awake 1
  [ "$(tab 1 .title)" = uploading ] || fail "upload_stays_awake: the upload ended early ($(tab 1 .title))"
fi

# --- woken_form_page_is_not_sent_again -----------------------------------
if want woken_form_page_is_not_sent_again; then
  start_app SLEEP_RIG_TICK_MS=3600000
  sent="$(posts)"
  cmd open "$(url 46 form.html)"
  rig_wait '[ "$(tab 1 .title)" = "posted $((sent + 1))" ]' 30 \
    || fail "woken_form_page_is_not_sent_again: the form was not sent (title: $(tab 1 .title))"
  cmd open "$(url 47 article.html)"
  cmd advance 700000
  cmd tick
  rig_wait '[ "$(tab 1 .awake)" = false ]' 15 || fail "woken_form_page_is_not_sent_again: did not sleep"
  cmd front 1
  rig_wait '[ "$(tab 1 .note)" = "$RESUBMIT" ]' 20 \
    || fail "woken_form_page_is_not_sent_again: no \"$RESUBMIT\" (note: $(tab 1 .note))"
  sleep 3
  [ "$(posts)" = "$((sent + 1))" ] || fail "woken_form_page_is_not_sent_again: sent again by waking ($(posts) POSTs)"
  # Reload, the person's own choice, sends it.
  cmd reload 1
  rig_wait '[ "$(posts)" = "$((sent + 2))" ]' 20 || fail "woken_form_page_is_not_sent_again: Reload did not send"
  rig_wait '[ "$(tab 1 .note)" = null ]' 10 || fail "woken_form_page_is_not_sent_again: the bar stayed"
  echo "PASS woken_form_page_is_not_sent_again"
fi

# --- same_site_worker_survives_sleep -------------------------------------
if want same_site_worker_survives_sleep; then
  # rising ID WORD: the number after WORD in tab ID's title goes up.
  rising() {
    local a b
    a="$(title_num "$1" "$2")"
    sleep 2
    b="$(title_num "$1" "$2")"
    [ -n "$a" ] && [ -n "$b" ] && [ "$b" -gt "$a" ]
  }
  two_tabs() {
    start_app SLEEP_RIG_TICK_MS=3600000
    cmd open "$(url 30 shared.html)"
    rig_wait '[ -n "$(title_num 1 sw)" ] && [ "$(title_num 1 shared)" -gt 0 ]' 30 \
      || fail "same_site_worker_survives_sleep: first tab (title: $(tab 1 .title))"
    cmd open "$(url 30 'shared.html?b')"
    rig_wait '[ -n "$(title_num 2 sw)" ] && [ "$(title_num 2 shared)" -gt 0 ]' 30 \
      || fail "same_site_worker_survives_sleep: second tab (title: $(tab 2 .title))"
  }
  # Ending the first tab's process outright leaves the other tab's workers
  # running: WebKit doesn't run them in that page's process.
  two_tabs
  sw_before="$(title_num 2 sw)"
  cmd end 1
  sleep 4
  rising 2 shared || fail "same_site_worker_survives_sleep: the shared worker died with the first tab's process"
  sw_after="$(title_num 2 sw)"
  [ -n "$sw_after" ] && [ "$sw_after" -gt "$sw_before" ] \
    || fail "same_site_worker_survives_sleep: the service worker started again with the first tab's process ($sw_before -> $sw_after)"
  # Sleep ends the first tab's process too, and the workers go on.
  two_tabs
  before="$(web_count)"
  sw_before="$(title_num 2 sw)"
  cmd advance 700000
  cmd tick
  rig_wait '[ "$(tab 1 .awake)" = false ]' 15 || fail "same_site_worker_survives_sleep: did not sleep"
  rig_wait '[ "$(web_count)" -lt '"$before"' ]' 20 \
    || fail "same_site_worker_survives_sleep: the sleeping tab's process lives on ($(web_count) of $before)"
  sleep 3
  rising 2 shared || fail "same_site_worker_survives_sleep: the shared worker stopped ($(tab 2 .title))"
  sw_after="$(title_num 2 sw)"
  [ "$sw_after" -gt "$sw_before" ] || fail "same_site_worker_survives_sleep: the service worker started again ($sw_before -> $sw_after)"
  echo "PASS same_site_worker_survives_sleep"
fi

# --- front_heavy_page_is_left_alone --------------------------------------
if want front_heavy_page_is_left_alone; then
  start_app
  cmd open "$(url 50 table.html)"
  rig_wait '[ "$(tab 1 .title)" = "table ready" ]' 60 || fail "front_heavy_page_is_left_alone: page"
  rig_wait '[ "$(tab 1 .memory_kb // 0)" -gt 307200 ]' 20 \
    || fail "front_heavy_page_is_left_alone: no memory report over 300 MB ($(tab 1 .memory_kb))"
  sleep 30
  [ "$(tab 1 .stopped)" = false ] || fail "front_heavy_page_is_left_alone: stopped"
  [ "$(tab 1 .note)" = null ] || fail "front_heavy_page_is_left_alone: note $(tab 1 .note)"
  [ "$(tab 1 .title)" = "table ready" ] || fail "front_heavy_page_is_left_alone: the page changed"
  echo "PASS front_heavy_page_is_left_alone ($(($(tab 1 .memory_kb) / 1024)) MB)"
fi

# --- front_tab_over_the_limit_gets_a_notice ------------------------------
if want front_tab_over_the_limit_gets_a_notice; then
  start_app
  cmd open "$(url 51 'hold.html?mb=1100')"
  rig_wait '[ "$(tab 1 .title)" = "hold 1100" ]' 90 || fail "front_tab_over_the_limit_gets_a_notice: page"
  rig_wait '[ "$(tab 1 .note)" = "$HEAVY" ]' 20 \
    || fail "front_tab_over_the_limit_gets_a_notice: no notice ($(tab 1 .memory_kb) kB)"
  sleep 12
  if [ "$(tab 1 .stopped)" != false ] || [ "$(tab 1 .title)" != "hold 1100" ]; then
    fail "front_tab_over_the_limit_gets_a_notice: the front tab was stopped"
  fi
  # Sent to the back, it is stopped, after 30 s of grace.
  cmd open "$(url 52 article.html)"
  sleep 20
  [ "$(tab 1 .stopped)" = false ] || fail "front_tab_over_the_limit_gets_a_notice: stopped within its grace"
  rig_wait '[ "$(tab 1 .stopped)" = true ]' 40 || fail "front_tab_over_the_limit_gets_a_notice: not stopped in the back"
  echo "PASS front_tab_over_the_limit_gets_a_notice"
fi

# --- runaway_tab_stopped -------------------------------------------------
if want runaway_tab_stopped; then
  start_app
  cmd open "$(url 8 'hold.html?mb=50')"
  rig_wait '[ "$(tab 1 .title)" = "hold 50" ]' 30 || fail "runaway_tab_stopped: first tab"
  cmd open "$(url 10 grow.html)"
  rig_wait 'tab 2 .title | grep -q "^grow "' 30 || fail "runaway_tab_stopped: the growing page"
  # It grows on in the back.
  cmd open "$(url 9 article.html)"
  rig_wait '[ "$(tab 3 .title)" = "article ready" ]' 30 || fail "runaway_tab_stopped: third tab"
  rig_wait '[ "$(tab 2 .stopped)" = true ]' 120 \
    || fail "runaway_tab_stopped: the growing page was never stopped (title $(tab 2 .title))"
  echo "runaway_tab_stopped: stopped at about $(tab 2 .memory_kb) kB"
  app_alive || fail "runaway_tab_stopped: the browser died"
  [ "$(tab 2 .note)" = "$STOPPED" ] || fail "runaway_tab_stopped: no note"
  # The page itself: its words and its Reload link, read from the page.
  cmd front 2
  rig_wait '[ "$(tab 2 .title)" = "Page stopped" ]' 15 || fail "runaway_tab_stopped: the stopped page is not shown"
  cmd probe 2
  rig_wait 'tab 2 .probe | grep -q "Reload"' 10 || fail "runaway_tab_stopped: probe ($(tab 2 .probe))"
  probe="$(tab 2 .probe)"
  printf '%s' "$probe" | grep -q "$STOPPED" || fail "runaway_tab_stopped: the page lacks its words ($probe)"
  printf '%s' "$probe" | grep -q 'Reload -> http://127.0.0.10:8765/grow.html' \
    || fail "runaway_tab_stopped: no Reload link to the page ($probe)"
  if [ "$(tab 1 .title)" != "hold 50" ] || [ "$(tab 1 .awake)" != true ]; then fail "runaway_tab_stopped: tab 1 harmed"; fi
  if [ "$(tab 3 .title)" != "article ready" ] || [ "$(tab 3 .awake)" != true ]; then fail "runaway_tab_stopped: tab 3 harmed"; fi
  echo "PASS runaway_tab_stopped"
fi

# --- runaway_stopped_without_extension -----------------------------------
if want runaway_stopped_without_extension; then
  mkdir -p "$TMP/no-extensions"
  touch "$RIG_OUT/sleep-rig.log"
  log_before="$(wc -l <"$RIG_OUT/sleep-rig.log")"
  start_app SLEEP_RIG_EXTENSIONS="$TMP/no-extensions"
  rig_wait "tail -n +$((log_before + 1)) '$RIG_OUT/sleep-rig.log' | grep -q 'memory watch is missing'" 10 \
    || fail "runaway_stopped_without_extension: the missing extension was not said"
  cmd open "$(url 13 'hold.html?mb=50')"
  rig_wait '[ "$(tab 1 .title)" = "hold 50" ]' 30 || fail "runaway_stopped_without_extension: first tab"
  cmd open "$(url 14 grow.html)"
  rig_wait 'tab 2 .title | grep -q "^grow "' 30 || fail "runaway_stopped_without_extension: the growing page"
  cmd open "$(url 15 article.html)"
  [ "$(tab 2 .memory_kb)" = null ] || fail "runaway_stopped_without_extension: a memory report came anyway"
  rig_wait '[ "$(tab 2 .stopped)" = true ]' 150 \
    || fail "runaway_stopped_without_extension: WebKit never stopped the growing page (title $(tab 2 .title))"
  app_alive || fail "runaway_stopped_without_extension: the browser died"
  [ "$(tab 1 .title)" = "hold 50" ] || fail "runaway_stopped_without_extension: tab 1 harmed"
  echo "PASS runaway_stopped_without_extension"
fi

# --- browser_mem_stays_under_budget --------------------------------------
if want browser_mem_stays_under_budget; then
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
fi
