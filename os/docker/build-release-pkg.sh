#!/usr/bin/env bash
# docker build of os/docker/release-package.Dockerfile with the Rust build cache
# switched on when the runner offers one (docs/ci-build-cache.md). From the repo root:
#   os/docker/build-release-pkg.sh -t pikko-pkg --build-arg PIKKO_VERSION=0.4.0
# Arguments are passed to docker build. The cache comes from two optional variables
# set by .github/actions/build-cache: PIKKO_CACHE_SECRETS (a folder of three secret
# files) and PIKKO_CARGO_SEED (a folder of downloaded crates). Without them this is
# a plain docker build. The credentials go in as BuildKit secrets only.
set -euo pipefail
args=()
if [ -n "${PIKKO_CACHE_SECRETS:-}" ] && [ -s "$PIKKO_CACHE_SECRETS/actions_runtime_token" ]; then
  for id in actions_cache_url actions_results_url actions_runtime_token; do
    [ -f "$PIKKO_CACHE_SECRETS/$id" ] && args+=(--secret "id=$id,src=$PIKKO_CACHE_SECRETS/$id")
  done
fi
if [ -n "${PIKKO_CARGO_SEED:-}" ] && [ -d "$PIKKO_CARGO_SEED" ]; then
  args+=(--build-context "cargoseed=$PIKKO_CARGO_SEED")
fi
export DOCKER_BUILDKIT=1
exec docker build -f os/docker/release-package.Dockerfile ${args[@]+"${args[@]}"} "$@" .
