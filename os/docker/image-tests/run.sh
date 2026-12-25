#!/usr/bin/env bash
# Image tests (plan Task 17). Build role only, --privileged; it builds the floor ISO and
# inspects the rootfs and the ISO, it never boots anything:
#   os/docker/os-run.sh --privileged os/docker/image-tests/run.sh [t_packages t_identity t_size t_trim t_live_medium]
# A name with no t_<name>.sh beside this script is refused (exit 2, with the list) before
# anything is built.
# Floor build: stubs for the SP1-5 debs (at the release version), the real SP6 debs from
# build-debs.sh, the real archive set of packages.list + floor-extra.list.
# IMAGE_TRIM_UPTO (default 1) is the trim step build-iso.sh goes up to.
# IMAGE_TESTS_REUSE=1 keeps and reuses an earlier build (for reruns); otherwise the
# rootfs and the ISO are deleted at the end. os-run.sh passes no environment, so set
# these inside the container:
#   os/docker/os-run.sh --privileged env IMAGE_TESTS_REUSE=1 os/docker/image-tests/run.sh
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
TESTS=("$@")
[ "${#TESTS[@]}" -gt 0 ] || TESTS=(t_packages t_identity t_size t_trim t_live_medium)

# Check the names first: the build below takes a long time, and a typo should not wait for it.
# A name is valid when a t_<name>.sh is next to this script. Tested by names-test.sh.
VALID=()
for f in "$HERE"/t_*.sh; do
  f="${f##*/}"
  VALID+=("${f%.sh}")
done
for t in "${TESTS[@]}"; do
  ok=0
  for v in "${VALID[@]}"; do [ "$t" = "$v" ] && ok=1; done
  if [ "$ok" = 0 ]; then
    echo "There is no image test called '$t'. The image tests are:" >&2
    printf '  %s\n' "${VALID[@]}" >&2
    exit 2
  fi
done

[ "${OS_ROLE:-}" = build ] || { echo "FAIL: run through os/docker/os-run.sh --privileged (build role)" >&2; exit 1; }
OS="$(cd "$HERE/../.." && pwd)"

export IMG_VERSION="${PIKKO_VERSION:-0.0.0~dev}"
export IMG_WORK=/src/os/target/image-tests      # per-role docker volume, not the host mount
export IMG_DEBS="$IMG_WORK/sp6-debs"
export IMG_STUBS="$IMG_WORK/stubs"
export IMG_ROOT="$IMG_WORK/rootfs"
export IMG_OUT="${IMAGE_TESTS_OUT:-/work/image-tests}"
export IMG_SQUASH="$IMG_WORK/filesystem.squashfs"
TRIM="${IMAGE_TRIM_UPTO:-1}"

mkdir -p "$IMG_WORK" "$IMG_OUT"
log() { echo "[image-tests $(date +%H:%M:%S)] $*" >&2; }

# Rig quirks (dash /bin/sh, tar under amd64 emulation) are handled in one place.
bash "$OS/image/build-iso.sh" --prepare-rig || { echo "IMAGE TESTS RED: build-iso.sh is missing or failed (--prepare-rig)"; exit 1; }

if [ "${IMAGE_TESTS_REUSE:-0}" = 1 ] && [ -d "$IMG_ROOT/etc" ] && [ -s "$IMG_SQUASH" ] && [ -s "$IMG_OUT/SHA256SUMS" ]; then
  log "reusing the earlier floor build"
else
  rm -rf "$IMG_DEBS" "$IMG_STUBS" "$IMG_ROOT" "$IMG_SQUASH" "$IMG_WORK/clean-root"
  log "stubs for SP1-5 at $IMG_VERSION"
  STUB_VERSION="$IMG_VERSION" bash "$OS/docker/stubs/build-stubs.sh" "$IMG_STUBS" >&2 || { echo "IMAGE TESTS RED: stubs failed"; exit 1; }
  log "SP6 debs"
  PIKKO_VERSION="$IMG_VERSION" bash "$OS/packaging/build-debs.sh" --arch amd64 "$IMG_DEBS" >&2 || { echo "IMAGE TESTS RED: build-debs.sh failed"; exit 1; }
  log "floor ISO (trim steps 1..$TRIM)"
  T0="$(date +%s)"
  bash "$OS/image/build-iso.sh" --stub-pikko --out "$IMG_OUT" --version "$IMG_VERSION" --trim-upto "$TRIM" \
    --sp6-debs "$IMG_DEBS" --stub-debs "$IMG_STUBS" --keep-rootfs "$IMG_ROOT" --keep-squashfs "$IMG_SQUASH" >&2 ||
    { echo "IMAGE TESTS RED: build-iso.sh failed"; exit 1; }
  log "floor ISO built in $(($(date +%s) - T0)) s"
fi

rc=0
for t in "${TESTS[@]}"; do
  echo "== $t"
  bash "$HERE/$t.sh" || rc=1
done

if [ "${IMAGE_TESTS_REUSE:-0}" != 1 ]; then
  rm -rf "$IMG_ROOT" "$IMG_SQUASH" "$IMG_WORK/clean-root" "$IMG_OUT"/pikko-os-*.iso
fi
if [ "$rc" = 0 ]; then echo "IMAGE TESTS OK"; else echo "IMAGE TESTS RED"; fi
exit "$rc"
