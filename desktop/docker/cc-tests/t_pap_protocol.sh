#!/usr/bin/env bash
# plutos_agent_v1 (Task 20): an app (the probe's pap-provider, on an apps'
# socket) hands pikko-labwc a sealed memfd ring for its window; a consumer
# (the probe's pap-consumer, on the trusted socket) gets it.
#   consumer_global_absent_on_apps_socket
#   provider_global_present_on_apps_socket
#   ring_reaches_consumer_with_window_id
#   observed_toggles_without_identity
#   commit_is_latched_on_surface_commit
#   scene_removed_on_unmap
#   unsealed_ring_is_a_protocol_error (and every other broken ring)
#   release_build_passes_no_ring: until Task 21's rights, only the test-hooks
#     build counts every scene as `see`; the shipped build (the .deb's labwc)
#     hands no ring to anyone.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh

TMP="$(mktemp -d /tmp/cc-pap-protocol.XXXXXX)"
# shellcheck disable=SC2154
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 40 "$f" >&2; done; }; exec 7>&- 8>&-; rig_down; rm -rf "$TMP"' EXIT

: "${RIG_LABWC:?run through desktop/docker/cc-tests/run.sh}"
APP=org.pikkoos.PapProbe
RING_BYTES=262144 # pap_schema::DEFAULT_RING_BYTES, what the probe makes

cargo build --quiet --manifest-path core/Cargo.toml -p pikko-wl-protocols --example probe
PROBE="$PWD/core/target/debug/examples/probe"

fail() { echo "$*" >&2; exit 1; }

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

# The consumer on the trusted socket, its commands on fd 7.
start_consumer() { # TAG
  CONS="$TMP/$1-consumer.out"
  mkfifo "$TMP/$1-consumer.in"
  # Read-write, so neither this open nor the probe's blocks on the other.
  exec 7<>"$TMP/$1-consumer.in"
  # Not rig_spawn: a background job's stdin is /dev/null unless the job
  # itself redirects it.
  "$PROBE" pap-consumer <"$TMP/$1-consumer.in" >"$CONS" 2>"$TMP/$1-consumer.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"bound\":true" "$CONS"' 15 || fail "the consumer did not bind"
}

# The provider on the apps' socket, its commands on fd 8.
start_provider() { # TAG
  PROV="$TMP/$1-provider.out"
  mkfifo "$TMP/$1-provider.in"
  exec 8<>"$TMP/$1-provider.in"
  WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider "$APP" good \
    <"$TMP/$1-provider.in" >"$PROV" 2>"$TMP/$1-provider.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"mapped\":true" "$PROV"' 15 || fail "the provider's window did not map"
}

# Sends a command and waits for the probe's answer (a JSON line matching JQ).
cmd() { # FD FILE COMMAND JQ
  echo "$3" >&"$1"
  rig_wait "jq -e '$4' '$2'" 15 || fail "no answer to '$3'"
}

# The window id pikko_toplevel_info_v1 gives the app's window.
window_id() { # TAG
  jq -r --arg a "$APP" 'select(.app_id == $a) | .id' "$TMP/$1-toplevels.out" 2>/dev/null | tail -n 1
}

count() { # FILE JQ
  jq -c "$2" "$1" 2>/dev/null | grep -c . || true
}

# ---- session 1: the test-hooks build
start_session hooks

WAYLAND_DISPLAY="$APPS" "$PROBE" globals >"$TMP/apps.globals"
"$PROBE" globals >"$TMP/trusted.globals"
grep -qx wl_compositor "$TMP/apps.globals" || fail "the apps socket lists no wl_compositor, so it is not working"

# consumer_global_absent_on_apps_socket
grep -qx plutos_agent_consumer_v1 "$TMP/trusted.globals" || fail "the trusted socket has no plutos_agent_consumer_v1"
if grep -qx plutos_agent_consumer_v1 "$TMP/apps.globals"; then fail "the apps socket lists plutos_agent_consumer_v1"; fi
rc=0
WAYLAND_DISPLAY="$APPS" timeout 10 "$PROBE" pap-consumer </dev/null >"$TMP/apps-consumer.out" 2>"$TMP/apps-consumer.err" || rc=$?
rig_assert_eq "$rc" 1 "a consumer on the apps socket cannot bind"
grep -q "does not offer plutos_agent_consumer_v1" "$TMP/apps-consumer.err" || fail "the consumer on the apps socket failed for another reason"
echo "ok: consumer_global_absent_on_apps_socket"

# provider_global_present_on_apps_socket
grep -qx plutos_agent_provider_v1 "$TMP/apps.globals" || fail "the apps socket has no plutos_agent_provider_v1"
grep -qx plutos_agent_provider_v1 "$TMP/trusted.globals" || fail "the trusted socket has no plutos_agent_provider_v1"
echo "ok: provider_global_present_on_apps_socket"

# ring_reaches_consumer_with_window_id
start_consumer hooks
start_provider hooks
ADDED='select(.scene_added.app_id == "'"$APP"'") | .scene_added'
rig_wait '[ "$(count "$CONS" "$ADDED")" -ge 1 ]' 15 || fail "the consumer got no scene_added for $APP"
rig_wait '[ -n "$(window_id hooks)" ]' 15 || fail "pikko_toplevel_info_v1 never listed $APP"
added() { jq -r "$ADDED | .$1" "$CONS" | tail -n 1; }
rig_assert_eq "$(count "$CONS" "$ADDED")" 1 "one scene_added for the window"
rig_assert_eq "$(added window_id)" "$(window_id hooks)" "scene_added carries the window's id"
rig_assert_eq "$(added rights)" 1 "the test-hooks build counts the scene as see"
rig_assert_eq "$(added size)" "$RING_BYTES" "scene_added carries the ring's size"
rig_assert_eq "$(added ring)" ok "the consumer opens the ring with pap-schema's own checks"
rig_assert_eq "$(added frame)" "hello from $APP" "the ring holds the provider's frame"
HANDLE="$(added handle)"
echo "ok: ring_reaches_consumer_with_window_id"

# observed_toggles_without_identity
sleep 0.5
rig_assert_eq "$(count "$PROV" 'select(.observed)')" 0 "no observed before a subscription"
cmd 7 "$CONS" "features text_delta,wait_for" 'select(.done == "features")'
cmd 7 "$CONS" subscribe 'select(.done == "subscribe")'
rig_wait '[ "$(count "$PROV" "select(.observed)")" -ge 1 ]' 15 || fail "the provider was never told it is observed"
rig_assert_eq "$(jq -c 'select(.observed)' "$PROV" | head -n 1)" '{"observed":{"on":1,"features":"text_delta,wait_for"}}' \
  "observed on: the consumer's features and nothing else"
rig_assert_eq "$(jq -c 'select(.observed) | .observed | keys' "$PROV" | head -n 1)" '["features","on"]' "observed has no other argument"
echo "ok: observed turns on"

# commit_is_latched_on_surface_commit
cmd 8 "$PROV" "seq 5" 'select(.seq_sent == 5)'
sleep 1
rig_assert_eq "$(count "$CONS" 'select(.scene_committed)')" 0 "commit 5 without a surface commit sends nothing"
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
rig_wait '[ "$(count "$CONS" "select(.scene_committed)")" -ge 1 ]' 15 || fail "no scene_committed after the surface commit"
rig_assert_eq "$(jq -c 'select(.scene_committed) | .scene_committed' "$CONS" | head -n 1)" "{\"handle\":$HANDLE,\"seq\":5}" \
  "the surface commit latches seq 5"
# Both halves of the seq: 2^32 + 7.
cmd 8 "$PROV" "seq 4294967303" 'select(.seq_sent == 4294967303)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
rig_wait '[ "$(count "$CONS" "select(.scene_committed)")" -ge 2 ]' 15 || fail "no second scene_committed"
rig_assert_eq "$(jq -c 'select(.scene_committed) | .scene_committed.seq' "$CONS" | tail -n 1)" 4294967303 "seq_hi and seq_lo join"
# A surface commit with no new seq latches nothing.
echo surface-commit >&8
sleep 1
rig_assert_eq "$(count "$CONS" 'select(.scene_committed)')" 2 "a surface commit without a commit request sends nothing"
echo "ok: commit_is_latched_on_surface_commit"

# observed off, and nothing more for an unsubscribed consumer
cmd 7 "$CONS" unsubscribe 'select(.done == "unsubscribe")'
rig_wait '[ "$(count "$PROV" "select(.observed)")" -ge 2 ]' 15 || fail "the provider was never told it is no longer observed"
rig_assert_eq "$(jq -c 'select(.observed)' "$PROV" | tail -n 1)" '{"observed":{"on":0,"features":""}}' "observed off carries nothing"
cmd 8 "$PROV" "seq 9" 'select(.seq_sent == 9)'
cmd 8 "$PROV" surface-commit 'select(.surface_committed)'
sleep 1
rig_assert_eq "$(count "$CONS" 'select(.scene_committed)')" 2 "an unsubscribed consumer gets no scene_committed"
echo "ok: observed_toggles_without_identity"

# scene_removed_on_unmap
cmd 8 "$PROV" unmap 'select(.unmapped)'
rig_wait '[ "$(count "$CONS" "select(.scene_removed)")" -ge 1 ]' 15 || fail "no scene_removed after the unmap"
rig_assert_eq "$(jq -c 'select(.scene_removed) | .scene_removed.handle' "$CONS" | head -n 1)" "$HANDLE" "scene_removed names the scene"
echo "ok: scene_removed_on_unmap"

# unsealed_ring_is_a_protocol_error, and every other ring that breaks the
# rules of core/pap-schema/src/ring.rs (hugetlb is left out: the rig has no
# huge pages).
for kind in unsealed growable shrinkable write-sealed size-lie odd-size pipe-wake; do
  out="$TMP/bad-$kind.out"
  WAYLAND_DISPLAY="$APPS" timeout 20 "$PROBE" pap-provider "org.pikkoos.PapBad.$kind" "$kind" \
    </dev/null >"$out" 2>"$TMP/bad-$kind.err" || fail "the $kind provider failed: $(cat "$TMP/bad-$kind.err")"
  rig_assert_eq "$(cat "$out")" "protocol_error code=0 interface=plutos_agent_scene_v1" "a $kind ring is the bad_ring error"
done
kill -0 "$RIG_LABWC_PID" 2>/dev/null || fail "labwc died"
rig_assert_eq "$(count "$CONS" 'select((.scene_added.app_id // "") | startswith("org.pikkoos.PapBad"))')" 0 "no broken ring reached the consumer"
echo "ok: unsealed_ring_is_a_protocol_error"

# ---- session 2: the shipped build (the .deb's labwc) passes no ring
DEB="$(find os/pikko-labwc/out -maxdepth 1 -name 'pikko-labwc_*.deb' | head -n 1)"
[ -n "$DEB" ] || fail "no os/pikko-labwc/out/pikko-labwc_*.deb (build-run.sh --test-hooks writes it too)"
dpkg-deb -x "$DEB" "$TMP/release"
exec 7>&- 8>&-
rig_down
export RIG_LABWC="$TMP/release/usr/bin/labwc"
start_session rel
"$PROBE" globals >"$TMP/rel-trusted.globals"
grep -qx plutos_agent_consumer_v1 "$TMP/rel-trusted.globals" || fail "the shipped build has no plutos_agent_consumer_v1"
start_consumer rel
start_provider rel
rig_wait '[ -n "$(window_id rel)" ]' 15 || fail "the shipped build never listed $APP"
cmd 7 "$CONS" subscribe 'select(.done == "subscribe")'
sleep 1.5
rig_assert_eq "$(count "$CONS" 'select(.scene_added)')" 0 "the shipped build hands no ring over (no see right before Task 21)"
rig_assert_eq "$(count "$PROV" 'select(.observed)')" 0 "nobody observes in the shipped build"
echo "ok: release_build_passes_no_ring"

echo "pap_protocol OK"
