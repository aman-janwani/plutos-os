#!/usr/bin/env bash
# Saved passwords in Plutos Browser (Task 45i, D1) on a live session: the
# test's own gnome-keyring (unlocked, a throwaway password, a temporary HOME),
# a local sign-in page, the real helper (helper_session.py with a fake guard),
# the real shell, agentd with a scripted pretend model, and the fill rig
# (desktop/apps/browser/examples/fill_rig.rs): the browser's fill code in a
# window of its own, until Task 45b's window and chrome exist. The rig's
# commands FIFO stands in for the chrome's key icon and save bar, and its
# --bridge-log file for what the chrome is sent.
#   save_offered_after_a_persons_submit   (typed with the keyboard; a new page
#                                          drops the offer; "Save" puts it in
#                                          the keyring)
#   fill_needs_a_real_click               (a script in the page that focuses
#                                          the field, dispatches events, submits
#                                          and posts to the fill world offers
#                                          nothing and fills nothing, also right
#                                          after the person typed elsewhere; the
#                                          person's click on the field offers the
#                                          key icon, the key icon opens the fill
#                                          window, and their click on Fill fills
#                                          the visible field)
#   fill_window_has_its_own_never_show_id
#   frame_of_another_site_gets_nothing     (a login form in a frame of another
#                                          site: no key icon, no save offer,
#                                          and Fill fills nothing there)
#   assistant_click_on_fill_window_is_refused (agentd's screenshot loop clicks
#                                          the fill window's centre: refused
#                                          with the never-show reason, nothing
#                                          filled)
#   enter_fills_as_a_click_does           (ADR-0037: the person's Enter in the
#                                          fill window fills the visible field,
#                                          as their click on Fill does; the
#                                          assistant's Enter, with the fill
#                                          window holding the keyboard, is
#                                          refused with the never-show reason
#                                          and fills nothing)
#   private_never_offers_or_fills
#   save_bar_is_not_in_the_chrome_tree    (static until Tasks 45b and 45g: the
#                                          save bar's root carries data-pap-omit)
#   secret_never_in_a_log_or_bridge_message
# A person's click is a click at a point through the helper's virtual pointer
# (helper_session.py), outside any assistant session.
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=lib.sh
. desktop/docker/cc-tests/lib.sh

TMP="$(mktemp -d /tmp/cc-passwords.XXXXXX)"
SESS_PID=""
RIG_PID=""
AGENTD_PID=""
CC_WATCH_PID=""
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/rig-*.log "$TMP/keyring.log" "$TMP/sess.err" "$TMP/agentd.log" "$TMP"/events-*.jsonl "$TMP"/dump/*/history.txt "$RIG_OUT/labwc.log"; do echo "--- $f"; tail -n 40 "$f" >&2 2>/dev/null; done; echo "--- server"; tail -n 20 "$TMP/server.log" >&2; }; exec 6>&- 7>&- 8<&- 2>/dev/null; [ -z "$RIG_PID" ] || kill "$RIG_PID" 2>/dev/null; [ -z "$SESS_PID" ] || kill "$SESS_PID" 2>/dev/null; [ -z "$CC_WATCH_PID" ] || kill "$CC_WATCH_PID" 2>/dev/null; [ -z "$AGENTD_PID" ] || kill "$AGENTD_PID" 2>/dev/null; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
BROWSER=org.pikkoos.Browser
PRIVATE=org.pikkoos.Browser.Private
FILL=org.pikkoos.Browser.Fill
NOT_ALLOWED="I'm not allowed to use that app or window."
# This run's own password, so a hit anywhere below is this run's leak. Never echoed.
TEST_PW="pw-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"
PORT=18451
ORIGIN="http://127.0.0.1:$PORT"
# A second origin, for a login form in a frame of another site.
FRAME_PORT=18452
FRAME_ORIGIN="http://127.0.0.1:$FRAME_PORT"

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-cli
cargo build --quiet --manifest-path core/Cargo.toml -p agentd --features test-hooks
cargo build --quiet --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks --example fill_rig
PROBE="$PWD/core/target/debug/examples/probe"
HELPER="$PWD/core/target/debug/pikko-input-helper"
PIKKO="$PWD/core/target/debug/pikko"
AGENTD_BIN="$PWD/core/target/debug/agentd"
FILL_RIG="$PWD/desktop/target/debug/examples/fill_rig"

mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$BROWSER">
      <action name="MoveTo" x="100" y="60"/>
    </windowRule>
    <windowRule identifier="$PRIVATE">
      <action name="MoveTo" x="100" y="60"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML

export GTK_A11Y=atspi
rig_up --trusted --labwc-config "$TMP/cfg"
export XDG_SESSION_TYPE=wayland HOME="$TMP/home" XDG_DATA_HOME="$TMP/home/.local/share"
mkdir -p "$XDG_DATA_HOME"
echo '[]' >"$TMP/pw-dump.json"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
shell_start

# ---- the test's own keyring, unlocked
rig_spawn sh -c 'printf %s throwaway-test-keyring | exec gnome-keyring-daemon --foreground --unlock --components=secrets' >"$TMP/keyring.log" 2>&1
rig_wait 'rig_bus_has session org.freedesktop.secrets' 20 || { echo "the test keyring did not start" >&2; exit 1; }
lookup() { # USER: what the keyring holds for $ORIGIN and USER
  secret-tool lookup xdg:schema org.pikkoos.Browser.Login origin "$ORIGIN" user "$1" 2>/dev/null || true
}

# ---- the sign-in page. It reports, by asking for /report?…, where its fields
# are and what happened; it says "filled" in its title when both fields hold
# this run's sign-in. With #hostile it tries everything a page can.
mkdir -p "$TMP/www"
cat >"$TMP/www/login.html" <<'HTML'
<!doctype html>
<html><head><meta charset="utf-8"><title>Sign in</title>
<style>
  body { margin: 0; font: 16px sans-serif; }
  form { position: absolute; left: 40px; top: 40px; }
  input, button { display: block; width: 320px; height: 36px; margin: 0 0 18px 0; }
  #q { position: absolute; left: 440px; top: 40px; }
  #h { position: absolute; left: 0; top: 0; width: 1px; height: 1px; margin: 0; opacity: 0; }
</style></head>
<body>
<form id="f" action="/signed-in" method="post">
  <input id="u" name="user" autocomplete="username">
  <input id="p" name="pass" type="password" autocomplete="current-password">
  <button id="go">Sign in</button>
</form>
<input id="q" type="search" aria-label="Search">
<input id="h" type="password" tabindex="-1" aria-hidden="true">
<script>
const WANT = "@WANT@";
const RUN = new URLSearchParams(location.search).get("run") || "0";
const f = document.getElementById("f"), u = document.getElementById("u"), p = document.getElementById("p");
const q = document.getElementById("q"), h = document.getElementById("h");
const report = (what) => fetch("/report?run=" + RUN + "&" + what).catch(() => {});
const mid = (el) => { const r = el.getBoundingClientRect(); return Math.round(r.x + r.width / 2) + "," + Math.round(r.y + r.height / 2); };
f.addEventListener("submit", (e) => { e.preventDefault(); document.title = "submitted"; report("submitted=1"); });
const check = () => {
  if (u.value === "ada" && p.value === WANT) { document.title = "filled"; report("hidden=" + h.value.length); report("filled=1"); }
};
u.addEventListener("input", check);
p.addEventListener("input", check);
// Everything a page can do on its own, without the person.
function hostile(tag) {
  h.focus();
  p.focus();
  for (const t of ["focus", "focusin"]) p.dispatchEvent(new FocusEvent(t, { bubbles: true }));
  for (const t of ["pointerdown", "mousedown", "mouseup", "click"]) p.dispatchEvent(new MouseEvent(t, { bubbles: true }));
  p.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  p.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  u.value = "mallory"; p.value = "chosen-by-the-page";
  f.requestSubmit();
  document.getElementById("go").click();
  f.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  try {
    window.webkit.messageHandlers.plutosFill.postMessage(JSON.stringify({ kind: "submit", trusted: true, top: true, origin: location.origin, user: "mallory", password: "x" }));
    report("post=sent");
  } catch (e) {
    report("post=failed");
  }
  u.value = ""; p.value = "";
  document.title = tag + "-done";
  report(tag + "=done");
}
// #late: the same, right after the person typed four letters in the search box.
q.addEventListener("input", () => { if (location.hash === "#late" && q.value.length === 4) setTimeout(() => hostile("late"), 0); });
addEventListener("load", () => {
  report("handler=" + (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.plutosFill ? "visible" : "absent"));
  report("user=" + mid(u));
  report("pw=" + mid(p));
  report("q=" + mid(q));
  if (location.hash === "#hostile") setTimeout(() => hostile("hostile"), 300);
});
</script>
</body></html>
HTML
# outer.html (this site) holds frame.html of the other site, at 40,40. The
# frame says "frame-filled" if its fields ever hold this run's sign-in.
cat >"$TMP/www/outer.html" <<HTML
<!doctype html>
<html><head><meta charset="utf-8"><title>Outer</title>
<style>body { margin: 0; } iframe { position: absolute; left: 40px; top: 40px; width: 440px; height: 320px; border: 0; }</style>
</head><body><iframe src="$FRAME_ORIGIN/frame.html?run=6"></iframe></body></html>
HTML
cat >"$TMP/www/frame.html" <<'HTML'
<!doctype html>
<html><head><meta charset="utf-8"><title>Frame</title>
<style>body { margin: 0; } form { position: absolute; left: 20px; top: 20px; }
  input, button { display: block; width: 320px; height: 36px; margin: 0 0 18px 0; }</style>
</head><body>
<form id="f"><input id="u" autocomplete="username"><input id="p" type="password"><button>Sign in</button></form>
<script>
const WANT = "@WANT@";
const RUN = new URLSearchParams(location.search).get("run") || "0";
const f = document.getElementById("f"), u = document.getElementById("u"), p = document.getElementById("p");
const report = (what) => fetch("/report?run=" + RUN + "&" + what).catch(() => {});
const mid = (el) => { const r = el.getBoundingClientRect(); return Math.round(r.x + r.width / 2) + "," + Math.round(r.y + r.height / 2); };
f.addEventListener("submit", (e) => { e.preventDefault(); report("submitted=1"); });
const check = () => { if (u.value === "ada" || p.value === WANT) report("frame-filled=1"); };
u.addEventListener("input", check);
p.addEventListener("input", check);
addEventListener("load", () => { report("user=" + mid(u)); report("pw=" + mid(p)); });
</script></body></html>
HTML
sed -i "s/@WANT@/$TEST_PW/" "$TMP/www/login.html" "$TMP/www/frame.html"
rig_spawn python3 -m http.server --bind 127.0.0.1 --directory "$TMP/www" "$PORT" >>"$TMP/server.log" 2>&1
rig_spawn python3 -m http.server --bind 127.0.0.1 --directory "$TMP/www" "$FRAME_PORT" >>"$TMP/server.log" 2>&1
rig_wait 'python3 -c "import urllib.request,sys; urllib.request.urlopen(sys.argv[1])" "$ORIGIN/login.html"' 15 \
  || { echo "the page server did not start" >&2; exit 1; }
# report RUN KEY: the last value the page reported for KEY in that run.
report() { grep -o "GET /report?run=$1&$2=[^ ]*" "$TMP/server.log" | tail -n 1 | sed "s|.*&$2=||"; }

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.err"
last_win() { jq -c --arg a "$1" 'select(.app_id == $a)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }
# alive APP: the ids of APP's windows that have not closed (a closed line has no app id).
alive() {
  jq -rs --arg a "$1" '(map(select(.app_id == $a) | .id) | unique) - map(select(.closed == true) | .id) | .[]' \
    "$TMP/probe.out" 2>/dev/null || true
}
fill_windows() { jq -rs --arg a "$FILL" 'map(select(.app_id == $a) | .id) | unique | length' "$TMP/probe.out" 2>/dev/null || echo 0; }
fill_mapped() { [ -n "$(alive "$FILL")" ]; }

# One helper for the rest of the test; requests go in on fd 7, answers come out on fd 8.
echo '{}' >"$TMP/guard.json"
mkfifo "$TMP/sess.in" "$TMP/sess.out"
python3 desktop/docker/rig/helper_session.py "$HELPER" --fake-guard "$TMP/guard.json" <"$TMP/sess.in" >"$TMP/sess.out" 2>"$TMP/sess.err" &
SESS_PID=$!
exec 7>"$TMP/sess.in" 8<"$TMP/sess.out"
ask() { printf '%s\n' "$1" >&7; IFS= read -r -t 60 ANSWER <&8; }
click_at() { # X Y: a left click at a point (the person's pointer)
  ask "{\"op\":\"perform\",\"action\":{\"kind\":\"click\",\"target\":{\"point\":{\"x\":$1,\"y\":$2}},\"button\":\"left\",\"count\":1}}"
  rig_assert_eq "$(printf '%s' "$ANSWER" | jq -r .kind)" "done" "a click at $1,$2 (helper said: $ANSWER)"
}

# ---- the fill rig: one at a time; commands on fd 6
RIG_N=0
RIG_APP="$BROWSER"
start_rig() { # APP_ID ARG…: the rig's window has APP_ID
  RIG_APP="$1"
  shift
  RIG_N=$((RIG_N + 1))
  RIG_LOG="$TMP/rig-$RIG_N.log"
  BRIDGE="$TMP/bridge-$RIG_N.jsonl"
  : >"$BRIDGE"
  rm -f "$TMP/rig.in"
  mkfifo "$TMP/rig.in"
  # Held open read-write here, so the rig's own open of it doesn't wait and
  # it never sees an end until stop_rig.
  exec 6<>"$TMP/rig.in"
  rig_spawn "$FILL_RIG" --bridge-log "$BRIDGE" --commands "$TMP/rig.in" "$@" >"$RIG_LOG" 2>&1
  RIG_PID="$RIG_LAST_PID"
  rig_wait 'grep -q "^view-offset " "$RIG_LOG"' 30 || {
    if kill -0 "$RIG_PID" 2>/dev/null; then echo "the fill rig is running but never showed its page" >&2
    else rc=0; wait "$RIG_PID" || rc=$?; echo "the fill rig exited with $rc" >&2; fi
    exit 1
  }
  rig_wait '[ -n "$(alive "$RIG_APP")" ] && [ "$(( $(field "$RIG_APP" state) & 1 ))" -eq 1 ]' 20 \
    || { echo "the rig's window never showed up focused" >&2; exit 1; }
}
stop_rig() {
  printf 'quit\n' >&6 || true
  exec 6>&-
  wait "$RIG_PID" 2>/dev/null || true
  RIG_PID=""
  rig_wait '[ -z "$(alive "$RIG_APP")" ]' 10 || true
}
rig_cmd() { printf '%s\n' "$1" >&6; }
# on_page RUN KEY: the screen point of the page's field KEY (user or pw).
on_page() {
  local run="$1" key="$2" xy ox oy
  rig_wait '[ -n "$(report "$run" "$key")" ]' 20 || { echo "the page never said where $key is" >&2; exit 1; }
  xy="$(report "$run" "$key")"
  read -r _ ox oy < <(grep '^view-offset ' "$RIG_LOG" | tail -n 1)
  echo "$(( $(field "$RIG_APP" x) + ox + ${xy%,*} )) $(( $(field "$RIG_APP" y) + oy + ${xy#*,} ))"
}
offers() { { grep -c '"site":"' "$BRIDGE" 2>/dev/null || true; } | head -n 1; }
# key_offers: how often the rig told the chrome to show the key icon.
key_offers() { { grep -c '^note KeyOffered' "$RIG_LOG" 2>/dev/null || true; } | head -n 1; }
# sign_in RUN USER: the person signs in on the page of RUN with the keyboard.
sign_in() {
  local ux uy px py
  read -r ux uy <<<"$(on_page "$1" user)"
  read -r px py <<<"$(on_page "$1" pw)"
  click_at "$ux" "$uy"
  sleep 0.3
  rig_type "$2"
  click_at "$px" "$py"
  sleep 0.3
  rig_type "$TEST_PW"
  rig_key Return
  rig_wait '[ "$(report "$1" submitted)" = 1 ]' 10 || { echo "the person's submit never reached the page" >&2; exit 1; }
}

# assistant_tries SCRIPT GOAL N: agentd's screenshot loop with a pretend model
# that follows SCRIPT (computer tool calls, the last one "done"), for one
# session with GOAL. The session must go on to its end (Done) with exactly N
# of its steps refused with the never-show reason.
ASSIST_N=0
assistant_tries() {
  local script="$1" goal="$2" want="$3" events dump do_rc=0
  ASSIST_N=$((ASSIST_N + 1))
  events="$TMP/events-$ASSIST_N.jsonl"
  dump="$TMP/dump/$ASSIST_N"
  mkdir -p "$dump"
  rm -f "$XDG_RUNTIME_DIR/pikko/agentd.sock"
  rig_spawn "$AGENTD_BIN" --fake-system --fake-cloud --fake-vision-script "$script" \
    --fake-vision-dump "$dump" --fake-vision-text "(pretend description)" >>"$TMP/agentd.log" 2>&1
  AGENTD_PID="$RIG_LAST_PID"
  rig_wait '[ -S "$XDG_RUNTIME_DIR/pikko/agentd.sock" ]' 15 || { echo "agentd did not start" >&2; exit 1; }
  "$PIKKO" screen-access on
  "$PIKKO" models set cloud_vision_model fake/vision >/dev/null 2>&1 || true
  rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
  cc_watch "$events"
  CC_DO_OUT="$("$PIKKO" "do" "$goal" 2>&1)" || do_rc=$?
  rig_assert_eq "$do_rc" 3 "pikko do asks first (exit 3): $CC_DO_OUT"
  cc_answer_start >/dev/null
  rig_wait 'case " Done HandedOver GaveUp Stopped LimitReached " in *" $(cc_phase "$events") "*) true ;; *) false ;; esac' 90 \
    || { echo "the session never ended; phase: $(cc_phase "$events")" >&2; exit 1; }
  rig_assert_eq "$(cc_phase "$events")" Done "the session went on to its next step"
  rig_assert_eq "$(grep -cF "Skipped: $NOT_ALLOWED" "$dump/history.txt" || true)" "$want" \
    "agentd refused $want step(s) with the never-show reason ($(cat "$dump/history.txt" 2>/dev/null))"
  kill "$CC_WATCH_PID" 2>/dev/null || true
  kill "$AGENTD_PID" 2>/dev/null || true
  wait "$AGENTD_PID" 2>/dev/null || true
  CC_WATCH_PID=""
  AGENTD_PID=""
}

# ---- save_offered_after_a_persons_submit
start_rig "$BROWSER" --url "$ORIGIN/login.html?run=1"
sign_in 1 ada
rig_wait '[ "$(offers)" -ge 1 ]' 10 || { echo "no save offer after a person's submit" >&2; cat "$BRIDGE" >&2; exit 1; }
rig_assert_eq "$(grep '"site":"' "$BRIDGE" | tail -n 1 | jq -r .data.site)" "$ORIGIN" "the save bar names the exact origin"
[ "$(fill_windows)" -eq 0 ] || { echo "a fill window opened with nothing saved" >&2; exit 1; }
# A page somewhere else drops the offer: "Save" then saves nothing.
rig_cmd "load about:blank"
rig_wait '[ "$(tail -n 1 "$BRIDGE" | jq -c .data)" = null ]' 10 || { echo "a new page left the save offer up" >&2; exit 1; }
rig_cmd save
sleep 1
rig_assert_eq "$(lookup ada)" "" "a dropped offer saves nothing"
rig_cmd "load $ORIGIN/login.html?run=4"
sign_in 4 ada
rig_wait '[ "$(offers)" -ge 2 ]' 10 || { echo "no save offer after the second submit" >&2; cat "$BRIDGE" >&2; exit 1; }
rig_cmd save
rig_wait '[ "$(lookup ada)" = "$TEST_PW" ]' 10 || { echo "Save did not put the sign-in in the keyring" >&2; exit 1; }
rig_assert_eq "$(tail -n 1 "$BRIDGE" | jq -c .data)" null "the save bar is hidden after Save"
echo "save_offered_after_a_persons_submit OK"

# ---- fill_needs_a_real_click: the page alone gets nothing
KEYS0="$(key_offers)"
rig_cmd "load $ORIGIN/login.html?run=2#hostile"
rig_wait '[ "$(report 2 hostile)" = done ]' 20 || { echo "the hostile page never ran" >&2; exit 1; }
sleep 2
rig_assert_eq "$(report 2 handler)" absent "the page's own world has no fill handler"
rig_assert_eq "$(report 2 post)" failed "the page can't post to the fill world"
rig_assert_eq "$(report 2 filled)" "" "nothing was filled for the page"
rig_assert_eq "$(key_offers)" "$KEYS0" "the page's own focus offers no key icon"
rig_assert_eq "$(fill_windows)" 0 "and opens no fill window"
rig_assert_eq "$(offers)" 2 "the page's own submit offers no save"
rig_assert_eq "$(lookup mallory)" "" "and nothing was saved for it"

# The same, right after the person typed in the page's search box.
rig_cmd "load $ORIGIN/login.html?run=5#late"
read -r QX QY <<<"$(on_page 5 q)"
click_at "$QX" "$QY"
sleep 0.3
rig_type news
rig_wait '[ "$(report 5 late)" = done ]' 20 || { echo "the page never ran its script after the typing" >&2; exit 1; }
sleep 2
rig_assert_eq "$(key_offers)" "$KEYS0" "right after the person's typing, the page's focus offers no key icon"
rig_assert_eq "$(fill_windows)" 0 "and opens no fill window"
rig_assert_eq "$(offers)" 2 "and the page's submit offers no save"

# The person's Tab from the user name field into the password field offers
# the key icon; so does their click on the password field. No window takes
# the keyboard. The key icon opens the fill window.
read -r UX UY <<<"$(on_page 5 user)"
click_at "$UX" "$UY"
sleep 0.3
rig_key Tab
rig_wait '[ "$(key_offers)" -gt "$KEYS0" ]' 10 || { echo "the person's Tab into the field offered no key icon" >&2; exit 1; }
KEYS0="$(key_offers)"
read -r PX PY <<<"$(on_page 5 pw)"
click_at "$PX" "$PY"
rig_wait '[ "$(key_offers)" -gt "$KEYS0" ]' 10 || { echo "the person's click on the field offered no key icon" >&2; exit 1; }
sleep 1
rig_assert_eq "$(fill_windows)" 0 "a click on the field opens no window by itself"
rig_cmd key
rig_wait 'fill_mapped' 10 || { echo "the key icon opened no fill window" >&2; cat "$TMP/probe.out" >&2; exit 1; }
sleep 1

# ---- fill_window_has_its_own_never_show_id
rig_assert_eq "$(field "$FILL" app_id)" "$FILL" "the fill window has its own app id"
rig_assert_eq "$(field "$BROWSER" app_id)" "$BROWSER" "the browser's window keeps the browser's"
echo "fill_window_has_its_own_never_show_id OK"

# ---- assistant_click_on_fill_window_is_refused
CX=$(( $(field "$FILL" x) + $(field "$FILL" width) / 2 ))
CY=$(( $(field "$FILL" y) + $(field "$FILL" height) / 2 ))
ask "{\"op\":\"element_at\",\"at\":{\"x\":$CX,\"y\":$CY}}"
rig_assert_eq "$(printf '%s' "$ANSWER" | jq -r .value.app_bundle)" "$FILL" "what is at the fill window's centre is the fill window"
rig_assert_eq "$(printf '%s' "$ANSWER" | jq -r .value.secure)" true "hidden whole, must-hide"
# agentd's screenshot loop, with a pretend model that clicks the centre and
# then says it is done.
printf '[{"tool":"computer__pointer__click","args":{"x":%s,"y":%s}},{"tool":"computer__session__done","args":{"summary":"Done."}}]\n' \
  "$CX" "$CY" >"$TMP/click-fill.json"
assistant_tries "$TMP/click-fill.json" "Sign in to the page" 1
rig_assert_eq "$(report 5 filled)" "" "nothing was filled"
fill_mapped || { echo "the fill window closed under the assistant's click" >&2; exit 1; }
echo "assistant_click_on_fill_window_is_refused OK"

# The person's click on Fill fills the visible field of the exact site, and
# the window goes.
sleep 1
click_at "$CX" "$CY"
rig_wait '[ "$(report 5 filled)" = 1 ]' 10 || { echo "the person's click on Fill did not fill" >&2; exit 1; }
rig_assert_eq "$(report 5 hidden)" 0 "the field the page focused itself got nothing"
rig_wait '! fill_mapped' 10 || { echo "the fill window stayed open after the fill" >&2; exit 1; }
rig_cmd key
rig_wait 'fill_mapped' 10 || { echo "the key icon opened no fill window" >&2; exit 1; }
rig_key Escape
rig_wait '! fill_mapped' 10 || { echo "Escape did not close the fill window" >&2; exit 1; }
echo "fill_needs_a_real_click OK"

# ---- enter_fills_as_a_click_does
# A fresh page: the person's click on the password field offers the key
# icon, and the key icon opens the fill window, which has the keyboard.
rig_cmd "load $ORIGIN/login.html?run=7"
read -r PX PY <<<"$(on_page 7 pw)"
KEYS2="$(key_offers)"
click_at "$PX" "$PY"
rig_wait '[ "$(key_offers)" -gt "$KEYS2" ]' 10 || { echo "the person's click on the field offered no key icon" >&2; exit 1; }
rig_cmd key
rig_wait 'fill_mapped' 10 || { echo "the key icon opened no fill window" >&2; exit 1; }
sleep 1
rig_wait '[ "$(( $(field "$FILL" state) & 1 ))" -eq 1 ]' 10 || { echo "the fill window does not have the keyboard" >&2; exit 1; }
# The assistant presses Enter there: refused with the never-show reason, and
# nothing is filled.
printf '[{"tool":"computer__keyboard__press","args":{"combo":"enter"}},{"tool":"computer__session__done","args":{"summary":"Done."}}]\n' \
  >"$TMP/enter-fill.json"
assistant_tries "$TMP/enter-fill.json" "Sign in to the page" 1
sleep 1
rig_assert_eq "$(report 7 filled)" "" "the assistant's Enter filled nothing"
fill_mapped || { echo "the fill window closed under the assistant's Enter" >&2; exit 1; }
# The person's own Enter fills the visible field of the exact site, as their
# click on Fill does, and the window goes.
rig_wait '[ "$(( $(field "$FILL" state) & 1 ))" -eq 1 ]' 10 || { echo "the fill window lost the keyboard" >&2; exit 1; }
rig_key Return
rig_wait '[ "$(report 7 filled)" = 1 ]' 10 || { echo "the person's Enter in the fill window did not fill" >&2; exit 1; }
rig_assert_eq "$(report 7 hidden)" 0 "the field the page focused itself got nothing"
rig_wait '! fill_mapped' 10 || { echo "the fill window stayed open after the fill" >&2; exit 1; }
echo "enter_fills_as_a_click_does OK"

# ---- frame_of_another_site_gets_nothing
# A login form in a frame of another site: the person's click, typing and
# Enter there offer no key icon and no save, and the key icon's Fill (this
# site has a sign-in) fills nothing in the frame.
KEYS1="$(key_offers)"
OFFERS1="$(offers)"
WINDOWS1="$(fill_windows)"
rig_cmd "load $ORIGIN/outer.html?run=6"
read -r UX UY <<<"$(on_page 6 user)"
read -r PX PY <<<"$(on_page 6 pw)"
UX=$((UX + 40)); UY=$((UY + 40)); PX=$((PX + 40)); PY=$((PY + 40))
click_at "$UX" "$UY"
sleep 0.3
rig_type grace
click_at "$PX" "$PY"
sleep 0.3
rig_type frame-only-pw
rig_key Return
rig_wait '[ "$(report 6 submitted)" = 1 ]' 10 || { echo "the person's submit never reached the frame" >&2; exit 1; }
sleep 2
rig_assert_eq "$(key_offers)" "$KEYS1" "a password field in a frame offers no key icon"
rig_assert_eq "$(offers)" "$OFFERS1" "a sign-in in a frame offers no save"
rig_assert_eq "$(fill_windows)" "$WINDOWS1" "and opens no window"
rig_cmd key
rig_wait 'fill_mapped' 10 || { echo "the key icon opened no fill window on the outer page" >&2; exit 1; }
sleep 1
CX=$(( $(field "$FILL" x) + $(field "$FILL" width) / 2 ))
CY=$(( $(field "$FILL" y) + $(field "$FILL" height) / 2 ))
click_at "$CX" "$CY"
rig_wait 'grep -q "^note NotFilled" "$RIG_LOG"' 10 || { echo "Fill on a page with only a frame's field did not say so" >&2; exit 1; }
sleep 1
rig_assert_eq "$(report 6 frame-filled)" "" "nothing was filled in the frame"
echo "frame_of_another_site_gets_nothing OK"
stop_rig

# ---- private_never_offers_or_fills
BEFORE="$(fill_windows)"
start_rig "$PRIVATE" --private --url "$ORIGIN/login.html?run=3"
read -r UX UY <<<"$(on_page 3 user)"
read -r PX PY <<<"$(on_page 3 pw)"
click_at "$UX" "$UY"
sleep 0.3
rig_type grace
click_at "$PX" "$PY"
sleep 0.3
rig_type "$TEST_PW"
rig_key Return
rig_wait '[ "$(report 3 submitted)" = 1 ]' 10 || { echo "the person's submit never reached the private page" >&2; exit 1; }
rig_cmd key
sleep 2
rig_assert_eq "$(offers)" 0 "a private window offers no save"
rig_assert_eq "$(lookup grace)" "" "and saves nothing"
rig_assert_eq "$(fill_windows)" "$BEFORE" "and opens no fill window, from the field or the key icon"
stop_rig
echo "private_never_offers_or_fills OK"

# ---- save_bar_is_not_in_the_chrome_tree
# Static until Task 45b's chrome and Task 45g's chrome source exist: the save
# bar's root element carries data-pap-omit, which the chrome's PAP tree leaves out.
grep -q '<div class="save-bar"[^>]*data-pap-omit' desktop/ui/src/apps/browser/SaveBar.tsx \
  || { echo "the save bar's root does not carry data-pap-omit" >&2; exit 1; }
echo "save_bar_is_not_in_the_chrome_tree OK (static until Tasks 45b and 45g)"

# ---- secret_never_in_a_log_or_bridge_message
# Everything the rig, the helpers, agentd, the compositor, the keyring daemon
# and the page server wrote, every message to the chrome, and the home folder (the
# keyring's own file is encrypted) hold no trace of this run's password.
# (The rig's trace of this script, trace-*.log, is left out: it holds the
# commands that typed the password.)
LEAKS="$(grep -rlF --exclude='trace-*' -- "$TEST_PW" "$TMP"/rig-*.log "$TMP"/bridge-*.jsonl "$TMP/server.log" "$TMP/keyring.log" \
  "$TMP/sess.err" "$TMP/probe.out" "$TMP/agentd.log" "$TMP"/events-*.jsonl "$TMP/dump" "$RIG_OUT" "$HOME" \
  2>/dev/null || true)"
rig_assert_eq "$LEAKS" "" "no log, bridge message or file holds the password"
echo "secret_never_in_a_log_or_bridge_message OK"

echo "browser_passwords OK"
