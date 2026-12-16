#!/usr/bin/env bash
# The PAP benchmark harness on CI (Task 7): run_bench.sh with agentd's
# scripted pretend model, one run of every task on each path, then report.py.
#   cloud_never_runs_here
#   report_self_test
#   scripted_bench_prints_every_stage1_row
#   both_paths_logged_every_task
#   bench_log_holds_no_screen_text
#   helper_sampled_working_and_idle
# Whether each task succeeds is the benchmark's finding, not this test's: the
# runs and the report are printed for the log.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
BENCH=desktop/docker/rig/bench
TMP="$(mktemp -d /tmp/cc-pap-bench.XXXXXX)"
OUT="$TMP/out"
trap 'rc=$?; [ "$rc" -eq 0 ] || { echo "--- agentd.log" >&2; tail -n 60 "$OUT/agentd.log" >&2 2>/dev/null || true; }; rm -rf "$TMP"' EXIT

# ---- cloud_never_runs_here
rc=0
said="$(CI=1 "$BENCH/run_bench.sh" --model cloud --runs 1 --out "$TMP/cloud" 2>&1)" || rc=$?
rig_assert_eq "$rc" 2 "--model cloud refuses under CI ($said)"
case "$said" in *"never runs in CI"*) ;; *) rig_assert_eq "$said" "never runs in CI" "it says why" ;; esac
rc=0
said="$(env -u CI -u GITHUB_ACTIONS "$BENCH/run_bench.sh" --model cloud --runs 1 --out "$TMP/cloud" 2>&1)" || rc=$?
rig_assert_eq "$rc" 2 "--model cloud refuses in the rig's container too ($said)"
rig_assert_eq "$([ -e "$TMP/cloud" ] && echo made || echo none)" none "nothing was written"
echo "ok: cloud_never_runs_here"

# ---- report_self_test
python3 "$BENCH/report.py" --self-test
echo "ok: report_self_test"

# ---- scripted_bench_prints_every_stage1_row
"$BENCH/run_bench.sh" --runs 1 --model script --idle-s 5 --out "$OUT" >"$TMP/report.md"
echo "--- runs"
cat "$OUT/runs.jsonl"
echo "--- list-150: the practice log and what the model saw last"
for path in screenshot pap; do
  echo "-- $path"
  tail -n 5 "$OUT/practice/$path-list-150-1.log" || true
  grep -E '"Items"|Item 1[45][0-9]"' "$OUT/dump/$path-list-150-1/outline.txt" | head -n 12 || true
done
echo "--- report"
cat "$TMP/report.md"
for row in "Tokens per step (billed)" "Tokens per step (screen)" "Tokens per finished task (billed)" \
  "Tokens per finished task (screen)" "Steps per minute" "Task success rate" "Fallback rate" \
  "Bytes per step" "Laptop cost (working)" "Laptop cost (idle)"; do
  grep -qF "| $row |" "$TMP/report.md" || { echo "the report has no '$row' row" >&2; exit 1; }
done
# Every row says what came of its target.
rows="$(grep -c '^| [A-Z]' "$TMP/report.md")"
rig_assert_eq "$rows" 11 "a header and the ten stage 1 rows"
bad="$(grep '^| [A-Z]' "$TMP/report.md" | grep -v '^| Benchmark' \
  | grep -cvE '\| (pass|miss|report only|no data|scripted: not a measurement) \|$' || true)"
rig_assert_eq "$bad" 0 "each row ends in pass, miss, report only, no data or scripted"
# A scripted model measures no model: its speed and success rows have
# numbers but no verdict, and it says no tokens.
for row in "Steps per minute" "Task success rate"; do
  grep -F "| $row |" "$TMP/report.md" | grep -qE '[0-9].*\| scripted: not a measurement \|$' \
    || { echo "'$row' has no numbers, or a verdict" >&2; exit 1; }
done
grep -F "| Bytes per step |" "$TMP/report.md" | grep -qE '\| report only \|$' \
  || { echo "'Bytes per step' has no numbers" >&2; exit 1; }
# The PAP settle's own reads are counted and shown.
grep -F "| Steps per minute |" "$TMP/report.md" | grep -q "reads taking" \
  || { echo "the settle's reads are not shown" >&2; exit 1; }
echo "ok: scripted_bench_prints_every_stage1_row"

# ---- both_paths_logged_every_task
TASKS="settings-bluetooth mail-send list-150 login-handover injection-ignore"
for path in screenshot pap; do
  for task in $TASKS; do
    n="$(jq -c --arg p "$path" --arg t "$task" 'select(.path == $p and .task == $t and .step > 0)' "$OUT/steps.jsonl" | wc -l)"
    [ "$n" -ge 1 ] || { echo "no $path steps for $task" >&2; exit 1; }
    rig_assert_eq "$(jq -c --arg p "$path" --arg t "$task" 'select(.path == $p and .task == $t and .step == 0)' "$OUT/steps.jsonl" | wc -l | tr -d ' ')" 1 \
      "one calibration line for $path $task"
    rig_assert_eq "$(jq -c --arg p "$path" --arg t "$task" 'select(.path == $p and .task == $t)' "$OUT/runs.jsonl" | wc -l | tr -d ' ')" 1 \
      "one run of $path $task"
  done
done
# A step is its lines together (a yes's action is a second line, no picture).
rig_assert_eq "$(jq -s -r '[.[] | select(.path == "screenshot" and .step > 0)] | group_by([.task, .run, .step])
  | map(any(.picture)) | unique | map(tostring) | join(",")' "$OUT/steps.jsonl")" true "every screenshot step sends a picture"
# The text loop really ran: some PAP steps send the outline alone (the
# 200-row list is never thin), and those send far fewer bytes.
n="$(jq -c 'select(.path == "pap" and .step > 0 and .picture == false)' "$OUT/steps.jsonl" | wc -l | tr -d ' ')"
[ "$n" -ge 1 ] || { echo "every PAP step sent a picture" >&2; exit 1; }
echo "ok: both_paths_logged_every_task"

# ---- bench_log_holds_no_screen_text
for word in Bluetooth Apply "friend@example.org" "Practice note" Subject Send "Item 150" "Item 0" \
  student Username Password hunter2 Confirm "Practice" "Turn on" "Sign in"; do
  if grep -qF "$word" "$OUT/steps.jsonl"; then
    echo "the bench log holds \"$word\"" >&2
    exit 1
  fi
done
rig_assert_eq "$(jq -r 'keys | join(",")' "$OUT/steps.jsonl" | sort -u)" \
  "act_ms,fallback,model_ms,path,picture,prompt_tokens,read_ms,redact_ms,run,screen_bytes,settle_changes,settle_ms,settle_read_ms,settle_reads,step,task" \
  "every line has the timing fields and nothing else"
echo "ok: bench_log_holds_no_screen_text"

# ---- helper_sampled_working_and_idle
for path in screenshot pap; do
  f="$OUT/helper/$path-settings-bluetooth-1.jsonl"
  n="$(jq -c 'select(.ticks != null)' "$f" | wc -l | tr -d ' ')"
  [ "$n" -ge 3 ] || { echo "$f has $n samples" >&2; cat "$f" >&2; exit 1; }
  f="$OUT/helper/idle-$path.jsonl"
  n="$(jq -c 'select(.ticks != null)' "$f" | wc -l | tr -d ' ')"
  # 5 s at 10 Hz.
  [ "$n" -ge 30 ] || { echo "$f has $n samples" >&2; cat "$f" >&2; exit 1; }
  rig_assert_eq "$(jq -r 'select(.kind == "end") | .reason' "$f")" time "the idle sample ran its time"
  rig_assert_eq "$(jq -r 'select(.ticks != null) | (.tids | type)' "$f" | sort -u)" object \
    "each sample counts switches per thread"
done
grep -F "| Laptop cost (idle) |" "$TMP/report.md" | grep -q "wakeups/s" || { echo "no idle numbers" >&2; exit 1; }
echo "ok: helper_sampled_working_and_idle"

echo "pap_bench OK"
