#!/usr/bin/env bash
# `pikko-browser --doctor` in a live session (Task 45a). The rig runs under
# the pikko-rig AppArmor profile on the test box, so WebKit's bubblewrap
# sandbox is really on here.
#   doctor_reports_sandbox_on      exit 0, "sandbox":"on", a web process in its
#                                  own pid namespace with Seccomp 2
#   doctor_names_missing_h264      the rig has no gstreamer1.0-libav, so
#                                  avdec_h264 is false (and the free decoders are there)
#   disable_variable_is_ignored    WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 in the
#                                  environment: the browser removes it, the sandbox stays on
#   text_form_says_on              the plain form says "Sandbox: on"
# Ubuntu's own labwc is enough: nothing here needs pikko-labwc's protocols.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
unset RIG_LABWC RIG_TRUSTED
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-browser-doctor.XXXXXX)"
trap 'rig_down; rm -rf "$TMP"' EXIT

# The browser's own page (its chrome) arrives in Task 45b; --doctor shows no
# page, so without a UI build an empty one is embedded.
if [ -z "${PIKKO_UI_DIST:-}" ]; then
  if [ -d desktop/ui/dist ]; then
    PIKKO_UI_DIST="$PWD/desktop/ui/dist"
  else
    mkdir -p "$TMP/dist"
    PIKKO_UI_DIST="$TMP/dist"
  fi
fi
export PIKKO_UI_DIST
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --locked --manifest-path desktop/Cargo.toml -p pikko-browser
BROWSER="$PWD/desktop/target/debug/pikko-browser"

rig_up

# doctor_reports_sandbox_on
rc=0
"$BROWSER" --doctor --json >"$TMP/doctor.json" 2>"$TMP/doctor.err" || rc=$?
cat "$TMP/doctor.json"
[ -s "$TMP/doctor.err" ] && { echo "--- stderr"; cat "$TMP/doctor.err"; }
rig_assert_eq "$rc" 0 "doctor_reports_sandbox_on: --doctor exits 0"
grep -q '"sandbox":"on"' "$TMP/doctor.json" || { echo "doctor_reports_sandbox_on: no \"sandbox\":\"on\"" >&2; exit 1; }
rig_assert_eq "$(jq -r '.own_pid_namespace' "$TMP/doctor.json")" true "doctor_reports_sandbox_on: own pid namespace"
rig_assert_eq "$(jq -r '.seccomp' "$TMP/doctor.json")" 2 "doctor_reports_sandbox_on: Seccomp 2"
pid="$(jq -r '.web_process' "$TMP/doctor.json")"
[[ "$pid" =~ ^[0-9]+$ ]] || { echo "doctor_reports_sandbox_on: no web process pid ($pid)" >&2; exit 1; }
rig_assert_eq "$(jq -r '.webkit | test("^[0-9]+\\.[0-9]+\\.[0-9]+$")' "$TMP/doctor.json")" true "doctor_reports_sandbox_on: the WebKit version"
echo "PASS doctor_reports_sandbox_on"

# doctor_names_missing_h264
rig_assert_eq "$(jq -r '.codecs.avdec_h264' "$TMP/doctor.json")" false "doctor_names_missing_h264: avdec_h264"
rig_assert_eq "$(jq -r '.codecs.avdec_aac' "$TMP/doctor.json")" false "doctor_names_missing_h264: avdec_aac"
rig_assert_eq "$(jq -r '.codecs.opusdec' "$TMP/doctor.json")" true "doctor_names_missing_h264: opusdec (plugins-base)"
rig_assert_eq "$(jq -r '.codecs | length' "$TMP/doctor.json")" 4 "doctor_names_missing_h264: four codecs"
rig_assert_eq "$(jq -r '.features | length' "$TMP/doctor.json")" 4 "doctor_names_missing_h264: four features"
echo "PASS doctor_names_missing_h264"

# disable_variable_is_ignored
rc=0
WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 "$BROWSER" --doctor --json >"$TMP/disabled.json" 2>"$TMP/disabled.err" || rc=$?
cat "$TMP/disabled.json"
rig_assert_eq "$rc" 0 "disable_variable_is_ignored: --doctor exits 0"
grep -q '"sandbox":"on"' "$TMP/disabled.json" || { echo "disable_variable_is_ignored: the variable turned the sandbox off" >&2; exit 1; }
echo "PASS disable_variable_is_ignored"

# text_form_says_on
rc=0
"$BROWSER" --doctor >"$TMP/doctor.txt" 2>&1 || rc=$?
cat "$TMP/doctor.txt"
rig_assert_eq "$rc" 0 "text_form_says_on: --doctor exits 0"
grep -q '^Sandbox: on' "$TMP/doctor.txt" || { echo "text_form_says_on: no 'Sandbox: on' line" >&2; exit 1; }
echo "PASS text_form_says_on"

echo "t_browser_doctor ok"
