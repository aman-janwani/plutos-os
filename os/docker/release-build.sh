#!/usr/bin/env bash
# Builds the eleven Pikko packages at one version (plan R6, Task 15), inside the
# build stage of os/docker/release-package.Dockerfile (repo at /src):
#   bash os/docker/release-build.sh VERSION OUTDIR
#   pikko, pikko-desktop, pikko-apps, pikko-greeter  cargo-deb, --deb-version VERSION
#   pikko-labwc                                      SP2: Ubuntu's labwc source rebuilt, repacked at VERSION
#   pikko-branding                                   SP3: arch-all, dpkg-deb
#   pikko-convert, pikko-system, pikko-live,
#   pikko-os, pikko-os-image                         os/packaging/build-debs.sh
# Fails closed: a package whose source is not on this branch stops the build, so a
# release can never go out with a smaller set than the eleven.
set -euo pipefail
[ "$#" -eq 2 ] || { echo "usage: release-build.sh VERSION OUTDIR" >&2; exit 2; }
VERSION="$1"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
need() { # PATH WHAT
  [ -e "$1" ] || { echo "release-build: $2 is not on this branch yet ($1 is missing); a release needs all eleven packages" >&2; exit 1; }
}

# pikko-labwc (SP2), built first: it is the quickest step to fail (a missing source
# package or an unpack problem shows at once, before the long Rust compile).
# The builder names it <upstream>pikko1 after the Ubuntu source
# package; R6 wants one version for all eleven, so the built deb is repacked with
# the tag's version (only the Version field of control changes).
need os/pikko-labwc/build.sh "pikko-labwc (SP2)"
PIKKO_LABWC_WORK=/tmp/labwc-work bash os/pikko-labwc/build.sh
labwc_deb="$(ls os/pikko-labwc/out/pikko-labwc_*.deb)"
[ "$(printf '%s\n' "$labwc_deb" | wc -l)" = 1 ] || { echo "release-build: want exactly one pikko-labwc deb" >&2; exit 1; }
labwc_tmp="$(mktemp -d)"
dpkg-deb -R "$labwc_deb" "$labwc_tmp/pkg"
sed -i "s/^Version: .*/Version: $VERSION/" "$labwc_tmp/pkg/DEBIAN/control"
[ "$(sed -n 's/^Version: //p' "$labwc_tmp/pkg/DEBIAN/control")" = "$VERSION" ] || { echo "release-build: could not set the pikko-labwc version" >&2; exit 1; }
dpkg-deb --root-owner-group --build "$labwc_tmp/pkg" "$OUT/pikko-labwc_${VERSION}_$(dpkg --print-architecture).deb"
rm -rf "$labwc_tmp"

# The UI is built once: the shell, the app host and the greeter embed it, and
# their build.rs scripts would otherwise run npm in the same folder at once.
(cd desktop/ui && npm ci && node build.mjs)
export PIKKO_UI_DIST="$ROOT/desktop/ui/dist"

# pikko (the agent core and the pikko command)
cargo build --release --locked --manifest-path core/Cargo.toml -p agentd -p pikko-link -p pikko-cli -p pikko-input-helper -p pikko-export -p pikko-appsrc-helper -p pikko-browser-host
cargo deb --manifest-path core/Cargo.toml -p agentd --no-build --deb-version "$VERSION" --output "$OUT/"

# pikko-desktop, pikko-apps and pikko-greeter: the shipped crates only, never
# rig-probe, never the test-hooks feature.
need desktop/greeter/Cargo.toml "pikko-greeter (SP3)"
cargo build --release --locked --manifest-path desktop/Cargo.toml \
  -p pikko-shell -p pikko-session -p pikko-app-host -p pikko-terminal -p pikko-ringer -p pikko-greeter -p pikko-lock -p pikko-camera -p pikko-camera-core \
  -p pikko-browser -p pikko-browser-pages
# Plutos Browser's tracker list (ADR-0037): EasyPrivacy at its pinned version,
# checked by its sha256, and its WebKit form; pikko-apps ships both.
desktop/apps/browser/data/easyprivacy/easyprivacy.sh build desktop/target/tracker-list
for crate in pikko-shell pikko-app-host pikko-greeter; do
  cargo deb --manifest-path desktop/Cargo.toml -p "$crate" --no-build --deb-version "$VERSION" --output "$OUT/"
done

# pikko-branding (SP3, arch-all)
need os/branding/build-package.sh "pikko-branding (SP3)"
sh os/branding/build-package.sh "$OUT" "$VERSION"

# pikko-convert, pikko-system, pikko-live, pikko-os, pikko-os-image
PIKKO_VERSION="$VERSION" bash os/packaging/build-debs.sh --arch "$(dpkg --print-architecture)" "$OUT"

ls -1 "$OUT"
