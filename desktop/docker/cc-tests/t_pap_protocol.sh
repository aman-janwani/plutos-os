#!/usr/bin/env bash
# plutos_agent_v1 (Tasks 20 and 21): an app (the probe's pap-provider, on an
# apps' socket) hands pikko-labwc a sealed memfd ring for its window; a
# consumer (the probe's pap-consumer, on the trusted socket) gets it while
# the app's identity has the see right, which only the admin (the shell) sets.
#
# The probe is copied under the names the compositor's bind rules look at:
# pap-conformance (the consumer, test-hook builds only), pikko-shell (the
# admin) and pikko-input-helper, started by a copy of bash called agentd (the
# consumer, every build). An app's identity is the scope of its cgroup; the
# rig has no systemd, so the test-hook build reads a provider's cgroup text
# from $PIKKO_LABWC_TEST_CGROUP_DIR/<pid> (as_app writes it).
#
# Session 1, the test-hook build:
#   consumer_global_absent_on_apps_socket
#   provider_global_present_on_apps_socket
#   only_pikko_shell_binds_admin
#   only_agentds_helper_binds_consumer
#   pap_conformance_binds_consumer_only_with_test_hooks (the C bind rule run
#     with the hooks flag on and off; session 2 shows the release build)
#   scope_vectors_agree_in_rust_and_c (core/pikko-input-helper's vector
#     file, through the compositor's own cgroup reader)
#   app_without_see_never_reaches_consumer (and the app's own xdg app_id
#     decides nothing)
#   ring_reaches_consumer_with_window_id (app_id is the identity)
#   observed_toggles_without_identity (with the union of two consumers'
#     features, sent again when it changes)
#   commit_is_latched_on_surface_commit
#   scene_removed_on_unmap, and a remap starts afresh
#   invoke_without_act_is_refused (and goes through with act)
#   invoke_payload_is_capped_at_4000_bytes
#   invokes_are_rate_limited_per_scene
#   the_lock_stops_invoke_and_commits (and they resume on unlock)
#   never_readable_app_cannot_be_granted
#   flatpak_and_snap_scopes_give_their_ids
#   dock_launched_app_gets_its_id
#   set_ring_needs_a_toplevel
#   rings_per_client_are_capped
#   unsealed_ring_is_a_protocol_error (and every other broken ring)
#   long_xdg_app_id_is_not_sent
#   lock_surface_has_no_scene (session lock, and the prompt namespace)
#   never_readable_scene_cannot_be_asked_for_twice
# Session 2, the shipped build (the .deb's labwc):
#   pap_conformance_binds_consumer_only_with_test_hooks (release half)
#   release_build_passes_no_ring_without_identity
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-pap-protocol.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 40 "$f" >&2; done; }; exec 4>&- 5>&- 6>&- 7>&- 8>&- 9>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
APP=org.pikkoos.PapProbe # the xdg app_id the provider sets: its own word
SCOPE=app-flatpak-org.pikkoos.PapReal-4242.scope
ID=org.pikkoos.PapReal # what SCOPE names: the provider's identity
RING_BYTES=262144      # pap_schema::DEFAULT_RING_BYTES, what the probe makes
VECTORS=core/pikko-input-helper/tests/fixtures/scope-ids.json
SNAP_UUID=0f6c1c1e-5d2b-4c53-9a53-2b4f3c8d7e11

cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
PROBE="$PWD/core/target/debug/examples/probe"

fail() { echo "$*" >&2; exit 1; }

# The probe under the names the bind rules check (/proc/<pid>/exe's file
# name, so copies, not links), and bash under agentd's name (a process's
# comm is the file name it was started from).
BIN="$TMP/bin"
mkdir -p "$BIN"
for name in pap-conformance pikko-shell pikko-input-helper; do cp "$PROBE" "$BIN/$name"; done
cp "$(command -v bash)" "$BIN/agentd"
# "${HELPER[@]}" ARGS…: the probe as pikko-input-helper, started by "agentd"
# (a list `cmd; exit`, so bash forks it rather than exec it).
HELPER=("$BIN/agentd" -c '"$0" "$@"; exit $?' "$BIN/pikko-input-helper")

CGROUPS="$TMP/cgroups"
mkdir -p "$CGROUPS"
export PIKKO_LABWC_TEST_CGROUP_DIR="$CGROUPS"
export PIKKO_LABWC_TEST_SOCK="$TMP/hook.sock"

# as_app SCOPE CMD…: runs CMD as an app in that systemd scope, as far as the
# test-hook labwc can tell (call it in a subshell: it execs).
as_app() {
  local scope="$1"
  shift
  printf '0::/user.slice/user-1000.slice/user@1000.service/app.slice/%s\n' "$scope" >"$CGROUPS/$BASHPID"
  exec "$@"
}

# hook LINE: one command on the test-hook socket; prints its answer.
hook() {
  python3 - "$PIKKO_LABWC_TEST_SOCK" "$1" <<'PY'
import socket
import sys

s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.settimeout(5)
s.sendall((sys.argv[2] + "\n").encode())
buf = b""
while not buf.endswith(b"\n"):
    chunk = s.recv(65536)
    if not chunk:
        break
    buf += chunk
sys.stdout.write(buf.decode())
PY
}

# A session: the trusted socket in WAYLAND_DISPLAY and an apps' socket (a
# security-context socket, what every app gets) at $APPS.
start_session() { # TAG
  rig_up --trusted
  APPS="$RIG_RUNTIME/wayland-apps"
  local ready="$TMP/$1-apps.out"
  rig_spawn "$PROBE" sandbox-socket "$APPS" >"$ready" 2>>"$TMP/$1-probe.err"
  rig_wait "grep -q '^ready' '$ready'" 15 || fail "no apps socket"
  rig_spawn "$PROBE" toplevels >"$TMP/$1-toplevels.out" 2>>"$TMP/$1-probe.err"
}

# A consumer on the trusted socket, its commands on fd 7 (CMD… starts it:
# the pap-conformance copy, or "${HELPER[@]}").
start_consumer() { # TAG CMD…
  local tag="$1"
  shift
  CONS="$TMP/$tag-consumer.out"
  mkfifo "$TMP/$tag-consumer.in"
  # Read-write, so neither this open nor the probe's blocks on the other.
  exec 7<>"$TMP/$tag-consumer.in"
  # Not rig_spawn: a background job's stdin is /dev/null unless the job
  # itself redirects it.
  "$@" pap-consumer <"$TMP/$tag-consumer.in" >"$CONS" 2>"$TMP/$tag-consumer.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"bound\":true" "$CONS"' 15 || fail "the consumer did not bind"
}

# A second consumer, B, its commands on fd 9.
start_consumer_b() { # TAG
  CONS2="$TMP/$1-consumer-b.out"
  mkfifo "$TMP/$1-consumer-b.in"
  exec 9<>"$TMP/$1-consumer-b.in"
  "$BIN/pap-conformance" pap-consumer <"$TMP/$1-consumer-b.in" >"$CONS2" 2>"$TMP/$1-consumer-b.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"bound\":true" "$CONS2"' 15 || fail "consumer B did not bind"
}

# The admin (the shell's side) on the trusted socket, its commands on fd 5.
start_admin() { # TAG
  ADM="$TMP/$1-admin.out"
  mkfifo "$TMP/$1-admin.in"
  exec 5<>"$TMP/$1-admin.in"
  "$BIN/pikko-shell" pap-admin <"$TMP/$1-admin.in" >"$ADM" 2>"$TMP/$1-admin.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"bound\":true" "$ADM"' 15 || fail "pikko-shell did not bind the admin"
}

# The provider on the apps' socket, in SCOPE, its commands on fd 8.
start_provider() { # TAG
  PROV="$TMP/$1-provider.out"
  mkfifo "$TMP/$1-provider.in"
  exec 8<>"$TMP/$1-provider.in"
  (as_app "$SCOPE" env WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider "$APP" good) \
    <"$TMP/$1-provider.in" >"$PROV" 2>"$TMP/$1-provider.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"mapped\":true" "$PROV"' 15 || fail "the provider's window did not map"
}

count() { # FILE JQ
  jq -c "$2" "$1" 2>/dev/null | grep -c . || true
}

# Sends a command and waits for the probe's answer: one more JSON line
# matching JQ than before.
cmd() { # FD FILE COMMAND JQ
  local before
  before="$(count "$2" "$4")"
  echo "$3" >&"$1"
  rig_wait "[ \"\$(count '$2' '$4')\" -gt $before ]" 15 || fail "no answer to '$3'"
}

# grant APP_ID RIGHTS [FLAGS]: the admin sets one entry of the rights table.
grant() { cmd 5 "$ADM" "set $1 $2 ${3:-0}" 'select(.done == "set")'; }

# Waits until FILE has at least N lines matching JQ.
wait_n() { # FILE JQ N WHAT
  rig_wait "[ \"\$(count '$1' '$2')\" -ge $3 ]" 15 || fail "$4"
}

# The window id pikko_toplevel_info_v1 gives the app's window.
window_id() { # TAG
  jq -r --arg a "$APP" 'select(.app_id == $a) | .id' "$TMP/$1-toplevels.out" 2>/dev/null | tail -n 1
}

# The Nth observed event the provider got, as one JSON line.
observed() { # N
  jq -c 'select(.observed) | .observed' "$PROV" | sed -n "$1p"
}

# refused CMD…: CMD (a probe that binds a global and says so) must exit 1
# because the global is not offered to it; GLOBAL names it.
refused() { # GLOBAL CMD…
  local global="$1" rc=0
  shift
  timeout 10 "$@" </dev/null >"$TMP/refused.out" 2>"$TMP/refused.err" || rc=$?
  rig_assert_eq "$rc" 1 "$* cannot bind $global"
  grep -q "does not offer $global" "$TMP/refused.err" || fail "$* failed for another reason: $(cat "$TMP/refused.err")"
}

# binds CMD…: CMD (pap-consumer or pap-admin) binds within 5 s.
binds() {
  timeout 5 "$@" </dev/null >"$TMP/binds.out" 2>"$TMP/binds.err" || true
  grep -q '"bound":true' "$TMP/binds.out" || fail "$* did not bind: $(cat "$TMP/binds.err")"
}

# ---- session 1: the test-hook build
start_session hooks
rig_wait '[ -S "$PIKKO_LABWC_TEST_SOCK" ]' 10 || fail "no test-hook socket: build labwc with --test-hooks"

WAYLAND_DISPLAY="$APPS" "$PROBE" globals >"$TMP/apps.globals"
"$PROBE" globals >"$TMP/probe.globals"
"$BIN/pap-conformance" globals >"$TMP/conformance.globals"
"$BIN/pikko-shell" globals >"$TMP/shell.globals"
"${HELPER[@]}" globals >"$TMP/helper.globals"
grep -qx wl_compositor "$TMP/apps.globals" || fail "the apps socket lists no wl_compositor, so it is not working"

# consumer_global_absent_on_apps_socket
grep -qx plutos_agent_consumer_v1 "$TMP/conformance.globals" || fail "the trusted socket has no plutos_agent_consumer_v1 for pap-conformance"
if grep -qx plutos_agent_consumer_v1 "$TMP/apps.globals"; then fail "the apps socket lists plutos_agent_consumer_v1"; fi
if grep -qx plutos_agent_admin_v1 "$TMP/apps.globals"; then fail "the apps socket lists plutos_agent_admin_v1"; fi
(WAYLAND_DISPLAY="$APPS" refused plutos_agent_consumer_v1 "$BIN/pap-conformance" pap-consumer)
echo "ok: consumer_global_absent_on_apps_socket"

# provider_global_present_on_apps_socket
grep -qx plutos_agent_provider_v1 "$TMP/apps.globals" || fail "the apps socket has no plutos_agent_provider_v1"
grep -qx plutos_agent_provider_v1 "$TMP/probe.globals" || fail "the trusted socket has no plutos_agent_provider_v1"
echo "ok: provider_global_present_on_apps_socket"

# only_pikko_shell_binds_admin
grep -qx plutos_agent_admin_v1 "$TMP/shell.globals" || fail "pikko-shell is not offered plutos_agent_admin_v1"
for f in probe conformance helper; do
  if grep -qx plutos_agent_admin_v1 "$TMP/$f.globals"; then fail "$f is offered plutos_agent_admin_v1"; fi
done
refused plutos_agent_admin_v1 "$PROBE" pap-admin
refused plutos_agent_admin_v1 "$BIN/pap-conformance" pap-admin
refused plutos_agent_admin_v1 "${HELPER[@]}" pap-admin
(WAYLAND_DISPLAY="$APPS" refused plutos_agent_admin_v1 "$BIN/pikko-shell" pap-admin)
start_admin hooks
echo "ok: only_pikko_shell_binds_admin"

# only_agentds_helper_binds_consumer
grep -qx plutos_agent_consumer_v1 "$TMP/helper.globals" || fail "agentd's pikko-input-helper is not offered plutos_agent_consumer_v1"
for f in probe shell; do
  if grep -qx plutos_agent_consumer_v1 "$TMP/$f.globals"; then fail "$f is offered plutos_agent_consumer_v1"; fi
done
binds "${HELPER[@]}" pap-consumer
refused plutos_agent_consumer_v1 "$PROBE" pap-consumer
refused plutos_agent_consumer_v1 "$BIN/pikko-input-helper" pap-consumer
refused plutos_agent_consumer_v1 bash -c '"$0" pap-consumer; exit $?' "$BIN/pikko-input-helper"
refused plutos_agent_consumer_v1 "$BIN/agentd" -c '"$0" pap-consumer; exit $?' "$PROBE"
refused plutos_agent_consumer_v1 "$BIN/pikko-shell" pap-consumer
echo "ok: only_agentds_helper_binds_consumer"

# pap_conformance_binds_consumer_only_with_test_hooks: the C rule with the
# hooks flag on (this build) and off (the shipped build's call).
bind_rule() { hook "pap bind $1 $2 $3" | jq -c .; }
rig_assert_eq "$(bind_rule consumer pap-conformance bash)" '{"hooks_on":true,"hooks_off":false}' "pap-conformance: only with test hooks"
rig_assert_eq "$(bind_rule consumer pikko-input-helper agentd)" '{"hooks_on":true,"hooks_off":true}' "agentd's helper: always"
rig_assert_eq "$(bind_rule consumer pikko-input-helper bash)" '{"hooks_on":false,"hooks_off":false}' "a helper not started by agentd: never"
rig_assert_eq "$(bind_rule consumer pikko-input-helper2 agentd)" '{"hooks_on":false,"hooks_off":false}' "the name must match exactly"
rig_assert_eq "$(bind_rule consumer pikko-shell agentd)" '{"hooks_on":false,"hooks_off":false}' "the shell is not a consumer"
rig_assert_eq "$(bind_rule admin pikko-shell bash)" '{"hooks_on":true,"hooks_off":true}' "the shell: always the admin"
rig_assert_eq "$(bind_rule admin pap-conformance bash)" '{"hooks_on":false,"hooks_off":false}' "pap-conformance is never the admin"
rig_assert_eq "$(bind_rule admin pikko-input-helper agentd)" '{"hooks_on":false,"hooks_off":false}' "the helper is never the admin"
binds "$BIN/pap-conformance" pap-consumer
echo "ok: pap_conformance_binds_consumer_only_with_test_hooks (test-hook half)"

# scope_vectors_agree_in_rust_and_c: each vector's cgroup text through the
# compositor's own reader (the one it uses on /proc/<pid>/cgroup).
n="$(jq '.vectors | length' "$VECTORS")"
[ "$n" -ge 40 ] || fail "only $n vectors in $VECTORS"
for ((i = 0; i < n; i++)); do
  jq -j ".vectors[$i].cgroup" "$VECTORS" >"$TMP/vector"
  want="$(jq -c ".vectors[$i].id" "$VECTORS")"
  got="$(hook "pap scope $TMP/vector" | jq -c .id)"
  [ "$got" = "$want" ] || fail "vector $i ($(jq -r ".vectors[$i].why" "$VECTORS")): C gives $got, the file says $want"
done
echo "ok: scope_vectors_agree_in_rust_and_c ($n vectors)"

# app_without_see_never_reaches_consumer
start_consumer hooks "$BIN/pap-conformance"
start_provider hooks
ADDED='select(.scene_added.app_id == "'"$ID"'") | .scene_added'
sleep 1
rig_assert_eq "$(count "$CONS" 'select(.scene_added)')" 0 "an app with no entry in the rights table reaches no consumer"
grant "$APP" 31
sleep 1
rig_assert_eq "$(count "$CONS" 'select(.scene_added)')" 0 "rights for the xdg app_id the app set itself give it nothing"
grant "$ID" 2
sleep 1
rig_assert_eq "$(count "$CONS" 'select(.scene_added)')" 0 "see_text without see reaches no consumer"
grant "$ID" 1
echo "ok: app_without_see_never_reaches_consumer"

# ring_reaches_consumer_with_window_id
rig_wait '[ "$(count "$CONS" "$ADDED")" -ge 1 ]' 15 || fail "the consumer got no scene_added for $ID once it had see"
rig_wait '[ -n "$(window_id hooks)" ]' 15 || fail "pikko_toplevel_info_v1 never listed $APP"
added() { jq -r "$ADDED | .$1" "$CONS" | tail -n 1; }
rig_assert_eq "$(count "$CONS" 'select(.scene_added)')" 1 "one scene_added for the window"
rig_assert_eq "$(added app_id)" "$ID" "scene_added carries the app's identity, not its xdg app_id"
rig_assert_eq "$(added window_id)" "$(window_id hooks)" "scene_added carries the window's id"
rig_assert_eq "$(added rights)" 1 "the rights the admin set"
rig_assert_eq "$(added size)" "$RING_BYTES" "scene_added carries the ring's size"
rig_assert_eq "$(added ring)" ok "the consumer opens the ring with pap-schema's own checks"
rig_assert_eq "$(added frame)" "hello from $APP" "the ring holds the provider's frame"
HANDLE="$(added handle)"
echo "ok: ring_reaches_consumer_with_window_id"

# observed_toggles_without_identity: on with A's features
sleep 0.5
rig_assert_eq "$(count "$PROV" 'select(.observed)')" 0 "no observed before a subscription"
cmd 7 "$CONS" "features text_delta,wait_for" 'select(.done == "features")'
cmd 7 "$CONS" subscribe 'select(.done == "subscribe")'
wait_n "$PROV" 'select(.observed)' 1 "the provider was never told it is observed"
rig_assert_eq "$(observed 1)" '{"on":1,"features":"text_delta,wait_for"}' "observed on: the consumer's features and nothing else"
rig_assert_eq "$(jq -c 'select(.observed) | .observed | keys' "$PROV" | head -n 1)" '["features","on"]' "observed has no other argument"

# A second consumer joins: the union of features, sent again; and leaves.
start_consumer_b hooks
wait_n "$CONS2" "$ADDED" 1 "consumer B got no scene_added on bind"
HANDLE_B="$(jq -r "$ADDED | .handle" "$CONS2" | tail -n 1)"
cmd 9 "$CONS2" "features canvas,text_delta" 'select(.done == "features")'
cmd 9 "$CONS2" subscribe 'select(.done == "subscribe")'
wait_n "$PROV" 'select(.observed)' 2 "no observed when the features grew"
rig_assert_eq "$(observed 2)" '{"on":1,"features":"text_delta,wait_for,canvas"}' "observed carries the union of the features"
cmd 9 "$CONS2" unsubscribe 'select(.done == "unsubscribe")'
wait_n "$PROV" 'select(.observed)' 3 "no observed when the features shrank"
rig_assert_eq "$(observed 3)" '{"on":1,"features":"text_delta,wait_for"}' "the union shrinks when B leaves"
echo "ok: observed turns on and follows the union of features"

# commit_is_latched_on_surface_commit (A subscribed, B not)
COMMITTED='select(.scene_committed) | .scene_committed'
cmd 8 "$PROV" "seq 5" 'select(.seq_sent == 5)'
sleep 1
rig_assert_eq "$(count "$CONS" "$COMMITTED")" 0 "commit 5 without a surface commit sends nothing"
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
wait_n "$CONS" "$COMMITTED" 1 "no scene_committed after the surface commit"
rig_assert_eq "$(jq -c "$COMMITTED" "$CONS" | sed -n 1p)" "{\"handle\":$HANDLE,\"seq\":5}" "the surface commit latches seq 5"
# commit(6), surface commit, commit(7) in one flush: 6 goes with that frame,
# 7 waits for the next surface commit.
cmd 8 "$PROV" "seq-commit-seq 6 7" 'select(.seq_commit_seq)'
wait_n "$CONS" "$COMMITTED" 2 "no scene_committed for 6"
sleep 1
rig_assert_eq "$(jq -c "$COMMITTED | .seq" "$CONS" | tr '\n' ' ')" "5 6 " "6 is latched with its frame and 7 is not"
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
wait_n "$CONS" "$COMMITTED" 3 "no scene_committed for 7"
rig_assert_eq "$(jq -c "$COMMITTED | .seq" "$CONS" | sed -n 3p)" 7 "7 goes with the next surface commit"
# Both halves of the seq: 2^32 + 7.
cmd 8 "$PROV" "seq 4294967303" 'select(.seq_sent == 4294967303)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
wait_n "$CONS" "$COMMITTED" 4 "no scene_committed for 2^32 + 7"
rig_assert_eq "$(jq -c "$COMMITTED | .seq" "$CONS" | sed -n 4p)" 4294967303 "seq_hi and seq_lo join"
# A surface commit with no new seq latches nothing.
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
sleep 1
rig_assert_eq "$(count "$CONS" "$COMMITTED")" 4 "a surface commit without a commit request sends nothing"
rig_assert_eq "$(count "$CONS2" "$COMMITTED")" 0 "an unsubscribed consumer gets no scene_committed"
echo "ok: commit_is_latched_on_surface_commit"

# observed off, and nothing more for an unsubscribed consumer
cmd 7 "$CONS" unsubscribe 'select(.done == "unsubscribe")'
wait_n "$PROV" 'select(.observed)' 4 "the provider was never told it is no longer observed"
rig_assert_eq "$(observed 4)" '{"on":0,"features":""}' "observed off carries nothing"
cmd 8 "$PROV" "seq 9" 'select(.seq_sent == 9)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
sleep 1
rig_assert_eq "$(count "$CONS" "$COMMITTED")" 4 "nobody subscribed: no scene_committed"
echo "ok: observed_toggles_without_identity"

# A late subscriber gets the last latched seq at once.
cmd 9 "$CONS2" subscribe 'select(.done == "subscribe")'
wait_n "$CONS2" "$COMMITTED" 1 "a late subscriber got no replay"
rig_assert_eq "$(jq -c "$COMMITTED" "$CONS2" | sed -n 1p)" "{\"handle\":$HANDLE_B,\"seq\":9}" "subscribe replays the last latched seq"
wait_n "$PROV" 'select(.observed)' 5 "no observed for B alone"
rig_assert_eq "$(observed 5)" '{"on":1,"features":"canvas,text_delta"}' "B alone: its features"

# scene_removed_on_unmap: both consumers, and the provider is no longer observed
cmd 8 "$PROV" unmap 'select(.unmapped)'
wait_n "$CONS" 'select(.scene_removed)' 1 "no scene_removed after the unmap"
wait_n "$CONS2" 'select(.scene_removed)' 1 "B got no scene_removed after the unmap"
rig_assert_eq "$(jq -c 'select(.scene_removed) | .scene_removed.handle' "$CONS" | head -n 1)" "$HANDLE" "scene_removed names the scene"
wait_n "$PROV" 'select(.observed)' 6 "no observed off on unmap"
rig_assert_eq "$(observed 6)" '{"on":0,"features":""}' "an unmapped window is not observed"
echo "ok: scene_removed_on_unmap"

# A remap is a new scene for the consumers, with no old seq.
cmd 8 "$PROV" remap 'select(.mapped)'
wait_n "$CONS" "$ADDED" 2 "no scene_added after the remap"
wait_n "$CONS2" "$ADDED" 2 "B got no scene_added after the remap"
cmd 9 "$CONS2" subscribe 'select(.done == "subscribe")'
sleep 1
rig_assert_eq "$(count "$CONS2" "$COMMITTED")" 1 "after a remap, subscribe replays nothing"
echo "ok: a remap starts afresh"

# invoke_without_act_is_refused: see only, then see + act.
INVOKED='select(.invoke) | .invoke'
REFUSED='select(.invoke_refused) | .invoke_refused'
cmd 7 "$CONS" "invoke 0a0b0c" 'select(.done == "invoke")'
wait_n "$CONS" "$REFUSED" 1 "an invoke without act was not refused"
rig_assert_eq "$(jq -c "$REFUSED | .reason" "$CONS" | tail -n 1)" 0 "the refusal says no_act"
sleep 0.5
rig_assert_eq "$(count "$PROV" "$INVOKED")" 0 "an invoke without act never reaches the app"
grant "$ID" 5
wait_n "$CONS" 'select(.scene_rights)' 1 "A was not told the rights changed"
wait_n "$CONS2" 'select(.scene_rights)' 1 "B was not told the rights changed"
rig_assert_eq "$(jq -c 'select(.scene_rights) | .scene_rights.rights' "$CONS" | tail -n 1)" 5 "scene_rights carries see and act"
cmd 7 "$CONS" "invoke 0a0b0c" 'select(.done == "invoke")'
wait_n "$PROV" "$INVOKED" 1 "an invoke with act did not reach the app"
rig_assert_eq "$(jq -c "$INVOKED" "$PROV" | tail -n 1)" '{"bytes":3,"hex":"0a0b0c"}' "the app gets the consumer's bytes as they were"
sleep 0.5
rig_assert_eq "$(count "$CONS" "$REFUSED")" 1 "an invoke that went through is not refused"
echo "ok: invoke_without_act_is_refused"

# invoke_payload_is_capped_at_4000_bytes: 4000 bytes go through; 4001 is the
# consumer's payload_too_large error (a one-off consumer: it is cut off).
cmd 7 "$CONS" "invoke-bytes 4000" 'select(.done == "invoke-bytes")'
wait_n "$PROV" "$INVOKED" 2 "a 4000-byte invoke did not reach the app"
rig_assert_eq "$(jq -c "$INVOKED | .bytes" "$PROV" | tail -n 1)" 4000 "4000 bytes reach the app whole"
echo "invoke-bytes 4001" | timeout 10 "$BIN/pap-conformance" pap-consumer >"$TMP/big.out" 2>"$TMP/big.err" || true
rig_assert_eq "$(grep protocol_error "$TMP/big.out" || true)" "protocol_error code=0 interface=plutos_agent_consumer_v1" "a 4001-byte invoke is payload_too_large"
sleep 0.5
rig_assert_eq "$(count "$PROV" "$INVOKED")" 2 "the 4001-byte invoke never reaches the app"
echo "ok: invoke_payload_is_capped_at_4000_bytes"

# invokes_are_rate_limited_per_scene: 70 at once in a new second, 64 go
# through and 6 are refused (rate_limited); a second later one goes again.
sleep 1.2
cmd 7 "$CONS" "invoke-n 70 01" 'select(.done == "invoke-n")'
wait_n "$PROV" "$INVOKED" 66 "64 of 70 invokes did not reach the app"
wait_n "$CONS" "$REFUSED" 7 "the invokes over 64 were not refused"
sleep 0.5
rig_assert_eq "$(count "$PROV" "$INVOKED")" 66 "no more than 64 invokes a second reach the app"
rig_assert_eq "$(jq -c "$REFUSED | .reason" "$CONS" | tail -n 6 | sort -u)" 2 "the refusals over 64 say rate_limited"
rig_assert_eq "$(count "$CONS" "$REFUSED")" 7 "exactly 6 were refused"
sleep 1.2
cmd 7 "$CONS" "invoke 02" 'select(.done == "invoke")'
wait_n "$PROV" "$INVOKED" 67 "an invoke a second later did not reach the app"
echo "ok: invokes_are_rate_limited_per_scene"

# the_lock_stops_invoke_and_commits: B is subscribed and A is not. While a
# session lock is on, an invoke is refused (locked), commits are latched
# but sent to nobody, and a new subscription replays nothing; the rings
# stay. On unlock the subscribers get the latest seq at once, and commits
# and invokes flow again.
mkfifo "$TMP/gate-lock.in"
exec 4<>"$TMP/gate-lock.in"
(as_app app-org.pikkoos.PapGate-3.scope "$PROBE" pap-lock) <"$TMP/gate-lock.in" >"$TMP/gate-lock.out" 2>"$TMP/gate-lock.err" &
RIG_PIDS+=("$!")
wait_n "$TMP/gate-lock.out" 'select(.locked)' 1 "the session did not lock: $(cat "$TMP/gate-lock.out" "$TMP/gate-lock.err")"
B_COMMITS="$(count "$CONS2" "$COMMITTED")"
A_COMMITS="$(count "$CONS" "$COMMITTED")"
cmd 7 "$CONS" "invoke 03" 'select(.done == "invoke")'
wait_n "$CONS" "$REFUSED" 8 "an invoke while locked was not refused"
rig_assert_eq "$(jq -c "$REFUSED | .reason" "$CONS" | tail -n 1)" 3 "the refusal says locked"
cmd 8 "$PROV" "seq 20" 'select(.seq_sent == 20)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
cmd 8 "$PROV" "seq 21" 'select(.seq_sent == 21)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
cmd 7 "$CONS" subscribe 'select(.done == "subscribe")'
sleep 1
rig_assert_eq "$(count "$CONS2" "$COMMITTED")" "$B_COMMITS" "no scene_committed while locked"
rig_assert_eq "$(count "$CONS" "$COMMITTED")" "$A_COMMITS" "a subscription while locked replays nothing"
rig_assert_eq "$(count "$PROV" "$INVOKED")" 67 "no invoke reaches an app while locked"
rig_assert_eq "$(count "$CONS" 'select(.scene_removed)')" 1 "the scene stays with its consumers while locked"
cmd 4 "$TMP/gate-lock.out" unlock 'select(.unlocked)'
exec 4>&-
wait_n "$CONS2" "$COMMITTED" "$((B_COMMITS + 1))" "B got no scene_committed on unlock"
wait_n "$CONS" "$COMMITTED" "$((A_COMMITS + 1))" "A got no scene_committed on unlock"
rig_assert_eq "$(jq -c "$COMMITTED | .seq" "$CONS2" | tail -n 1)" 21 "unlock sends the latest seq latched while locked"
rig_assert_eq "$(jq -c "$COMMITTED | .seq" "$CONS" | tail -n 1)" 21 "to the subscription made while locked too"
cmd 8 "$PROV" "seq 22" 'select(.seq_sent == 22)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
wait_n "$CONS2" "$COMMITTED" "$((B_COMMITS + 2))" "commits did not resume after the unlock"
rig_assert_eq "$(jq -c "$COMMITTED | .seq" "$CONS2" | tail -n 1)" 22 "the next commit goes out as usual"
cmd 7 "$CONS" "invoke 04" 'select(.done == "invoke")'
wait_n "$PROV" "$INVOKED" 68 "an invoke after the unlock did not reach the app"
cmd 7 "$CONS" unsubscribe 'select(.done == "unsubscribe")'
echo "ok: the_lock_stops_invoke_and_commits"

# never_readable_app_cannot_be_granted: every right with the flag is none.
grant "$ID" 31 1
wait_n "$CONS" 'select(.scene_removed)' 2 "a never-readable app's scene was not removed from A"
wait_n "$CONS2" 'select(.scene_removed)' 2 "a never-readable app's scene was not removed from B"
timeout 3 "$BIN/pap-conformance" pap-consumer </dev/null >"$TMP/late.out" 2>/dev/null || true
grep -q '"bound":true' "$TMP/late.out" || fail "a late consumer did not bind"
rig_assert_eq "$(count "$TMP/late.out" 'select(.scene_added)')" 0 "a consumer that binds now gets no never-readable scene"
sleep 0.5
rig_assert_eq "$(count "$CONS" "$ADDED")" 2 "see with never_readable stays off"
grant "$ID" 1
wait_n "$CONS" "$ADDED" 3 "the scene did not come back once the flag went"
rig_assert_eq "$(jq -r "$ADDED | .rights" "$CONS" | tail -n 1)" 1 "back with see only"
echo "ok: never_readable_app_cannot_be_granted"

# flatpak_and_snap_scopes_give_their_ids
grant org.pikkoos.PapFlat 1
grant papsnap 1
(as_app app-flatpak-org.pikkoos.PapFlat-77.scope env WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider org.example.NotMyName good) \
  </dev/null >"$TMP/flat-provider.out" 2>"$TMP/flat-provider.err" &
RIG_PIDS+=("$!")
(as_app "snap.papsnap.papsnap-$SNAP_UUID.scope" env WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider io.snapcraft.NotMyName good) \
  </dev/null >"$TMP/snap-provider.out" 2>"$TMP/snap-provider.err" &
RIG_PIDS+=("$!")
wait_n "$CONS" 'select(.scene_added.app_id == "org.pikkoos.PapFlat")' 1 "the Flatpak app's scene did not carry its Flatpak id"
wait_n "$CONS" 'select(.scene_added.app_id == "papsnap")' 1 "the Snap's scene did not carry its snap name"
rig_assert_eq "$(count "$CONS" 'select((.scene_added.app_id // "") | test("NotMyName"))')" 0 "no app's own xdg app_id reached the consumer"
echo "ok: flatpak_and_snap_scopes_give_their_ids"

# dock_launched_app_gets_its_id: the dock starts an app in
# app-pikko-<desktop id>@<8 hex>.service (pikko-shell-core's app_unit_name).
grant org.pikkoos.PapDockApp 1
(as_app app-pikko-org.pikkoos.PapDockApp@1a2b3c4d.service env WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider org.example.NotMyName good) \
  </dev/null >"$TMP/dockapp-provider.out" 2>"$TMP/dockapp-provider.err" &
RIG_PIDS+=("$!")
wait_n "$CONS" 'select(.scene_added.app_id == "org.pikkoos.PapDockApp")' 1 "the dock-launched app's scene did not carry its desktop id"
rig_assert_eq "$(count "$CONS" 'select((.scene_added.app_id // "") | test("NotMyName"))')" 0 "no app's own xdg app_id reached the consumer"
echo "ok: dock_launched_app_gets_its_id"

# set_ring_needs_a_toplevel
out="$TMP/no-role.out"
WAYLAND_DISPLAY="$APPS" timeout 20 "$PROBE" pap-provider org.pikkoos.PapNoRole no-role \
  </dev/null >"$out" 2>"$TMP/no-role.err" || fail "the no-role provider failed: $(cat "$TMP/no-role.err")"
rig_assert_eq "$(cat "$out")" "protocol_error code=2 interface=plutos_agent_scene_v1" "set_ring on a surface that is no window is not_a_toplevel"
echo "ok: set_ring_needs_a_toplevel"

# rings_per_client_are_capped: one client holds 32 (2 fds each in the
# compositor); a 33rd is the too_many_scenes error; the fds come back.
fds() { find "/proc/$RIG_LABWC_PID/fd" -mindepth 1 -maxdepth 1 | wc -l; }
BASE="$(fds)"
WAYLAND_DISPLAY="$APPS" "$PROBE" pap-flood 32 hold >"$TMP/flood32.out" 2>"$TMP/flood32.err" &
FLOOD=$!
RIG_PIDS+=("$FLOOD")
wait_n "$TMP/flood32.out" 'select(.rings == 32)' 1 "a client could not hold 32 rings"
HELD="$(fds)"
[ "$((HELD - BASE))" -ge 64 ] && [ "$((HELD - BASE))" -le 72 ] \
  || fail "32 rings should cost the compositor 64 fds (and one socket), not $((HELD - BASE))"
out="$TMP/flood33.out"
WAYLAND_DISPLAY="$APPS" timeout 60 "$PROBE" pap-flood 33 </dev/null >"$out" 2>"$TMP/flood33.err" \
  || fail "the flood failed: $(cat "$TMP/flood33.err")"
rig_assert_eq "$(sed -n 1p "$out")" "protocol_error code=3 interface=plutos_agent_scene_v1" "the 33rd ring is too_many_scenes"
rig_assert_eq "$(sed -n 2p "$out")" '{"accepted":32}' "32 rings were accepted first"
kill "$FLOOD"
rig_wait '[ "$(fds)" -le "$((BASE + 2))" ]' 15 || fail "the compositor kept fds after the floods: $BASE before, $(fds) after"
kill -0 "$RIG_LABWC_PID" 2>/dev/null || fail "labwc died"
echo "ok: rings_per_client_are_capped ($BASE fds, $HELD while 32 rings were held, $(fds) after)"

# unsealed_ring_is_a_protocol_error, and every other ring that breaks the
# rules of core/pap-schema/src/ring.rs (hugetlb is left out: the rig has no
# huge pages).
for kind in unsealed growable shrinkable write-sealed size-lie odd-size pipe-wake semaphore-wake; do
  out="$TMP/bad-$kind.out"
  WAYLAND_DISPLAY="$APPS" timeout 20 "$PROBE" pap-provider "org.pikkoos.PapBad.$kind" "$kind" \
    </dev/null >"$out" 2>"$TMP/bad-$kind.err" || fail "the $kind provider failed: $(cat "$TMP/bad-$kind.err")"
  rig_assert_eq "$(cat "$out")" "protocol_error code=0 interface=plutos_agent_scene_v1" "a $kind ring is the bad_ring error"
done
kill -0 "$RIG_LABWC_PID" 2>/dev/null || fail "labwc died"
echo "ok: unsealed_ring_is_a_protocol_error"

# long_xdg_app_id_is_not_sent: an app_id of 4069 bytes (as long as
# set_app_id carries) is the app's own word and never reaches consumers;
# scene_added carries the identity, and both consumers stay connected.
LONG="org.pikkoos.$(printf 'L%.0s' $(seq 242))"$'\xc3\xa9'"$(printf 'M%.0s' $(seq 3813))"
grant org.pikkoos.PapLong 1
mkfifo "$TMP/long-provider.in"
exec 6<>"$TMP/long-provider.in"
(as_app app-org.pikkoos.PapLong-8.scope env WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider "$LONG" good) \
  <"$TMP/long-provider.in" >"$TMP/long-provider.out" 2>"$TMP/long-provider.err" &
RIG_PIDS+=("$!")
wait_n "$CONS" 'select(.scene_added.app_id == "org.pikkoos.PapLong")' 1 "the consumer got no scene_added for the long app_id's window"
wait_n "$CONS2" 'select(.scene_added.app_id == "org.pikkoos.PapLong")' 1 "consumer B got no scene_added for the long app_id's window"
rig_assert_eq "$(count "$CONS" 'select((.scene_added.app_id // "") | startswith("org.pikkoos.LLL"))')" 0 "the xdg app_id is not sent"
cmd 7 "$CONS" "features text_delta" 'select(.done == "features")'
cmd 9 "$CONS2" "features canvas" 'select(.done == "features")'
exec 6>&-
echo "ok: long_xdg_app_id_is_not_sent"

# lock_surface_has_no_scene: these surfaces' apps have every right, so only
# the surface keeps them out. A prompt-namespace layer surface and a session
# lock surface each make a scene and set a good ring: no error, and no
# consumer hears of them. A layer surface of another namespace is still the
# not_a_toplevel error.
grant org.pikkoos.PapPrompt 31
grant org.pikkoos.PapDock 31
grant org.pikkoos.PapLock 31
(as_app app-org.pikkoos.PapPrompt-5.scope "$PROBE" pap-layer pikko-prompt) \
  </dev/null >"$TMP/prompt.out" 2>"$TMP/prompt.err" &
RIG_PIDS+=("$!")
wait_n "$TMP/prompt.out" 'select(.mapped)' 1 "the pikko-prompt layer surface did not map"
out="$TMP/dock.out"
(as_app app-org.pikkoos.PapDock-6.scope timeout 20 "$PROBE" pap-layer pikko-dock) </dev/null >"$out" 2>"$TMP/dock.err" \
  || fail "the dock layer probe failed: $(cat "$TMP/dock.err")"
rig_assert_eq "$(head -n 1 "$out")" "protocol_error code=2 interface=plutos_agent_scene_v1" "a ring on an ordinary layer surface is not_a_toplevel"
mkfifo "$TMP/lock.in"
exec 4<>"$TMP/lock.in"
(as_app app-org.pikkoos.PapLock-7.scope "$PROBE" pap-lock) <"$TMP/lock.in" >"$TMP/lock.out" 2>"$TMP/lock.err" &
RIG_PIDS+=("$!")
wait_n "$TMP/lock.out" 'select(.locked)' 1 "the session did not lock: $(cat "$TMP/lock.out" "$TMP/lock.err")"
sleep 1
grep -q protocol_error "$TMP/prompt.out" "$TMP/lock.out" && fail "a never-readable surface's scene was an error"
for id in org.pikkoos.PapPrompt org.pikkoos.PapLock; do
  rig_assert_eq "$(count "$CONS" "select(.scene_added.app_id == \"$id\")")" 0 "no consumer hears of $id's surface"
done
cmd 4 "$TMP/lock.out" unlock 'select(.unlocked)'
exec 4>&-
echo "ok: lock_surface_has_no_scene"

# never_readable_scene_cannot_be_asked_for_twice: the inert scene still
# marks its surface, whether it was inert from get_scene (made after the
# role) or went inert at set_ring (made before it).
for mode in again early-again; do
  out="$TMP/prompt-$mode.out"
  (as_app app-org.pikkoos.PapPrompt-9.scope timeout 20 "$PROBE" pap-layer pikko-prompt "$mode") \
    </dev/null >"$out" 2>"$TMP/prompt-$mode.err" || true
  rig_assert_eq "$(head -n 1 "$out")" '{"mapped":true}' "the $mode prompt layer surface mapped"
  rig_assert_eq "$(sed -n 2p "$out")" "protocol_error code=0 interface=plutos_agent_provider_v1" "a second get_scene on a never-readable surface ($mode) is scene_exists"
done
kill -0 "$RIG_LABWC_PID" 2>/dev/null || fail "labwc died"
echo "ok: never_readable_scene_cannot_be_asked_for_twice"

# ---- session 2: the shipped build (the .deb's labwc)
DEB="$(find os/pikko-labwc/out -maxdepth 1 -name 'pikko-labwc_*.deb' | head -n 1)"
[ -n "$DEB" ] || fail "no os/pikko-labwc/out/pikko-labwc_*.deb (build-run.sh --test-hooks writes it too)"
dpkg-deb -x "$DEB" "$TMP/release"
rig_assert_eq "$(grep -c -a PIKKO_LABWC_TEST_CGROUP_DIR "$TMP/release/usr/bin/labwc" || true)" 0 "the shipped labwc never reads cgroups from a test folder"
exec 5>&- 7>&- 8>&- 9>&-
rig_down
export RIG_LABWC="$TMP/release/usr/bin/labwc"
start_session rel
"$BIN/pap-conformance" globals >"$TMP/rel-conformance.globals"
"${HELPER[@]}" globals >"$TMP/rel-helper.globals"
grep -qx plutos_agent_consumer_v1 "$TMP/rel-helper.globals" || fail "the shipped build offers agentd's helper no plutos_agent_consumer_v1"
if grep -qx plutos_agent_consumer_v1 "$TMP/rel-conformance.globals"; then fail "the shipped build offers pap-conformance the consumer"; fi
refused plutos_agent_consumer_v1 "$BIN/pap-conformance" pap-consumer
echo "ok: pap_conformance_binds_consumer_only_with_test_hooks (the shipped build refuses it)"

start_consumer rel "${HELPER[@]}"
start_admin rel
start_provider rel
rig_wait '[ -n "$(window_id rel)" ]' 15 || fail "the shipped build never listed $APP"
# The xdg app_id, and the identity the test-hook build would read from the
# test folder: the shipped build reads the real cgroup, where the rig's
# provider is in no app scope.
grant "$APP" 31
grant "$ID" 31
cmd 7 "$CONS" subscribe 'select(.done == "subscribe")'
sleep 1.5
rig_assert_eq "$(count "$CONS" 'select(.scene_added)')" 0 "an app in no app scope gets no rights, whatever its app_id"
rig_assert_eq "$(count "$PROV" 'select(.observed)')" 0 "nobody observes it"
echo "ok: release_build_passes_no_ring_without_identity"

echo "pap_protocol OK"
