#!/usr/bin/env bash
# CC test: Office's PAP verbs end to end (Task 13; first run in Task 17 Step 5,
# F6). It runs with the cc tests because the helper needs the trusted socket,
# which only the pikko-labwc build serves (the app tests run Ubuntu's labwc).
# Office runs in the rig with a plain workbook open in a Sheets tab, the
# helper reads its tree over the stage 2 interim carrier, and the test drives
# the helper with `drive` (core/pikko-input-helper/examples/drive.rs):
#   - `sheet.insert_row {above: 3}` is invoked by name on the workbook's tab
#     (key `tab.0`: a window may have several workbooks open, so a verb is
#     offered by the tab it runs in) and answers done with an undo token;
#   - the tab's `save` key is pressed by name (a named action, no pointer);
#   - the saved file has an empty row 3, what was in rows 3 and 4 one row
#     lower, and the total's formula pointing one row further;
#   - with a second workbook open in front of it (`tab.1`), a verb and a save
#     by name change only the file of the tab they were chosen from, the
#     hidden tab's too;
#   - the hidden tab's Save can't be clicked by position: nothing is clicked,
#     so the workbook that shows isn't saved by it;
#   - the tab that shows is the one marked selected, and its Save is where a
#     click lands, also once the first tab is shown again;
#   - undo of a row, asked as agentd asks it (with the token, through its
#     computer service), takes it back in the workbook that made it and leaves
#     the other alone; once its tab is closed, undo says so and changes
#     nothing.
# The invoke request is Task 17's (`pap_invoke` in the helper protocol); its
# shape is written once, in pap_request below.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=../app-tests/apphost.sh
. desktop/docker/app-tests/apphost.sh
trap rig_down EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"

if [ ! -f "${PIKKO_UI_DIST:-$PWD/desktop/ui/dist}/apps/office/index.html" ]; then
  echo "t_pap_office: the UI build has no Office page; run desktop/docker/ui-run.sh npm run build:test" >&2
  exit 1
fi

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --manifest-path core/Cargo.toml -p pikko-input-helper --features test-hooks --bins --examples
DRIVE="$PWD/core/target/debug/examples/drive"
export PIKKO_INPUT_HELPER="$PWD/core/target/debug/pikko-input-helper"

# One request for the helper (Task 17's shape): the verb `$2` with params `$3`
# (JSON) in the window of app `$1`; with a key `$4`, on the node keyed `$4`,
# and with `$5`, the one under the node keyed `$5`.
pap_request() {
  python3 -I - "$@" <<'PY'
import json, sys

app, verb, params = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
req = {"app_id": app, "verb": verb, "params": params, "timeout_ms": 2000}
if len(sys.argv) > 4:
    req["key"] = sys.argv[4]
if len(sys.argv) > 5:
    req["in"] = sys.argv[5]
print(json.dumps({"PapInvoke": req}))
PY
}

shell_build
app_build
rig_up --trusted
shell_start
echo '{}' >"$RIG_RUNTIME/guard.json"

# The helper takes pages' trees on the interim carrier (agentd sets this when
# `[pap] interim = true`).
export PIKKO_PAP_INTERIM=1
# The helper starts only inside a Wayland session, and takes trees only from
# the app host it knows (this test build of it, through the test hooks).
export XDG_SESSION_TYPE=wayland PIKKO_PAP_INTERIM_APP_EXE
PIKKO_PAP_INTERIM_APP_EXE="$(readlink -f "$APP_BIN")"

# Two plain workbooks (no formats, so the row moves whole): a header, three
# rows, and a total under them.
export HOME="$RIG_RUNTIME/home"
BOOK="$HOME/Documents/Marks.pikkosheet"
BOOK2="$HOME/Documents/Term2.pikkosheet"
mkdir -p "$HOME/Documents"
python3 -I - "$BOOK" "$BOOK2" <<'PY'
import json, sys, zipfile

def cell(row, col, text):
    return {"row": row, "col": col, "input": text, "fmt": "General", "bold": False}

cells = [cell(0, 0, "Name"), cell(0, 1, "Mark"), cell(1, 0, "Asha"), cell(1, 1, "40"),
         cell(2, 0, "Ravi"), cell(2, 1, "35"), cell(3, 0, "Meena"), cell(3, 1, "38"),
         cell(4, 0, "Total"), cell(4, 1, "=SUM(B2:B4)")]
body = {"format_version": 1, "title": "Marks",
        "sheets": [{"name": "Sheet1", "col_widths": [], "cells": cells, "charts": []}]}
for path in sys.argv[1:]:
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("body.json", json.dumps(body))
PY

# The saved cells of workbook `$1`, one "A1=input" line each, in row then column order.
saved_cells() {
  python3 -I - "$1" <<'PY'
import json, sys, zipfile

body = json.loads(zipfile.ZipFile(sys.argv[1]).read("body.json"))
cells = sorted(body["sheets"][0]["cells"], key=lambda c: (c["row"], c["col"]))
for c in cells:
    if c["input"] != "":
        print(f'{chr(65 + c["col"])}{c["row"] + 1}={c["input"]}')
PY
}

APP_PAGE="" app_start office "$BOOK"
rig_wait 'app_title | grep -q "^Marks"' 60 || rig_assert_eq "$(app_title)" "Marks… - Office" "the workbook opened in a tab"

# drive's answer to one request, as JSON (the last line it prints).
pap() {
  "$DRIVE" --fake-guard "$RIG_RUNTIME/guard.json" "$(pap_request "$@")" | tail -n 1
}

# What a failure prints: the last answer, what the app said and refused, and
# the keyed nodes, nodes with actions and notices the helper sees.
explain() {
  echo "the last answer: $out" >&2
  echo "pages the window refused to load: $(app_json 's["refused_loads"]')" >&2
  grep -E '(app|pap): ' "$RIG_OUT/app-office.log" | tail -n 20 >&2 || true
  "$DRIVE" --fake-guard "$RIG_RUNTIME/guard.json" pap-dump all 3000 2>/dev/null |
    jq -c '(.nodes // .upserts // [])[] | select(.key != null or ((.actions // []) | length) > 0 or .role == "Status" or .role == "Alert") | {role, key, name, actions}' 2>&1 |
    head -n 60 >&2 || true
}

# The tab's editor registers its verbs once its page is up; asked until then.
out=""
insert_row() {
  out="$(pap org.pikkoos.Office sheet.insert_row '{"above": 3}' tab.0)"
  echo "$out" | grep -qi '"done"'
}
rig_wait insert_row 30 || {
  explain
  rig_assert_eq "no answer" "done" "sheet.insert_row runs by name"
}
rig_assert_eq "$(echo "$out" | python3 -I -c 'import json, sys; r = json.load(sys.stdin); print(bool(json.dumps(r).count("undo")))')" True "it gives an undo token"

out="$(pap org.pikkoos.Office press '{}' save)"
# Saved: the unsaved mark leaves the title.
rig_wait '! app_title | grep -q "(not saved)"' 20 || {
  explain
  rig_assert_eq "$(app_title)" "Marks - Office" "the save key saved it"
}

cells() { saved_cells "$1" | tr '\n' ' '; }
ROW0="A1=Name B1=Mark A2=Asha B2=40 A3=Ravi B3=35 A4=Meena B4=38 A5=Total B5==SUM(B2:B4) "
ROW1="A1=Name B1=Mark A2=Asha B2=40 A4=Ravi B4=35 A5=Meena B5=38 A6=Total B6==SUM(B2:B5) "
ROW2="A1=Name B1=Mark A2=Asha B2=40 A5=Ravi B5=35 A6=Meena B6=38 A7=Total B7==SUM(B2:B6) "
rig_assert_eq "$(cells "$BOOK")" "$ROW1" "the saved file has the new row"

# ---- a second workbook, in front of the first
office() { app_json '[w["title"] for w in s["windows"]]'; }
# The keys of the tabs marked selected.
selected() {
  "$DRIVE" --fake-guard "$RIG_RUNTIME/guard.json" pap-dump all 3000 2>/dev/null |
    jq -rs '[.[].nodes // [] | .[] | select(.role == "Tab" and ((.key // "") | test("^tab\\.[0-9]+$")) and (((.states // 0) / 4 | floor) % 2 == 1)) | .key] | join(" ")'
}
# A click by position on the Save of tab `$1`: its answer's kind.
click_save() {
  out="$("$DRIVE" --fake-guard "$RIG_RUNTIME/guard.json" \
    "{\"PapClick\": {\"app_id\": \"org.pikkoos.Office\", \"key\": \"save\", \"in\": \"$1\"}}" \
    2>"$RIG_RUNTIME/click.err" | tail -n 1)"
  echo "click on the Save of $1: $out; $(tail -n 2 "$RIG_RUNTIME/click.err")"
}
# The verb in tab `$1`, asked until its page is up.
insert_in() {
  out="$(pap org.pikkoos.Office sheet.insert_row '{"above": 3}' "$1")"
  echo "$out" | grep -qi '"done"'
}
# An assertion that prints what the helper sees when it fails.
check() {
  [ "$1" = "$2" ] || explain
  rig_assert_eq "$1" "$2" "$3"
}

rig_spawn "$APP_BIN" office "$BOOK2" >"$RIG_OUT/app-office-2.log" 2>&1
rig_wait 'app_title | grep -q "^Term2"' 30 || check "$(office)" "Term2 - Office" "the second workbook opened in a tab"
rig_wait 'insert_in tab.1' 30 || check "$out" "done" "a verb runs in the second workbook"
rig_wait 'app_title | grep -q "^Term2 (not saved)"' 10 || check "$(office)" "Term2 (not saved) - Office" "the second workbook changed"
check "$(selected)" "tab.1" "the tab that shows is the one selected"

# The first workbook is behind it: its Save is nowhere to click.
click_save tab.0
check "$(echo "$out" | jq -r .kind)" error "the hidden tab's Save can't be clicked"
# A verb by name still runs there, and only there. It makes its page read
# itself again while hidden: still nothing to click.
out="$(pap org.pikkoos.Office sheet.insert_row '{"above": 3}' tab.0)"
check "$(echo "$out" | grep -ci '"done"')" 1 "a verb runs in the hidden tab"
click_save tab.0
check "$(echo "$out" | jq -r .kind)" error "nor after a verb changed it"
sleep 1
check "$(app_title)" "Term2 (not saved) - Office" "no click saved the workbook that shows"
out="$(pap org.pikkoos.Office press '{}' save tab.0)"
rig_wait '[ "$(cells "$BOOK")" = "$ROW2" ]' 20 || check "$(cells "$BOOK")" "$ROW2" "the hidden tab's save key saved its own file"
check "$(cells "$BOOK2")" "$ROW0" "and not the other"

# The tab that shows is clicked where it is, and saves its own file.
click_save tab.1
check "$(echo "$out" | jq -r .kind)" "done" "the Save that shows is clicked"
rig_wait '[ "$(cells "$BOOK2")" = "$ROW1" ]' 20 || check "$(cells "$BOOK2")" "$ROW1" "the click saved the second workbook"
check "$(cells "$BOOK")" "$ROW2" "and not the first"

# The first is shown again: its Save is clickable where it is drawn, and the
# second's is not.
rig_spawn "$APP_BIN" office "$BOOK" >>"$RIG_OUT/app-office-2.log" 2>&1
rig_wait 'app_title | grep -q "^Marks - Office"' 30 || check "$(office)" "Marks - Office" "the first workbook shows again"
check "$(selected)" "tab.0" "the tab shown again is the one selected"
out="$(pap org.pikkoos.Office sheet.insert_row '{"above": 3}' tab.0)"
rig_wait 'app_title | grep -q "^Marks (not saved)"' 10 || check "$(office)" "Marks (not saved) - Office" "the first workbook changed"
click_save tab.1
check "$(echo "$out" | jq -r .kind)" error "the second tab's Save can't be clicked now"
click_save tab.0
check "$(echo "$out" | jq -r .kind)" "done" "the first tab's can"
rig_wait 'app_title | grep -q "^Marks - Office"' 20 || check "$(office)" "Marks - Office" "the click saved the first workbook"
check "$(cells "$BOOK2")" "$ROW1" "and not the second"

# ---- undo of a verb done in a tab
ROW3="A1=Name B1=Mark A2=Asha B2=40 A6=Ravi B6=35 A7=Meena B7=38 A8=Total B8==SUM(B2:B7) "
check "$(cells "$BOOK")" "$ROW3" "the first workbook has three new rows"
# The undo token in the last answer.
token() {
  echo "$out" | python3 -I -c 'import json, sys
print(bytes(json.load(sys.stdin)["value"]["done"]["undo_token"]).decode())'
}
# The undo of the change token `$1` names, made in tab `$2`.
undo() {
  out="$("$DRIVE" --fake-guard "$RIG_RUNTIME/guard.json" \
    "{\"PapUndo\": {\"app_id\": \"org.pikkoos.Office\", \"namespace\": \"sheet\", \"tab\": \"$2\", \"token\": \"$1\"}}" |
    tail -n 1)"
}
# Saves tab `$1` by name, until its file `$2` holds `$3`; `$4` says why.
save_tab() {
  out="$(pap org.pikkoos.Office press '{}' save "$1")"
  rig_wait "[ \"\$(cells '$2')\" = '$3' ]" 20 || check "$(cells "$2")" "$3" "$4"
}

# A row in each, then the first workbook's is taken back.
insert_in tab.0 || check "$out" "done" "a row in the first workbook"
FIRST="$(token)"
insert_in tab.1 || check "$out" "done" "a row in the second workbook"
SECOND="$(token)"
undo "$FIRST" tab.0
check "$out" '{"kind":"app_undo","value":"done"}' "undo reaches the tab that made the change"
save_tab tab.1 "$BOOK2" "$ROW2" "the second workbook keeps its row"
save_tab tab.0 "$BOOK" "$ROW3" "the first workbook has its rows back"

# A token is used once, and no other workbook takes it.
undo "$FIRST" tab.0
check "$(echo "$out" | jq -r .kind)" error "a token already used is refused"
# Asked of a tab that didn't make it (its number was used again): that one
# says no, and the one that made it takes it back.
undo "$SECOND" tab.0
check "$out" '{"kind":"app_undo","value":"done"}' "the workbook that made the change takes it back"
save_tab tab.1 "$BOOK2" "$ROW1" "the second workbook has its rows back"
save_tab tab.0 "$BOOK" "$ROW3" "and the first is as it was"

# The tab is closed: said plainly, and nothing is put back by guess.
tabs() {
  "$DRIVE" --fake-guard "$RIG_RUNTIME/guard.json" pap-dump all 3000 2>/dev/null |
    jq -rs '[.[].nodes // [] | .[] | select(.role == "Tab" and ((.key // "") | test("^tab\\.[0-9]+$"))) | .key] | join(" ")'
}
insert_in tab.1 || check "$out" "done" "another row in the second workbook"
SECOND="$(token)"
save_tab tab.1 "$BOOK2" "$ROW2" "the second workbook is saved with it"
# The last tab's close (the driver takes the last node with the key).
out="$(pap org.pikkoos.Office press '{}' tab.close)"
rig_wait '[ "$(tabs)" = tab.0 ]' 30 || check "$(tabs)" "tab.0" "the second workbook's tab closed"
undo "$SECOND" tab.1
check "$(echo "$out" | jq -r .value)" "That document isn't open any more." "undo says the document is closed"
check "$(app_title)" "Marks - Office" "nothing changed in the workbook still open"
check "$(cells "$BOOK")" "$ROW3" "nor in its file"
check "$(cells "$BOOK2")" "$ROW2" "nor in the closed one's"
echo "t_pap_office: PASS"
