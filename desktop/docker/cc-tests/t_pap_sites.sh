#!/usr/bin/env bash
# Rights per site end to end (Task 44a): a browser's page is read by the site
# the browser reports for it, never by what the page says. The browser is
# the rig's pretend one (practice_browser.py), which serves its own
# accessibility tree with the page's address on the Document interface, as
# Firefox does (DocURL). The browser itself may be read and used (saved);
# its page's site has no answer yet.
#   site_question_names_the_site_from_the_browser
#                                  agentd asks "Let Plutos read and use
#                                  localhost:8765?" (the page's title names
#                                  another site), reads nothing of the page
#                                  while it waits, and after "Always" the next
#                                  step reads the page and presses Compose by
#                                  name; the shell saves the site under
#                                  [sites] with its browser, and the page's
#                                  whole address never reaches the model
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=lib.sh
. desktop/docker/cc-tests/lib.sh

TMP="$(mktemp -d /tmp/cc-pap-sites.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || diagnostics; rig_down; rm -rf "$TMP"' EXIT
diagnostics() {
  local f
  for f in "$TMP/agentd.log" "$RIG_OUT/shell.log" "$RIG_OUT/labwc.log" "$TMP/events.jsonl" "$TMP/browser.out" "$TMP/steps.jsonl"; do
    echo "--- $f" >&2
    tail -n 40 "$f" 2>/dev/null | cut -c -1500 >&2 || echo "(none)" >&2
  done
  echo "--- what the model was shown last" >&2
  cat "$TMP/dump/outline.txt" >&2 2>/dev/null || echo "(none)" >&2
  echo "--- pap-rights.toml" >&2
  cat "${RIGHTS:-/nonexistent}" >&2 2>/dev/null || echo "(none)" >&2
}
fail() { echo "$*" >&2; exit 1; }

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
SCRIPTS=desktop/docker/cc-tests/scripts
SITE="http://localhost:8765"
# The whole address: its path and query must never reach the model.
URL="$SITE/inbox/42?token=SECRET"
QUESTION="Let Plutos read and use localhost:8765?"

shell_build
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-cli
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins
cargo build --quiet --manifest-path core/Cargo.toml -p agentd --features test-hooks
PIKKO="$PWD/core/target/debug/pikko"
AGENTD_BIN="$PWD/core/target/debug/agentd"

export GTK_A11Y=atspi
rig_up --trusted --outputs 1
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
echo '[]' >"$TMP/pw-dump.json"
export PIKKO_PW_DUMP="$TMP/pw-dump.json"
RIGHTS="$XDG_CONFIG_HOME/pikko/pap-rights.toml"
# The browser may be read and used: its pages are then asked about by site.
printf '\n[apps."firefox"]\nsee = true\nsee_text = true\nact = true\nteach = true\n' >>"$RIGHTS"

shell_start

# The page calls itself another site in its title: only its address counts.
rig_spawn python3 desktop/docker/rig/practice/practice_browser.py --url "$URL" \
  --title "bank.example.com - Inbox" --log "$TMP/browser.log" >"$TMP/browser.out" 2>&1
rig_wait 'grep -q "^ready" "$TMP/browser.out"' 30 || fail "the pretend browser did not start"
sleep 1

mkdir -p "$XDG_RUNTIME_DIR/pikko"
printf '[pap]\ntext_loop = true\nsettle_ms = 0\nbench_log = "%s"\n' "$TMP/steps.jsonl" \
  >"$XDG_RUNTIME_DIR/pikko/config.toml"
: >"$TMP/steps.jsonl"
rig_spawn "$AGENTD_BIN" --fake-system --fake-cloud --fake-vision-script "$SCRIPTS/pap-sites.json" \
  --fake-vision-dump "$TMP/dump" --fake-vision-text "(pretend description)" >>"$TMP/agentd.log" 2>&1
rig_wait '[ -S "$XDG_RUNTIME_DIR/pikko/agentd.sock" ]' 15 || fail "agentd did not start"
rig_wait '[ "$(shell_json "s[\"indicator\"]")" != "Assistant off" ]' 20 || true
"$PIKKO" screen-access on
"$PIKKO" models set cloud_vision_model fake/vision >/dev/null 2>&1 || true

EVENTS="$TMP/events.jsonl"
cc_watch "$EVENTS"
paths() { jq -r 'select(.step > 0) | .path' "$TMP/steps.jsonl" 2>/dev/null || true; }

# ---- site_question_names_the_site_from_the_browser
rc=0
CC_DO_OUT="$("$PIKKO" "do" "Press Compose in the browser" 2>&1)" || rc=$?
rig_assert_eq "$rc" 3 "pikko do asks first (exit 3): $CC_DO_OUT"
cc_answer_start >/dev/null
rig_wait '"$PIKKO" pending | grep -qF "$QUESTION"' 60 || { "$PIKKO" pending >&2; fail "no question about the site"; }
ID="$("$PIKKO" pending | grep -F "$QUESTION" | head -n 1 | cut -d' ' -f1)"
"$PIKKO" pending | grep -qF "It will read what the page shows and can press its buttons, asking first for anything risky." \
  || fail "the question's words"
if "$PIKKO" pending | grep -qF "bank.example.com"; then fail "the question took the page's word for its site"; fi
if "$PIKKO" pending | grep -qF "see and use firefox"; then fail "the browser was asked about again"; fi
# Until the answer: picture steps with the browser blacked out, nothing of the page.
rig_wait '[ "$(paths | wc -l)" -ge 2 ]' 30 || fail "the session took no steps while asking"
paths | grep -qx screenshot || fail "no picture step while the question was open: $(paths | tr '\n' ' ')"
if grep -qF "Compose" "$TMP/dump/outline.txt" 2>/dev/null; then fail "the page reached the model before the yes"; fi
if grep -qF "[sites." "$RIGHTS"; then fail "the site was saved before the answer"; fi
rig_assert_eq "$("$PIKKO" pending | grep -cF "$QUESTION")" 1 "asked once"

"$PIKKO" approve --always "$ID" >/dev/null
rig_wait 'jq -e "select(.type == \"pap_grant\") | .data | select(.app_id == \"firefox\" and .site == \"$SITE\" and .until == \"always\" and .rights == 23)" "$EVENTS" >/dev/null' 15 \
  || fail "no pap_grant for the site"
# The shell saved it under [sites], with the browser, and kept the rest.
rig_wait 'grep -qF "[sites.\"$SITE\"]" "$RIGHTS"' 15 || fail "the shell didn't save the site"
grep -qF 'browser = "firefox"' "$RIGHTS" || fail "the site was saved without its browser"
# (TOML writes a bare key without quotes.)
grep -qE '^\[apps\.("firefox"|firefox)\]$' "$RIGHTS" || fail "the shell lost the browser's entry"
# The next step reads the page. Compose is a button the bridge can't tell
# the shape of (it may submit a form), so its press asks first, with the
# site (Task 44f); after the yes it is pressed by name.
rig_wait '"$PIKKO" pending | grep -qF "Press \"Compose\" on "' 120 \
  || { "$PIKKO" pending >&2; fail "no question about pressing Compose"; }
PRESS_ID="$("$PIKKO" pending | grep -F 'Press "Compose" on ' | head -n 1 | cut -d' ' -f1)"
"$PIKKO" approve "$PRESS_ID" >/dev/null
rig_wait 'case " Done HandedOver GaveUp Stopped LimitReached " in *" $(cc_phase "$EVENTS") "*) true ;; *) false ;; esac' 120 \
  || fail "the session never ended; phase: $(cc_phase "$EVENTS")"
rig_assert_eq "$(cc_phase "$EVENTS")" Done "the session reads the page after the yes ($(cc_text "$EVENTS"))"
paths | tail -n 1 | grep -qx pap || fail "the last step wasn't a text step: $(paths | tr '\n' ' ')"
grep -qx "pressed:Compose" "$TMP/browser.log" 2>/dev/null || fail "Compose was never pressed"
# The address itself: nowhere the model or the logs saw.
if grep -rqF "token=SECRET" "$TMP/dump" "$TMP/agentd.log" "$TMP/steps.jsonl"; then
  fail "the page's whole address got out of the helper"
fi
echo "ok: site_question_names_the_site_from_the_browser"

echo "pap_sites OK"
