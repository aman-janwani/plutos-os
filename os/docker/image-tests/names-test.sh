#!/usr/bin/env bash
# Checks that run.sh refuses a test name it doesn't have before building anything.
# Needs only bash, no Docker:
#   bash os/docker/image-tests/names-test.sh
# Not a t_*.sh file, so run.sh never runs it as an image test.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fails=0
fail() { echo "FAIL: $*"; fails=$((fails + 1)); }

# Run run.sh outside the build role, so a name that passes the check stops at the role
# check (exit 1) and nothing is ever built.
run() { env -u OS_ROLE bash "$HERE/run.sh" "$@" 2>&1; }

for bad in t_nope t_sizes t_size.sh ../lib lib "" "t_packages t_identity"; do
  out="$(run "$bad")"
  rc=$?
  [ "$rc" = 2 ] || fail "'$bad': exit $rc, expected 2"
  case "$out" in *"t_packages"*"t_size"*) ;; *) fail "'$bad': the valid names are not listed: $out" ;; esac
  case "$out" in *"build role"*) fail "'$bad': got past the name check: $out" ;; esac
done

# One bad name among good ones is still refused.
out="$(run t_packages t_nope t_size)"
rc=$?
[ "$rc" = 2 ] || fail "good + bad: exit $rc, expected 2"
case "$out" in *t_nope*) ;; *) fail "good + bad: the unknown name is not named: $out" ;; esac

# Good names, and no names (the default list), go on to the next check as before.
for good in "t_size" "t_packages t_identity t_size t_trim t_live_medium" ""; do
  # shellcheck disable=SC2086 # split the list into names on purpose
  out="$(if [ -z "$good" ]; then run; else run $good; fi)"
  rc=$?
  [ "$rc" = 1 ] || fail "'$good': exit $rc, expected 1 (the build-role check)"
  case "$out" in *"build role"*) ;; *) fail "'$good': did not reach the build-role check: $out" ;; esac
done

if [ "$fails" = 0 ]; then echo "IMAGE TEST NAMES OK"; else echo "IMAGE TEST NAMES RED: $fails failed"; exit 1; fi
