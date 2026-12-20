#!/usr/bin/env bash
# Builds the pikko-browser .deb from the files in desktop/browser and the
# release pikko-browser-host binary. From the repository root, after
# `cargo build --release --locked --manifest-path core/Cargo.toml -p pikko-browser-host`
# and the add-on's scripts (`cd desktop/ui && npm ci && node build.mjs`):
#   desktop/browser/build-deb.sh [OUT_DIR] [DEB_VERSION]
# OUT_DIR defaults to ./out; DEB_VERSION defaults to the changelog's (a
# release tag's version replaces it). No maintainer scripts are written.
set -euo pipefail
cd "$(dirname "$0")/../.."
OUT=${1:-out}
HOST=core/target/release/pikko-browser-host
[ -x "$HOST" ] || { echo "build $HOST first" >&2; exit 1; }
VERSION=${2:-$(sed -n '1s/^pikko-browser (\(.*\)) .*/\1/p' desktop/browser/debian/changelog)}
ARCH=$(dpkg --print-architecture)

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
install -d "$STAGE/DEBIAN" "$STAGE/usr/share/pikko/firefox" "$STAGE/etc/firefox/policies" \
  "$STAGE/usr/lib/mozilla/native-messaging-hosts" "$STAGE/usr/libexec/pikko" \
  "$STAGE/usr/share/doc/pikko-browser"

# An add-on is a zip with its manifest at the top.
# With PIKKO_XPI_DIR set (desktop/browser/sign.sh's output folder) its xpis,
# signed or not, are shipped as they are.
if [ -n "${PIKKO_XPI_DIR:-}" ] && [ -f "$PIKKO_XPI_DIR/pikko-browser.xpi" ] && [ -f "$PIKKO_XPI_DIR/pikko-theme.xpi" ]; then
  install -m 0644 "$PIKKO_XPI_DIR/pikko-browser.xpi" "$PIKKO_XPI_DIR/pikko-theme.xpi" "$STAGE/usr/share/pikko/firefox/"
else
  # The page tools as they ship: the PAP scripts built from TypeScript
  # (desktop/ui/dist-addon, built by `node build.mjs` in desktop/ui).
  desktop/browser/stage-extension.sh "$STAGE/xpi-src"
  (cd "$STAGE/xpi-src" && zip -q -X -r "$STAGE/usr/share/pikko/firefox/pikko-browser.xpi" .)
  rm -rf "$STAGE/xpi-src"
  (cd desktop/browser/theme && zip -q -X -r "$STAGE/usr/share/pikko/firefox/pikko-theme.xpi" .)
fi
install -m 0644 desktop/browser/policies.json "$STAGE/etc/firefox/policies/policies.json"
install -m 0644 desktop/browser/org.pikkoos.browser_host.json \
  "$STAGE/usr/lib/mozilla/native-messaging-hosts/org.pikkoos.browser_host.json"
install -m 0755 "$HOST" "$STAGE/usr/libexec/pikko/pikko-browser-host"
install -m 0644 desktop/browser/debian/copyright "$STAGE/usr/share/doc/pikko-browser/copyright"
gzip -9n -c desktop/browser/debian/changelog >"$STAGE/usr/share/doc/pikko-browser/changelog.Debian.gz"
chmod 0644 "$STAGE/usr/share/doc/pikko-browser/changelog.Debian.gz"
# The policy file is a conffile: an admin's edits survive an upgrade.
echo /etc/firefox/policies/policies.json >"$STAGE/DEBIAN/conffiles"

# dpkg-shlibdeps reads debian/control from the current folder.
DEPENDS=$(cd desktop/browser && dpkg-shlibdeps -O -e"$STAGE/usr/libexec/pikko/pikko-browser-host" |
  sed -n 's/^shlibs:Depends=//p')
SIZE=$(du -sk --exclude=DEBIAN "$STAGE" | cut -f1)
{
  echo "Package: pikko-browser"
  echo "Version: $VERSION"
  echo "Architecture: $ARCH"
  echo "Maintainer: Arunachalam Kalimuthu <arunabimanyu7@gmail.com>"
  echo "Installed-Size: $SIZE"
  [ -z "$DEPENDS" ] || echo "Depends: $DEPENDS"
  echo "Recommends: firefox"
  echo "Section: web"
  echo "Priority: optional"
  # The long description is the one in debian/control.
  sed -n '/^Description:/,$p' desktop/browser/debian/control
} >"$STAGE/DEBIAN/control"
mkdir -p "$OUT"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT/pikko-browser_${VERSION}_${ARCH}.deb"
