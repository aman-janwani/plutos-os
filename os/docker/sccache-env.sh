# Sourced by the RUN steps of release-package.Dockerfile. Turns on sccache (the
# GitHub Actions cache backend) when the three BuildKit secrets are present AND the
# cache answers; otherwise leaves everything alone, so the build is a plain full
# build. Never prints a credential. Not for use outside that Dockerfile.
sccache_secret() { [ -s "/run/secrets/$1" ] && cat "/run/secrets/$1"; }
sccache_env_stop() { # print the hit/miss numbers (no secrets in them), stop the server
  if [ -n "${RUSTC_WRAPPER:-}" ]; then
    sccache --show-stats 2>&1 | grep -E 'Compile requests|Cache hits|Cache misses|Cache errors|Cache write errors|Cache location' || true
    sccache --stop-server >/dev/null 2>&1 || true
  fi
}
if [ -s /run/secrets/actions_cache_url ] || [ -s /run/secrets/actions_results_url ]; then
  ACTIONS_CACHE_URL="$(sccache_secret actions_cache_url || true)"
  ACTIONS_RESULTS_URL="$(sccache_secret actions_results_url || true)"
  ACTIONS_RUNTIME_TOKEN="$(sccache_secret actions_runtime_token || true)"
  export ACTIONS_CACHE_URL ACTIONS_RESULTS_URL ACTIONS_RUNTIME_TOKEN
  export SCCACHE_GHA_ENABLED=true SCCACHE_IGNORE_SERVER_IO_ERROR=1 SCCACHE_ERROR_LOG=/dev/null
  # One namespace per toolchain, architecture and base image, so a different
  # compiler or target never reads another's entries. (Per file, sccache's key
  # already covers the source, the flags and every dependency's exact version.)
  export SCCACHE_GHA_VERSION="rust$(rustc --version | cut -d' ' -f2)-$(uname -m)-ubuntu2604-${PIKKO_CACHE_EPOCH:-1}"
  if sccache --start-server >/dev/null 2>&1 && sccache --show-stats >/dev/null 2>&1; then
    export RUSTC_WRAPPER=sccache
    echo "sccache: on (namespace $SCCACHE_GHA_VERSION)"
  else
    echo "sccache: cache unreachable, building without it"
    unset RUSTC_WRAPPER SCCACHE_GHA_ENABLED ACTIONS_CACHE_URL ACTIONS_RESULTS_URL ACTIONS_RUNTIME_TOKEN
  fi
else
  echo "sccache: off (no cache credentials), full build"
fi
