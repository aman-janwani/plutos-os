#!/usr/bin/env bash
# Builds pikko-labwc in Docker:
#   os/pikko-labwc/build-run.sh [--test-hooks]
# Writes out/pikko-labwc_0.9.3-1pikko1_<arch>.deb and, with --test-hooks, the
# extracted tree out/test/usr/bin/labwc (meson -Dpikko_test_hooks=true).
# With --stock only out/stock/usr/bin/labwc: no Pikko labwc patches (see build.sh).
# PIKKO_LABWC_IMAGE names the build image (default pikko-labwc-build).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
IMAGE="${PIKKO_LABWC_IMAGE:-pikko-labwc-build}"

if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "$1" != "--test-hooks" ] && [ "$1" != "--stock" ]; }; then
  echo "usage: os/pikko-labwc/build-run.sh [--test-hooks | --stock]" >&2
  exit 2
fi

if command -v sha256sum >/dev/null 2>&1; then
  WANT="$(sha256sum "$HERE/build.Dockerfile" | cut -d' ' -f1)"
else
  WANT="$(shasum -a 256 "$HERE/build.Dockerfile" | cut -d' ' -f1)"
fi
HAVE="$(docker image inspect --format '{{ index .Config.Labels "org.pikkoos.labwc.dockerfile" }}' "$IMAGE" 2>/dev/null || true)"
if [ "$WANT" != "$HAVE" ]; then
  echo "build-run: building $IMAGE" >&2
  # Another runner on this computer may build the same tag at the same
  # time; then this build fails with "already exists". That is fine when
  # the image it made carries the wanted hash.
  if ! docker build --label "org.pikkoos.labwc.dockerfile=$WANT" -t "$IMAGE" - <"$HERE/build.Dockerfile" >&2; then
    HAVE="$(docker image inspect --format '{{ index .Config.Labels "org.pikkoos.labwc.dockerfile" }}' "$IMAGE" 2>/dev/null || true)"
    [ "$WANT" = "$HAVE" ] || exit 1
    echo "build-run: $IMAGE was built by another run meanwhile" >&2
  fi
fi

# PIKKO_DOCKER_MEMORY (e.g. 9g): the most memory the container may use, swap
# included (a shared test computer keeps the rest for others).
MEM=()
[ -n "${PIKKO_DOCKER_MEMORY:-}" ] && MEM=(--memory "$PIKKO_DOCKER_MEMORY" --memory-swap "$PIKKO_DOCKER_MEMORY")
docker run --rm ${MEM[@]+"${MEM[@]}"} -v "$HERE:/pkg" -w /pkg "$IMAGE" bash build.sh "$@"
if [ "${1:-}" = "--stock" ]; then ls -1 "$HERE/out/stock/usr/bin/labwc"; else ls -1 "$HERE/out"/*.deb; fi
