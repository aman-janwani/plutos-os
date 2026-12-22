#!/usr/bin/env bash
# Runs a command inside the pikko-rig image (headless labwc, GTK 4, WebKitGTK 6).
#   desktop/docker/rig-run.sh <cmd…>
# The image is built once and rebuilt only when rig.Dockerfile changes. The
# repository is mounted at /src; Linux build output lives in named volumes so
# it never mixes with a macOS target/ directory.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
# RIG_IMAGE and RIG_VOLUME_PREFIX let parallel work use its own image and
# build volumes (e.g. RIG_IMAGE=pikko-rig-sp3 RIG_VOLUME_PREFIX=pikko-rig-sp3);
# the volumes are also keyed by this checkout's path (below).
IMAGE="${RIG_IMAGE:-pikko-rig}"
VOLP="${RIG_VOLUME_PREFIX:-pikko-rig}"
DOCKERFILE="$HERE/rig.Dockerfile"

if [ "$#" -eq 0 ]; then
  echo "usage: desktop/docker/rig-run.sh <cmd…>" >&2
  exit 2
fi

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}
hash_of() { sha256 "$1" | cut -d' ' -f1; }

# The cargo target volumes are this checkout's own: their names carry a
# short hash of the repository's path, so another worktree (a branch made
# from this one) never shares, or reuses, this one's build output. The
# cargo registry (downloaded crates, keyed by version and checksum) is
# shared by every checkout with the same prefix.
# A removed worktree leaves its two target volumes behind; to prune them:
#   h="$(printf '%s' /path/of/that/worktree | shasum -a 256 | cut -c1-10)"
#   docker volume rm "<prefix>-$h-desktop-target" "<prefix>-$h-core-target"
# (`docker volume ls --filter name=<prefix>-` lists them all.)
ROOT_HASH="$(printf '%s' "$REPO" | sha256 | cut -c1-10)"
TARGETS="$VOLP-$ROOT_HASH"
# RIG_CACHE_DIR (CI): the target folders and the cargo registry are folders
# under it on the host instead of named volumes, so actions/cache can keep
# them between runs.
if [ -n "${RIG_CACHE_DIR:-}" ]; then
  mkdir -p "$RIG_CACHE_DIR/desktop-target" "$RIG_CACHE_DIR/core-target" "$RIG_CACHE_DIR/cargo-registry"
  DESKTOP_TARGET="$RIG_CACHE_DIR/desktop-target"
  CORE_TARGET="$RIG_CACHE_DIR/core-target"
  REGISTRY="$RIG_CACHE_DIR/cargo-registry"
else
  DESKTOP_TARGET="$TARGETS-desktop-target"
  CORE_TARGET="$TARGETS-core-target"
  REGISTRY="$VOLP-cargo-registry"
fi

WANT="$(hash_of "$DOCKERFILE")"
HAVE="$(docker image inspect --format '{{ index .Config.Labels "org.pikkoos.rig.dockerfile" }}' "$IMAGE" 2>/dev/null || true)"
if [ "$WANT" != "$HAVE" ]; then
  echo "rig-run: building $IMAGE" >&2
  # Empty build context: the image copies nothing in.
  # Another runner on this computer may build the same tag at the same
  # time; then this build fails with "already exists". That is fine when
  # the image it made carries the wanted hash.
  if ! docker build --label "org.pikkoos.rig.dockerfile=$WANT" -t "$IMAGE" - <"$DOCKERFILE" >&2; then
    HAVE="$(docker image inspect --format '{{ index .Config.Labels "org.pikkoos.rig.dockerfile" }}' "$IMAGE" 2>/dev/null || true)"
    [ "$WANT" = "$HAVE" ] || exit 1
    echo "rig-run: $IMAGE was built by another run meanwhile" >&2
  fi
fi

TTY=()
if [ -t 0 ] && [ -t 1 ]; then
  TTY=(-it)
fi

ENVS=()
if [ -n "${RIG_OUT:-}" ]; then
  ENVS=(-e "RIG_OUT=$RIG_OUT")
fi
if [ -n "${RIG_LABWC:-}" ]; then
  ENVS+=(-e "RIG_LABWC=$RIG_LABWC")
fi
if [ -n "${RIG_TRUSTED:-}" ]; then
  ENVS+=(-e "RIG_TRUSTED=$RIG_TRUSTED")
fi

# For this repository's code, locally or on throwaway CI runners: the container's seccomp and /proc masks are lifted.
# Commands run as the unprivileged `ubuntu` user, like a desktop session.
# WebKit's bubblewrap sandbox stays on: an unprivileged user may create the
# namespaces it needs once Docker's seccomp filter (seccomp=unconfined) and its
# masked /proc paths (systempaths=unconfined, so bwrap can mount a fresh /proc
# and use --disable-userns) are lifted. No capabilities are added.
# The named volumes are handed to that user before dropping root.
# On GitHub's hosted runners only (throwaway VMs: ci.yml runs the rig on push
# and pull_request, remote-test.yml on dispatch), Docker's default AppArmor
# profile blocks the mounts WebKit's own bubblewrap sandbox needs. Lift it
# there; WebKit's sandbox stays on. Local runs and self-hosted runners are
# unchanged.
CONFINE=()
if [ "${GITHUB_ACTIONS:-}" = "true" ] && [ "${RUNNER_ENVIRONMENT:-}" = "github-hosted" ]; then
  CONFINE=(--security-opt apparmor=unconfined)
fi
# The test box (tools/full-test.sh, with its owner's yes, 2026-12-10): Ubuntu
# 24.04 denies user namespaces to unconfined programs, so WebKit's bubblewrap
# can't start in the container. PIKKO_RIG_APPARMOR=pikko-rig runs the container
# under that profile (tools/box/pikko-rig.apparmor, loaded by
# tools/box-apparmor.sh): unconfined plus user namespaces, for this container
# only. WebKit's sandbox stays on.
if [ -n "${PIKKO_RIG_APPARMOR:-}" ]; then
  CONFINE=(--security-opt "apparmor=$PIKKO_RIG_APPARMOR")
fi
# PIKKO_DOCKER_MEMORY (e.g. 16g): the most memory the container may use, swap
# included (the test box keeps the rest of its memory for its owner).
MEM=()
[ -n "${PIKKO_DOCKER_MEMORY:-}" ] && MEM=(--memory "$PIKKO_DOCKER_MEMORY" --memory-swap "$PIKKO_DOCKER_MEMORY")
# RIG_NETWORK=none: the container gets no network at all, only its own
# loopback (the offline test, t_pap_offline.sh). Nothing can be downloaded
# then, so build first in a container with the network.
NET=()
[ -n "${RIG_NETWORK:-}" ] && NET=(--network "$RIG_NETWORK")
exec docker run --rm ${MEM[@]+"${MEM[@]}"} ${NET[@]+"${NET[@]}"} ${TTY[@]+"${TTY[@]}"} ${ENVS[@]+"${ENVS[@]}"} ${CONFINE[@]+"${CONFINE[@]}"} \
  --security-opt seccomp=unconfined \
  --security-opt systempaths=unconfined \
  --security-opt no-new-privileges \
  --shm-size=512m \
  -v "$REPO:/src" \
  -v "$DESKTOP_TARGET":/src/desktop/target \
  -v "$CORE_TARGET":/src/core/target \
  -v "$REGISTRY":/usr/local/cargo/registry \
  -w /src \
  "$IMAGE" bash -c '
    for d in /src/desktop/target /src/core/target /usr/local/cargo/registry; do
      [ "$(stat -c %U "$d")" = ubuntu ] || chown -R ubuntu:ubuntu "$d"
    done
    export HOME=/home/ubuntu USER=ubuntu LOGNAME=ubuntu
    exec setpriv --reuid=ubuntu --regid=ubuntu --init-groups -- "$@"
  ' rig-run "$@"
