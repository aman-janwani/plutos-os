# Sourced by the RUN steps of release-package.Dockerfile. Turns on sccache (the
# GitHub Actions cache backend) when the three BuildKit secrets are present AND the
# cache answers; otherwise leaves everything alone, so the build is a plain full
# build. Never prints a credential. Not for use outside that Dockerfile.
SCCACHE=/opt/sccache/sccache
sccache_secret() { [ -s "/run/secrets/$1" ] && cat "/run/secrets/$1"; }
sccache_env_stop() { # print the hit/miss numbers (no secrets in them), stop the server
  if [ -n "${RUSTC_WRAPPER:-}" ]; then
    "$SCCACHE" --show-stats 2>&1 | grep -E 'Compile requests|Cache hits|Cache misses|Cache errors|Cache write errors|Cache location' || true
    "$SCCACHE" --stop-server >/dev/null 2>&1 || true
  fi
}
if [ -s /run/secrets/actions_cache_url ] || [ -s /run/secrets/actions_results_url ]; then
  for v in actions_cache_url actions_results_url actions_runtime_token; do
    val="$(sccache_secret $v || true)"
    [ -n "$val" ] && export "$(echo $v | tr a-z A-Z)=$val"
  done
  unset val v
  # The newer cache service (v2) is reached through ACTIONS_RESULTS_URL.
  [ -n "${ACTIONS_RESULTS_URL:-}" ] && export ACTIONS_CACHE_SERVICE_V2=on
  echo "sccache: credentials present: cache_url=$([ -n "${ACTIONS_CACHE_URL:-}" ] && echo y || echo n) results_url=$([ -n "${ACTIONS_RESULTS_URL:-}" ] && echo y || echo n) token=$([ -n "${ACTIONS_RUNTIME_TOKEN:-}" ] && echo y || echo n)"
  export SCCACHE_GHA_ENABLED=true SCCACHE_IGNORE_SERVER_IO_ERROR=1 SCCACHE_ERROR_LOG=/dev/null
  # One namespace per toolchain, architecture and base image, so a different
  # compiler or target never reads another's entries. (Per file, sccache's key
  # already covers the source, the flags and every dependency's exact version.)
  export SCCACHE_GHA_VERSION="rust$(rustc --version | cut -d' ' -f2)-$(uname -m)-ubuntu2604-${PIKKO_CACHE_EPOCH:-1}"
  if "$SCCACHE" --start-server >/dev/null 2>&1 && "$SCCACHE" --show-stats >/dev/null 2>&1; then
    export RUSTC_WRAPPER="$SCCACHE"
    echo "sccache: on (namespace $SCCACHE_GHA_VERSION)"
  else
    echo "sccache: cache unreachable, building without it"
    unset RUSTC_WRAPPER SCCACHE_GHA_ENABLED SCCACHE_GHA_VERSION ACTIONS_CACHE_URL ACTIONS_RESULTS_URL ACTIONS_RUNTIME_TOKEN ACTIONS_CACHE_SERVICE_V2
  fi
else
  echo "sccache: off (no cache credentials), full build"
fi
