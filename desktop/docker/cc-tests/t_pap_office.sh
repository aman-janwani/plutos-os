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
#     lower, and the total's formula pointing one row further.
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
# (JSON) in the window of app `$1`; with a key `$4`, on the node keyed `$4`.
pap_request() {
  python3 -I - "$@" <<'PY'
import json, sys

app, verb, params = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
req = {"app_id": app, "verb": verb, "params": params, "timeout_ms": 2000}
if len(sys.argv) > 4:
    req["key"] = sys.argv[4]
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

# A plain workbook (no formats, so the row moves whole): a header, three
# rows, and a total under them.
export HOME="$RIG_RUNTIME/home"
BOOK="$HOME/Documents/Marks.pikkosheet"
mkdir -p "$HOME/Documents"
python3 -I - "$BOOK" <<'PY'
import json, sys, zipfile

def cell(row, col, text):
    return {"row": row, "col": col, "input": text, "fmt": "General", "bold": False}

cells = [cell(0, 0, "Name"), cell(0, 1, "Mark"), cell(1, 0, "Asha"), cell(1, 1, "40"),
         cell(2, 0, "Ravi"), cell(2, 1, "35"), cell(3, 0, "Meena"), cell(3, 1, "38"),
         cell(4, 0, "Total"), cell(4, 1, "=SUM(B2:B4)")]
body = {"format_version": 1, "title": "Marks",
        "sheets": [{"name": "Sheet1", "col_widths": [], "cells": cells, "charts": []}]}
with zipfile.ZipFile(sys.argv[1], "w") as z:
    z.writestr("body.json", json.dumps(body))
PY

# The saved workbook's cells, one "A1=input" line each, in row then column order.
saved_cells() {
  python3 -I - "$BOOK" <<'PY'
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

rig_assert_eq "$(saved_cells | tr '\n' ' ')" \
  "A1=Name B1=Mark A2=Asha B2=40 A4=Ravi B4=35 A5=Meena B5=38 A6=Total B6==SUM(B2:B5) " \
  "the saved file has the new row"
echo "t_pap_office: PASS"
