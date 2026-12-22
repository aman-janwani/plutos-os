#!/usr/bin/env bash
# Debug aid (not for main): runs session tests over and over on the test-hook
# pikko-labwc, as the cc-tests do (RIG_TRUSTED=1), and counts compositor crashes.
#   os/pikko-labwc/debug/mirror-loop.sh ROUNDS [--gdb] [--no-build] TESTS...
# --gdb: builds labwc with debug info (debugoptimized) and runs it under gdb in a
# rig image with gdb added, so a crash prints its stack into labwc.log.
set -uo pipefail
cd "$(dirname "$0")/../../.."
rounds="$1"; shift
suite=session-tests; trusted=1; stock=0; gdb=0; build=1; par=1; hogs=0; labwc_override=""
while [ $# -gt 0 ]; do
  case "$1" in
    --gdb) gdb=1; shift ;;
    --no-build) build=0; shift ;;
    --parallel) par="$2"; shift 2 ;;   # loops at once, each its own rig
    --hogs) hogs="$2"; shift 2 ;;      # busy-looping processes beside them
    --labwc) labwc_override="$2"; shift 2 ;;
    --cc) suite=cc-tests; shift ;;
    --untrusted) trusted=""; shift ;;     # the stock layout (desktop-session)
    --default-labwc) labwc_override=none; shift ;;  # no RIG_LABWC: what rig_up picks itself
    --stock-build) stock=1; shift ;;      # also os/pikko-labwc/build-run.sh --stock          # cc-tests/run.sh, not session-tests
    *) break ;;
  esac
done
if [ "${RUNNER_ENVIRONMENT:-}" = self-hosted ] && [ -x tools/box-ci-cache.sh ]; then
  while IFS= read -r l; do export "${l?}"; done < <(tools/box-ci-cache.sh env)
fi
set -e
if [ "$build" = 1 ]; then
  if [ "$gdb" = 1 ]; then
    PIKKO_LABWC_BUILDTYPE=debugoptimized os/pikko-labwc/build-run.sh --test-hooks
  else
    os/pikko-labwc/build-run.sh --test-hooks
  fi
  [ "$stock" = 1 ] && os/pikko-labwc/build-run.sh --stock
  chmod -R a+rwX desktop/ui
  mkdir -p test-artifacts && chmod 777 test-artifacts
  desktop/docker/ui-run.sh npm ci >/dev/null
  desktop/docker/ui-run.sh npm run build:test >/dev/null
fi
desktop/docker/rig-run.sh true
# Built once here: the loops below only start it.
desktop/docker/rig-run.sh env PIKKO_UI_DIST=/src/desktop/ui/dist \
  cargo build -q --manifest-path desktop/Cargo.toml -p pikko-shell --features test-hooks
labwc=/src/os/pikko-labwc/out/test/usr/bin/labwc
created_image=""
if [ "$gdb" = 1 ]; then
  base="${RIG_IMAGE:-pikko-rig}"
  dbg="pikko-rig-gdb-$$:latest"
  printf 'FROM %s\nUSER root\nRUN apt-get update && apt-get install -y --no-install-recommends gdb libc6-dbg && rm -rf /var/lib/apt/lists/*\n' "$base" |
    docker build -q -t "$dbg" - >/dev/null
  created_image="$dbg"
  export RIG_IMAGE="$dbg"
  cat > test-artifacts/labwc-gdb.sh <<'W'
#!/bin/bash
exec gdb -q -batch -iex "set pagination off" -iex "set debuginfod enabled off" \
  -iex "handle SIGPIPE nostop noprint pass" -iex "handle SIGTERM nostop noprint pass" \
  -iex "handle SIGINT nostop noprint pass" -iex "handle SIGUSR1 nostop noprint pass" \
  -ex run -ex "echo \n=== PIKKO-GDB BACKTRACE\n" -ex "bt full 40" -ex "echo \n=== PIKKO-GDB THREADS\n" \
  -ex "thread apply all bt 20" -ex "info registers" -ex "x/8i \$pc" -ex kill \
  --args /src/os/pikko-labwc/out/test/usr/bin/labwc "$@"
W
  chmod 755 test-artifacts/labwc-gdb.sh
  labwc=/src/test-artifacts/labwc-gdb.sh
fi
set +e
[ -n "$labwc_override" ] && labwc="$labwc_override"
one_loop() { # TAG
  local tag="$1" i res mark bad=0 crashes=0 out
  shift
  for i in $(seq 1 "$rounds"); do
    out="test-artifacts/rig$tag"
    rm -rf "$out"
    local envs=(RIG_OUT="/src/$out")
    [ "$labwc" != none ] && envs+=(RIG_LABWC="$labwc")
    [ -n "$trusted" ] && envs+=(RIG_TRUSTED=1)
    env -u RIG_LABWC -u RIG_TRUSTED "${envs[@]}" \
      desktop/docker/rig-run.sh desktop/docker/$suite/run.sh "$@" >"test-artifacts/round$tag.$i.log" 2>&1
    res="$(grep -a "^PASS\|^FAIL" "test-artifacts/round$tag.$i.log" | tr '\n' ' ')"
    mark=""
    if grep -aqs "Program received signal SIG\(SEGV\|ABRT\|BUS\|FPE\|ILL\)\|Assertion\|Segmentation fault" "$out/labwc.log" \
       || grep -aqs "Lost connection\|Broken pipe (os error 32)\|Error reading events from display" "test-artifacts/round$tag.$i.log"; then
      mark="CRASH"; crashes=$((crashes + 1))
    fi
    case "$res" in *FAIL*) bad=$((bad + 1)); mark="$mark FAIL" ;; esac
    echo "round $tag$i: $res $mark"
    if [ -n "$mark" ]; then
      grep -a -n -B5 -A160 "Program received signal SIG\(SEGV\|ABRT\|BUS\|FPE\|ILL\)\|Assertion" "$out/labwc.log" | head -320
      grep -a "FAIL\|ASSERT\|Lost connection" "test-artifacts/round$tag.$i.log" | head -20
      echo "--- labwc.log tail"; tail -30 "$out/labwc.log"
      mv "$out" "$out.$i"
    fi
  done
  echo "LOOP $tag rounds=$rounds failed=$bad crashes=$crashes"
}
hog_pids=()
for _ in $(seq 1 "$hogs"); do (while :; do :; done) & hog_pids+=($!); done
loop_pids=()
for k in $(seq 1 "$par"); do one_loop "$k" "$@" > "test-artifacts/loop$k.out" 2>&1 & loop_pids+=($!); done
wait "${loop_pids[@]}"
[ "${#hog_pids[@]}" -gt 0 ] && kill "${hog_pids[@]}" 2>/dev/null
cat test-artifacts/loop*.out
total=$(cat test-artifacts/loop*.out | grep -c "^round ")
bad=$(cat test-artifacts/loop*.out | grep "^round " | grep -c "FAIL")
crashes=$(cat test-artifacts/loop*.out | grep "^round " | grep -c "CRASH")
rounds="$total"
echo "SUMMARY rounds=$rounds failed=$bad crashes=$crashes gdb=$gdb parallel=$par hogs=$hogs tests=$*"
[ -n "$created_image" ] && docker rmi -f "$created_image" >/dev/null 2>&1
[ "${RUNNER_ENVIRONMENT:-}" = self-hosted ] && tools/box-ci-cache.sh stamp >/dev/null 2>&1 || true
true
