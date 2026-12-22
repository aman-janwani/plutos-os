#!/usr/bin/env bash
# Debug aid (not for main): runs session tests over and over on the test-hook
# pikko-labwc, as the cc-tests do (RIG_TRUSTED=1), and counts compositor crashes.
#   os/pikko-labwc/debug/mirror-loop.sh ROUNDS [--gdb] [--no-build] TESTS...
# --gdb: builds labwc with debug info (debugoptimized) and runs it under gdb in a
# rig image with gdb added, so a crash prints its stack into labwc.log.
set -uo pipefail
cd "$(dirname "$0")/../../.."
rounds="$1"; shift
gdb=0; build=1
while [ $# -gt 0 ]; do
  case "$1" in --gdb) gdb=1; shift ;; --no-build) build=0; shift ;; *) break ;; esac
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
  chmod -R a+rwX desktop/ui
  mkdir -p test-artifacts && chmod 777 test-artifacts
  desktop/docker/ui-run.sh npm ci >/dev/null
  desktop/docker/ui-run.sh npm run build:test >/dev/null
fi
desktop/docker/rig-run.sh true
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
bad=0; crashes=0
for i in $(seq 1 "$rounds"); do
  rm -rf test-artifacts/rig
  RIG_OUT=/src/test-artifacts/rig RIG_LABWC="$labwc" RIG_TRUSTED=1 \
    desktop/docker/rig-run.sh desktop/docker/session-tests/run.sh "$@" >"test-artifacts/round.$i.log" 2>&1
  res="$(grep -a "^PASS\|^FAIL" "test-artifacts/round.$i.log" | tr '\n' ' ')"
  mark=""
  if grep -aqs "Program received signal SIG\(SEGV\|ABRT\|BUS\|FPE\|ILL\)\|Assertion\|Segmentation fault" test-artifacts/rig/labwc.log \
     || grep -aqs "Lost connection\|Broken pipe (os error 32)\|Error reading events from display" "test-artifacts/round.$i.log"; then
    mark="CRASH"; crashes=$((crashes + 1))
  fi
  case "$res" in *FAIL*) bad=$((bad + 1)); mark="$mark FAIL" ;; esac
  echo "round $i: $res $mark"
  if [ -n "$mark" ]; then
    grep -a -n -B5 -A160 "Program received signal SIG\(SEGV\|ABRT\|BUS\|FPE\|ILL\)\|Assertion" test-artifacts/rig/labwc.log | head -320
    grep -a "FAIL\|assert\|Lost connection" "test-artifacts/round.$i.log" | head -20
    tail -30 test-artifacts/rig/labwc.log
    mv test-artifacts/rig "test-artifacts/rig.$i"
  fi
done
echo "SUMMARY rounds=$rounds failed=$bad crashes=$crashes gdb=$gdb tests=$*"
[ -n "$created_image" ] && docker rmi -f "$created_image" >/dev/null 2>&1
[ "${RUNNER_ENVIRONMENT:-}" = self-hosted ] && tools/box-ci-cache.sh stamp >/dev/null 2>&1 || true
true
