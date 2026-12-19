#!/usr/bin/env bash
# Named actions for apps on the AT-SPI bridge, on a live
# session (Task 41, route C). The practice app is GTK 4 with no tree of its
# own, so every node comes from the bridge. The driver (as agentd) judges
# each action as agentd does and the helper does it through the app's own
# accessibility actions.
#   gtk_window_names_its_tree_to_the_compositor
#   mail_task_end_to_end_with_the_pointer_never_moving
#   second_read_keeps_what_did_not_change
#   password_field_is_never_written
# shellcheck disable=SC2016,SC2034
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=pap_lib.sh
. desktop/docker/cc-tests/pap_lib.sh

TMP="$(mktemp -d /tmp/cc-pap-bridge-actions.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { echo "--- driver stderr"; cat "$TMP"/*.err >&2 2>/dev/null; echo "--- labwc log"; tail -n 30 "$RIG_OUT/labwc.log" >&2; }; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
PRACTICE=org.pikkoos.CcPractice

pap_build "$TMP/pap"
PROBE="$PWD/core/target/debug/examples/probe"

mkdir -p "$TMP/cfg"
cat >"$TMP/cfg/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="$PRACTICE">
      <action name="MoveTo" x="100" y="60"/>
    </windowRule>
  </windowRules>
</labwc_config>
XML

export GTK_A11Y=atspi
rig_up --trusted --labwc-config "$TMP/cfg"
export XDG_SESSION_TYPE=wayland HOME="$TMP/home"
mkdir -p "$HOME"
echo '{}' >"$TMP/guard.json"
rig_wait '[ -S "$PIKKO_LABWC_TEST_SOCK" ]' 10 || { echo "no test socket" >&2; exit 1; }

rig_spawn "$PROBE" toplevels >"$TMP/probe.out" 2>"$TMP/probe.err"
last_win() { jq -c --arg t "$1" 'select(.title == $t)' "$TMP/probe.out" 2>/dev/null | tail -n 1; }
field() { last_win "$1" | jq -r ".$2"; }

start_page() { # PAGE TITLE
  rig_spawn python3 desktop/docker/rig/practice/practice_app.py --page "$1" --log "$TMP/$1.log" >"$TMP/$1.out" 2>&1
  rig_wait "grep -q '^ready' '$TMP/$1.out'" 30 || { cat "$TMP/$1.out" >&2; echo "the $1 page did not start" >&2; exit 1; }
  local want_title="$2"
  rig_wait '[ -n "$(last_win "$want_title")" ] && [ "$(( $(field "$want_title" state) & 1 ))" -eq 1 ]' 20 \
    || { cat "$TMP/probe.out" "$TMP/probe.err" >&2; echo "the $1 page never showed up focused" >&2; exit 1; }
  sleep 1
}

# The rights a text-loop session decided (Task 24): the practice app may be used.
GRANT="{\"op\":\"pap_rights\",\"rights\":{\"$PRACTICE\":7}}"
NO_GRANT='{"op":"pap_rights","rights":{}}'
RIGHTS="$GRANT"
act() { # NAME VERB [PARAMS]: one named action on the node called NAME; prints its outcome
  local req
  req="$(jq -cn --arg app "$PRACTICE" --arg name "$1" --arg verb "$2" --argjson params "${3:-null}" \
    '{PapInvoke: ({app_id: $app, name: $name, verb: $verb, timeout_ms: 3000}
                  + (if $params == null then {} else {params: $params} end))}')"
  "$DRIVE" --fake-guard "$TMP/guard.json" "$RIGHTS" "$req" >"$TMP/act.out" 2>"$TMP/act.err" || {
    echo "the driver failed for $1 $2" >&2; cat "$TMP/act.err" >&2; return 1
  }
  jq -c 'select(.kind == "pap_invoked") | .value' "$TMP/act.out"
}
cursor() { pap_hook state | jq -c '{x: .cursor_x, y: .cursor_y}'; }

# ---- gtk_window_names_its_tree_to_the_compositor
start_page mail "Practice Mail"
A11Y="$(field "Practice Mail" a11y_path)"
echo "the mail window's accessibility object: $A11Y"
[ -n "$A11Y" ] && [ "$A11Y" != null ] || {
  echo "GTK didn't say which accessibility object the window is (gtk_surface1.set_a11y_properties)" >&2
  tail -n 3 "$TMP/probe.out" >&2
  exit 1
}
rig_assert_eq "${A11Y:0:1}" "/" "it is an object path"

# ---- mail_task_end_to_end_with_the_pointer_never_moving
BEFORE="$(cursor)"
echo "the pointer before: $BEFORE"
# The helper is the only gate for these actions: no decided act right, nothing.
RIGHTS="$NO_GRANT"
rig_assert_eq "$(act To set_value '{"value":"not allowed"}')" \
  '{"refused":"You haven'"'"'t let me use that app, so I didn'"'"'t touch it."}' "no act right: refused"
if grep -q '^field:To' "$TMP/mail.log" 2>/dev/null; then
  echo "To changed without the act right" >&2
  exit 1
fi
RIGHTS="$GRANT"
rig_assert_eq "$(act To set_value '{"value":"teacher@example.org"}')" '{"done":{"result_seq":0,"undo_token":null}}' "To is set by EditableText"
rig_assert_eq "$(act Subject set_value '{"value":"Homework"}')" '{"done":{"result_seq":0,"undo_token":null}}' "Subject too"
rig_assert_eq "$(act Body set_value '{"value":"Done, see you tomorrow."}')" '{"done":{"result_seq":0,"undo_token":null}}' "Body too"
rig_assert_eq "$(act Send press)" '{"done":{"result_seq":0,"undo_token":null}}' "Send is pressed by DoAction"
rig_wait "grep -q '^click:Send' '$TMP/mail.log'" 5 || { cat "$TMP/mail.log" >&2; echo "the app never saw Send pressed" >&2; exit 1; }
for f in To Subject Body; do
  grep -q "^field:$f\$" "$TMP/mail.log" || { cat "$TMP/mail.log" >&2; echo "the app never saw $f change" >&2; exit 1; }
done
rig_assert_eq "$(cursor)" "$BEFORE" "the pointer never moved"
rig_assert_eq "$(pap_hook state | jq -r .vbuttons_down)" 0 "and no button is down"
"$DRIVE" --fake-guard "$TMP/guard.json" pap-dump all >"$TMP/dump.jsonl" 2>"$TMP/dump.err"
rig_assert_eq "$(jq -r '.nodes[]? | select(.role == "TextInput" and .name == "To") | .value' "$TMP/dump.jsonl")" \
  "teacher@example.org" "the app's own tree shows the new text"

# ---- second_read_keeps_what_did_not_change
# Stage 3's reader keeps what the last read saw and its app said nothing
# about; an app it doesn't trust yet (no event heard) is read again in full.
# Either way the second read asks no more of the bus than the first.
"$DRIVE" --fake-guard "$TMP/guard.json" pap-tree pap-tree >"$TMP/two.out" 2>"$TMP/two.err"
grep 'pap read:' "$TMP/two.err" || true
FIRST="$(grep -m1 'pap read:' "$TMP/two.err")"
SECOND="$(grep 'pap read:' "$TMP/two.err" | sed -n 2p)"
[ -n "$SECOND" ] || { echo "no second read was logged" >&2; exit 1; }
n1="$(printf '%s' "$FIRST" | grep -o '[0-9]* object' | grep -o '[0-9]*')"
n2="$(printf '%s' "$SECOND" | grep -o '[0-9]* object' | grep -o '[0-9]*')"
[ "$n2" -le "$n1" ] || { echo "the second read asked $n2 objects, the first $n1" >&2; exit 1; }
echo "the first read asked $n1 objects, the second $n2"

# ---- password_field_is_never_written
start_page login "Practice Sign in"
if act Password set_value '{"value":"hunter2x"}' >"$TMP/pw.out" 2>"$TMP/pw.err"; then
  OUT="$(cat "$TMP/pw.out")"
  case "$OUT" in
    *done*) echo "a password field was written: $OUT" >&2; exit 1 ;;
  esac
fi
echo "set_value on the password field: $(cat "$TMP/pw.out" "$TMP/act.err" 2>/dev/null | tr '\n' ' ' | cut -c1-200)"
if grep -q '^field:Password' "$TMP/login.log" 2>/dev/null; then
  echo "the password field changed" >&2
  exit 1
fi
echo "the password field was never written"

echo "pap bridge actions OK"
