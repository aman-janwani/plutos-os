#!/usr/bin/env bash
# The PAP conformance app (Task 26, core/pap-conformance) against the three
# providers Plutos ships. Each must pass every scenario; pap-conformance exits
# 0 only then, and its JSON report must name all thirteen.
#   web_provider_passes: pap-web, in the conformance page
#     (desktop/ui/src/apps/testapp/pap-conformance) of a pikko-app window
#   reference_provider_passes: the Rust reference, `probe pap-provider APP_ID
#     reference`
#   accesskit_provider_passes: pap-accesskit (Task 40), in a small AccessKit
#     app of its own (`core/pap-accesskit/examples/conformance.rs`)
#   a_broken_provider_fails: the reference with its rules broken on purpose
#     (`probe pap-provider APP_ID broken`: it runs late invokes and unknown
#     verbs, sends a secure value, resends what didn't change, counts text
#     offsets in UTF-16 units, sends a diff after a drop before its
#     snapshot and renumbers its item when observed again) fails exactly
#     those scenarios, so a pass above means
#     something
#
# The checker binds the consumer on the trusted socket, which the test-hook
# labwc allows a program named pap-conformance (Task 21, F4). The probe's
# pap-admin plays the shell and grants the rights (Task 24 is the shell's).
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
# shellcheck source=pap_lib.sh
. desktop/docker/cc-tests/pap_lib.sh

TMP="$(mktemp -d /tmp/cc-pap-conformance.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.json "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 40 "$f" | cut -c -800 >&2; done; }; exec 5>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
fail() { echo "$*" >&2; exit 1; }

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
cargo build --quiet --manifest-path core/Cargo.toml -p pap-conformance
cargo build --quiet --manifest-path core/Cargo.toml -p pap-accesskit --example conformance
PROBE="$PWD/core/target/debug/examples/probe"
AK_APP="$PWD/core/target/debug/examples/conformance"
# labwc knows the checker by its program's name.
CONF="$PWD/core/target/debug/pap-conformance"

PAP_DIR="$TMP/pap"
mkdir -p "$PAP_DIR/bin" "$PAP_DIR/cgroups"
cp "$PROBE" "$PAP_DIR/bin/pikko-shell"
export PIKKO_LABWC_TEST_CGROUP_DIR="$PAP_DIR/cgroups"
export PIKKO_LABWC_TEST_SOCK="$PAP_DIR/hook.sock"

shell_ui_ready || fail "no UI build"
[ -f "$PIKKO_UI_DIST/apps/testapp/pap-conformance/index.html" ] ||
  fail "the UI build has no conformance page; run desktop/docker/ui-run.sh npm run build:test"
app_build
WEB_APP="$(pap_app_bin "$APP_BIN")"

# The reference provider, and the AccessKit app, each an app of its own in a
# Flatpak scope.
REF_ID=org.plutos.PapReference
AK_ID=org.plutos.PapAccessKit
as_app() { # SCRIPT APP_ID: SCRIPT runs its command as APP_ID
  cat >"$PAP_DIR/bin/$1" <<E2
#!/usr/bin/env bash
printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-$2-%s.scope\n' "\$\$" >"$PAP_DIR/cgroups/\$\$"
exec "\$@"
E2
  chmod +x "$PAP_DIR/bin/$1"
}
as_app as-ref "$REF_ID"
as_app as-ak "$AK_ID"

rig_up --trusted
pap_admin_up
pap_grant org.pikkoos.Notes 7
pap_grant "$REF_ID" 7
pap_grant "$AK_ID" 7
export XDG_SESSION_TYPE=wayland HOME="$TMP/home" XDG_DATA_HOME="$TMP/data"
mkdir -p "$HOME/Documents"

SCENARIOS='["hello_lists_features","snapshot_then_diffs_apply_cleanly","upserts_carry_only_changed_fields","text_delta_matches_value","snapshot_parts_complete","overflow_sets_resync_and_next_commit_is_snapshot","secure_nodes_have_no_value","invoke_press_returns_done_with_result_seq","late_invoke_is_refused_late_and_not_run","unknown_verb_is_refused","no_frames_while_unobserved","ids_never_reused","unknown_role_keeps_raw_string"]'

# Runs the checker on PROVIDER; RC is its exit code, $TMP/NAME.json its report.
conform() { # NAME PROVIDER
  RC=0
  "$CONF" --provider "$2" --json >"$TMP/$1.json" 2>"$TMP/$1.err" || RC=$?
  echo "$1: exit $RC"
  jq -r '.scenarios[] | "  \(if .pass then "PASS" else "FAIL" end) \(.name)\(if .pass then "" else ": \(.detail)" end)"' "$TMP/$1.json" || true
}
names() { jq -c '[.scenarios[].name]' "$TMP/$1.json"; }
failed() { jq -c '[.scenarios[] | select(.pass | not) | .name] | sort' "$TMP/$1.json"; }

# Every provider is checked before anything is judged, so a failure shows all
# four reports.
conform web "env PIKKO_APP_TEST_PAGE=testapp/pap-conformance '$WEB_APP' notes"
WEB_RC=$RC
conform reference "'$PAP_DIR/bin/as-ref' '$PROBE' pap-provider org.plutos.PapReferenceWindow reference"
REF_RC=$RC
conform broken "'$PAP_DIR/bin/as-ref' '$PROBE' pap-provider org.plutos.PapReferenceWindow broken"
BROKEN_RC=$RC
conform accesskit "'$PAP_DIR/bin/as-ak' '$AK_APP' org.plutos.PapAccessKitWindow"
AK_RC=$RC

# ---- web_provider_passes
rig_assert_eq "$(names web)" "$SCENARIOS" "the report names every scenario, in order"
rig_assert_eq "$(failed web)" "[]" "pap-web passes every scenario"
rig_assert_eq "$WEB_RC" 0 "and the checker says so with its exit code"
echo "ok: web_provider_passes"

# ---- reference_provider_passes
rig_assert_eq "$(names reference)" "$SCENARIOS" "the report names every scenario, in order"
rig_assert_eq "$(failed reference)" "[]" "the Rust reference passes every scenario"
rig_assert_eq "$REF_RC" 0 "and the checker says so with its exit code"
echo "ok: reference_provider_passes"

# ---- accesskit_provider_passes
rig_assert_eq "$(names accesskit)" "$SCENARIOS" "the report names every scenario, in order"
rig_assert_eq "$(failed accesskit)" "[]" "pap-accesskit passes every scenario"
rig_assert_eq "$AK_RC" 0 "and the checker says so with its exit code"
echo "ok: accesskit_provider_passes"

# ---- a_broken_provider_fails
rig_assert_eq "$(failed broken)" '["ids_never_reused","late_invoke_is_refused_late_and_not_run","overflow_sets_resync_and_next_commit_is_snapshot","secure_nodes_have_no_value","text_delta_matches_value","unknown_verb_is_refused","upserts_carry_only_changed_fields"]' "the broken rules, and only they, fail"
rig_assert_eq "$BROKEN_RC" 1 "and the exit code says so"
echo "ok: a_broken_provider_fails"
