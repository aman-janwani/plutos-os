#!/usr/bin/env bash
# Runs a command in desktop/ui inside the pikko-ui image (Node, Playwright and
# the shell's fonts; Unbounded, which Ubuntu has no package for, is mounted from
# desktop/fonts/unbounded).
#   desktop/docker/ui-run.sh <cmd…>      e.g. npm ci, npm run build:test, npx eslint src
# The image is built once and rebuilt only when ui.Dockerfile changes. The
# repository is mounted at /src; node_modules lives in a named volume, so
# Linux binaries (esbuild's) never land in a macOS checkout. The build output,
# desktop/ui/dist, is written to the checkout: the rig has no npm and builds
# pikko-shell from it (PIKKO_UI_DIST).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
IMAGE="${UI_IMAGE:-pikko-ui}"
VOLP="${UI_VOLUME_PREFIX:-pikko-ui}"
DOCKERFILE="$HERE/ui.Dockerfile"

if [ "$#" -eq 0 ]; then
  echo "usage: desktop/docker/ui-run.sh <cmd…>" >&2
  exit 2
fi

hash_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

WANT="$(hash_of "$DOCKERFILE")"
HAVE="$(docker image inspect --format '{{ index .Config.Labels "org.pikkoos.ui.dockerfile" }}' "$IMAGE" 2>/dev/null || true)"
if [ "$WANT" != "$HAVE" ]; then
  echo "ui-run: building $IMAGE" >&2
  # Empty build context: the image copies nothing in.
  # Another runner on this computer may build the same tag at the same
  # time; then this build fails with "already exists". That is fine when
  # the image it made carries the wanted hash.
  if ! docker build --label "org.pikkoos.ui.dockerfile=$WANT" -t "$IMAGE" - <"$DOCKERFILE" >&2; then
    HAVE="$(docker image inspect --format '{{ index .Config.Labels "org.pikkoos.ui.dockerfile" }}' "$IMAGE" 2>/dev/null || true)"
    [ "$WANT" = "$HAVE" ] || exit 1
    echo "ui-run: $IMAGE was built by another run meanwhile" >&2
  fi
fi

# UI_CACHE_DIR (CI): npm's download cache is a folder under it on the host,
# so actions/cache can keep it between runs (node_modules stays a volume).
NPM_CACHE="$VOLP-npm-cache"
if [ -n "${UI_CACHE_DIR:-}" ]; then
  mkdir -p "$UI_CACHE_DIR/npm-cache"
  NPM_CACHE="$UI_CACHE_DIR/npm-cache"
fi
TTY=()
if [ -t 0 ] && [ -t 1 ]; then
  TTY=(-it)
fi

# Commands run as the image's unprivileged pwuser; the named volumes are
# handed to that user before dropping root.
# PIKKO_DOCKER_MEMORY (e.g. 16g): the most memory the container may use, swap
# included (the test box keeps the rest of its memory for its owner).
MEM=()
[ -n "${PIKKO_DOCKER_MEMORY:-}" ] && MEM=(--memory "$PIKKO_DOCKER_MEMORY" --memory-swap "$PIKKO_DOCKER_MEMORY")
exec docker run --rm ${MEM[@]+"${MEM[@]}"} ${TTY[@]+"${TTY[@]}"} \
  --security-opt no-new-privileges \
  -v "$REPO:/src" \
  -v "$REPO/desktop/fonts/unbounded:/usr/share/fonts/truetype/unbounded:ro" \
  -v "$VOLP-node-modules":/src/desktop/ui/node_modules \
  -v "$NPM_CACHE":/home/pwuser/.npm \
  -w /src/desktop/ui \
  "$IMAGE" bash -c '
    for d in /src/desktop/ui/node_modules /home/pwuser/.npm; do
      [ "$(stat -c %U "$d")" = pwuser ] || chown -R pwuser:pwuser "$d"
    done
    export HOME=/home/pwuser USER=pwuser LOGNAME=pwuser
    exec setpriv --reuid=pwuser --regid=pwuser --init-groups -- "$@"
  ' ui-run "$@"
