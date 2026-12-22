#!/usr/bin/env bash
# Runs one command of a ci.yml unit job, from the repository root.
#   tools/ci-run.sh <cmd…>       e.g. tools/ci-run.sh cargo test --manifest-path core/Cargo.toml
# On GitHub's runners (and anywhere but our own): runs it here; the job's
# earlier steps installed the toolchain and the packages it needs.
# On our runners (RUNNER_ENVIRONMENT=self-hosted, the Hetzner computer): runs
# it in the rig image (desktop/docker/rig-run.sh), which has the toolchain and
# those packages, so nothing is installed on the computer and nothing needs
# sudo. The image, the cargo target folders and the registry are this
# runner's own (tools/box-ci-cache.sh env, which the job wrote to $GITHUB_ENV
# first), and cargo builds 6 crates at a time: three runners share the
# computer's 16 cores.
# In the container the command's parent is PID 1. A process orphaned by a test
# (pikko-agent's timeout test kills a group and checks the grandchild is gone)
# is handed to PID 1, which must reap it, or it stays a zombie that still
# answers kill -0. Without that bash, PID 1 would be cargo, which reaps no one.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "$#" -eq 0 ]; then
  echo "usage: tools/ci-run.sh <cmd…>" >&2
  exit 2
fi
if [ "${RUNNER_ENVIRONMENT:-}" = self-hosted ]; then
  : "${RIG_VOLUME_PREFIX:?run tools/box-ci-cache.sh env >> \$GITHUB_ENV first}"
  # shellcheck disable=SC2016 # expanded by the container's bash
  exec desktop/docker/rig-run.sh bash -c '"$@" & wait "$!"' ci-run \
    env CARGO_BUILD_JOBS="${PIKKO_CARGO_JOBS:-6}" "$@"
fi
exec "$@"
