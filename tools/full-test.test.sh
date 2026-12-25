#!/usr/bin/env bash
# Tests tools/full-test.sh without Docker. Run: bash tools/full-test.test.sh
# It copies full-test.sh into an empty folder, with stand-ins for the scripts
# and the docker command it calls; each stand-in writes the command it was
# given to a log, so a test can check what a stage would have run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAIL: $*"; exit 1; }

tree="$work/repo"
log="$work/calls.log"
mkdir -p "$tree/tools" "$tree/bin" "$tree/desktop/docker" "$tree/desktop/ui" "$tree/os/docker" "$tree/os/pikko-labwc"
cp "$here/full-test.sh" "$tree/tools/full-test.sh"
stub() { # path: a stand-in that logs its name and arguments, then succeeds
  # shellcheck disable=SC2016 # the $ signs belong to the stand-in, not to this script
  printf '#!/bin/sh\nprintf "%%s" "$(basename "$0")" >>"%s"\nfor a in "$@"; do printf " %%s" "$a" >>"%s"; done\necho >>"%s"\n' \
    "$log" "$log" "$log" >"$1"
  chmod +x "$1"
}
stub "$tree/desktop/docker/rig-run.sh"
stub "$tree/desktop/docker/ui-run.sh"
stub "$tree/os/docker/os-run.sh"
stub "$tree/os/pikko-labwc/build-run.sh"
stub "$tree/bin/docker"
git -C "$tree" init -q
git -C "$tree" -c user.email=t@example.com -c user.name=t commit -q --allow-empty -m init

run() { # args...: runs the copied full-test.sh with the stand-in docker first on PATH
  : >"$log"
  PATH="$tree/bin:$PATH" bash "$tree/tools/full-test.sh" "$@"
}
stages() { # the ALL=(...) list of a full-test.sh
  sed -n '/^ALL=(/,/)/p' "$1" | tr -d '()' | sed 's/^ALL=//' | tr -s ' \n' '\n' | sed '/^$/d'
}

# --help prints every stage and exits 0, without touching the checkout.
out=$(run --help) || fail "--help exited $?"
for s in $(stages "$tree/tools/full-test.sh"); do
  printf '%s\n' "$out" | grep -qw -- "$s" || fail "--help does not name stage '$s'"
done
[ ! -e "$tree/test-artifacts" ] || fail "--help made test-artifacts/"
out=$(run -h) || fail "-h exited $?"
out=$(cd "$tree/tools" && PATH="$tree/bin:$PATH" bash ./full-test.sh --help) || fail "--help from tools/ exited $?"
printf '%s\n' "$out" | grep -q 'STAGE names' || fail "--help from tools/ printed no usage: $out"

# An unknown stage exits 2 and lists the stages.
set +e
out=$(run nosuchstage 2>&1); rc=$?
set -e
[ "$rc" = 2 ] || fail "unknown stage exited $rc, not 2"
printf '%s\n' "$out" | grep -qw firefox || fail "unknown stage does not list the stages: $out"
[ ! -e "$tree/test-artifacts" ] || fail "an unknown stage made test-artifacts/"

# Every stage in ALL has its st_ function.
for s in $(stages "$here/full-test.sh"); do
  grep -q "^st_$s() {" "$here/full-test.sh" || fail "stage '$s' has no st_$s function"
done

# The header comment lists the same stages as ALL, in the same order.
header=$(sed -n '/STAGE names/,/^set /p' "$here/full-test.sh" | sed -n 's/^#   //p' | tr -s ' ' '\n' | sed '/^$/d')
[ "$header" = "$(stages "$here/full-test.sh")" ] || fail "the header's stages differ from ALL: $(echo "$header" | tr '\n' ' ')"

echo "FULL TEST TEST OK"
