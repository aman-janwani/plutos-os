#!/usr/bin/env bash
# plutos_agent_v1 (Task 20): an app (the probe's pap-provider, on an apps'
# socket) hands pikko-labwc a sealed memfd ring for its window; a consumer
# (the probe's pap-consumer, on the trusted socket) gets it.
#   consumer_global_absent_on_apps_socket
#   provider_global_present_on_apps_socket
#   ring_reaches_consumer_with_window_id
#   observed_toggles_without_identity (with the union of two consumers'
#     features, sent again when it changes)
#   commit_is_latched_on_surface_commit (also commit(A), surface commit,
#     commit(B) in one flush: A goes with that frame, B waits)
#   scene_removed_on_unmap, and a remap starts afresh (no old seq replayed)
#   set_ring_needs_a_toplevel
#   rings_per_client_are_capped (32; the 33rd is too_many_scenes, and the
#     compositor's fd count comes back down)
#   unsealed_ring_is_a_protocol_error (and every other broken ring, a
#     semaphore-mode wake eventfd included)
#   long_app_id_is_bounded: an app_id of about 4 KiB reaches consumers cut
#     to 255 bytes on a UTF-8 boundary, and they stay connected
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
trap 'rc=$?; [ "$rc" -eq 0 ] || { for f in "$TMP"/*.out "$TMP"/*.err "${RIG_OUT:-/nonexistent}/labwc.log"; do [ -f "$f" ] || continue; echo "--- $f" >&2; tail -n 40 "$f" >&2; done; }; exec 6>&- 7>&- 8>&- 9>&-; rig_down; rm -rf "$TMP"' EXIT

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

# A second consumer, B, its commands on fd 9.
start_consumer_b() { # TAG
  CONS2="$TMP/$1-consumer-b.out"
  mkfifo "$TMP/$1-consumer-b.in"
  exec 9<>"$TMP/$1-consumer-b.in"
  "$PROBE" pap-consumer <"$TMP/$1-consumer-b.in" >"$CONS2" 2>"$TMP/$1-consumer-b.err" &
  RIG_PIDS+=("$!")
  rig_wait 'grep -q "\"bound\":true" "$CONS2"' 15 || fail "consumer B did not bind"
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
rig_assert_eq "$(count "$CONS" 'select((.scene_added.app_id // "") | startswith("org.pikkoos.PapBad"))')" 0 "no broken ring reached the consumer"
echo "ok: unsealed_ring_is_a_protocol_error"

# long_app_id_is_bounded: 4069 bytes is as long as set_app_id carries (a
# 4084-byte request); scene_added with it whole would be 4100 bytes, over
# libwayland's 4096. Byte 255 is inside a two-byte 'é', so the cut is 254.
LONG_HEAD="org.pikkoos.$(printf 'L%.0s' $(seq 242))"
LONG="$LONG_HEAD"$'\xc3\xa9'"$(printf 'M%.0s' $(seq 3813))"
rig_assert_eq "${#LONG_HEAD}" 254 "the long app_id's head is 254 bytes"
mkfifo "$TMP/long-provider.in"
exec 6<>"$TMP/long-provider.in"
WAYLAND_DISPLAY="$APPS" "$PROBE" pap-provider "$LONG" good \
  <"$TMP/long-provider.in" >"$TMP/long-provider.out" 2>"$TMP/long-provider.err" &
RIG_PIDS+=("$!")
LONG_ADDED='select((.scene_added.app_id // "") | startswith("org.pikkoos.LLL")) | .scene_added.app_id'
wait_n "$CONS" "$LONG_ADDED" 1 "the consumer got no scene_added for the long app_id"
wait_n "$CONS2" "$LONG_ADDED" 1 "consumer B got no scene_added for the long app_id"
rig_assert_eq "$(jq -r "$LONG_ADDED" "$CONS" | tail -n 1)" "$LONG_HEAD" "the app_id is cut to 254 bytes, before the split 'é'"
cmd 7 "$CONS" "features text_delta" 'select(.done == "features")'
cmd 9 "$CONS2" "features canvas" 'select(.done == "features")'
exec 6>&-
echo "ok: long_app_id_is_bounded"

# ---- session 2: the shipped build (the .deb's labwc) passes no ring
DEB="$(find os/pikko-labwc/out -maxdepth 1 -name 'pikko-labwc_*.deb' | head -n 1)"
[ -n "$DEB" ] || fail "no os/pikko-labwc/out/pikko-labwc_*.deb (build-run.sh --test-hooks writes it too)"
dpkg-deb -x "$DEB" "$TMP/release"
exec 7>&- 8>&- 9>&-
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
