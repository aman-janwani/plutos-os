#!/usr/bin/env bash
# Rebuilds Ubuntu's labwc source package as pikko-labwc. Runs inside the
# build image (build-run.sh mounts this folder at /pkg):
#   build.sh [--test-hooks | --stock]
# Writes out/pikko-labwc_<version>_<arch>.deb, and with --test-hooks an
# extracted tree out/test/usr/bin/labwc built with -Dpikko_test_hooks=true.
# With no patches the result behaves exactly like Ubuntu's labwc.
# --stock writes only out/stock/usr/bin/labwc: Ubuntu's labwc with none of
# Pikko's labwc patches, but the same wlroots build (the rig's compositor for
# the tests that are about stock labwc behaviour).
set -euo pipefail

PKG="$(cd "$(dirname "$0")" && pwd)"
WORK="${PIKKO_LABWC_WORK:-/work}"
TEST_HOOKS=0
STOCK=0
case "${1:-}" in
  --test-hooks) TEST_HOOKS=1 ;;
  --stock) STOCK=1 ;;
  "") ;;
  *) echo "usage: build.sh [--test-hooks | --stock]" >&2; exit 2 ;;
esac

UPSTREAM="$(tr -d '[:space:]' <"$PKG/UPSTREAM")"
VERSION="${UPSTREAM}pikko1"

rm -rf "$WORK" "$PKG/out"
mkdir -p "$WORK" "$PKG/out"
cd "$WORK"
apt-get update -qq
apt-get source "labwc=$UPSTREAM"
SRC="$(find . -maxdepth 1 -type d -name 'labwc-*' | head -n 1)"
cd "$SRC"

# wlroots: Ubuntu's own source (the version WLROOTS pins), with the fixes in
# wlroots-patches/ (series order), built into labwc as a static meson subproject.
# labwc then no longer links the system libwlroots (which stays as Ubuntu has
# it, for every other package). meson takes the directory in place of its
# wlroots.wrap download. See wlroots-patches/*.patch for why.
WLROOTS="$(tr -d '[:space:]' <"$PKG/WLROOTS")"
(cd .. && apt-get source "wlroots=$WLROOTS")
WLR_SRC="$(find .. -maxdepth 1 -type d -name 'wlroots-*' | head -n 1)"
[ -n "$WLR_SRC" ] || { echo "build.sh: no wlroots source for $WLROOTS" >&2; exit 1; }
rm -rf subprojects/wlroots "$WLR_SRC/debian"
mv "$WLR_SRC" subprojects/wlroots
while IFS= read -r p; do
  (cd subprojects/wlroots && patch -p1 --no-backup-if-mismatch) <"$PKG/wlroots-patches/$p"
done < <(grep -v '^[[:space:]]*\(#\|$\)' "$PKG/wlroots-patches/series")
# Same wlroots features as Ubuntu's package (backends drm, libinput, x11), -O2
# like the package and like the .deb's own build (the test-hooks build is
# buildtype=release, whose -O3 would make wlroots bigger than what ships).
WLR_OPTS=(--force-fallback-for=wlroots-0.19 -Dwlroots:default_library=static
  "-Dwlroots:backends=drm,libinput,x11" -Dwlroots:examples=false -Dwlroots:werror=false
  -Dwlroots:optimization=2 -Dwlroots:b_ndebug=false)
export PIKKO_MESON_OPTS="${WLR_OPTS[*]}"
cat >>debian/rules <<'RULES'

override_dh_auto_configure:
	dh_auto_configure -- $(PIKKO_MESON_OPTS)

# wlroots is linked in; its headers, static library and .pc file are not shipped.
override_dh_auto_install:
	dh_auto_install
	rm -rf debian/pikko-labwc/usr/include debian/pikko-labwc/usr/lib/*/pkgconfig \
	  debian/pikko-labwc/usr/lib/*/libwlroots* debian/pikko-labwc/usr/lib/libwlroots*
	rmdir --ignore-fail-on-non-empty -p debian/pikko-labwc/usr/lib/* 2>/dev/null || true
RULES

if [ "$STOCK" -eq 1 ]; then
  meson setup "$WORK/stock-build" --prefix=/usr --buildtype=release "${WLR_OPTS[@]}"
  ninja -C "$WORK/stock-build"
  DESTDIR="$PKG/out/stock" meson install -C "$WORK/stock-build" --no-rebuild --skip-subprojects
  chmod -R a+rX "$PKG/out"
  exit 0
fi

# Patches: each patches/*.patch, in the order patches/series lists them.
mkdir -p debian/patches
shopt -s nullglob
for p in "$PKG"/patches/*.patch; do
  cp "$p" debian/patches/
done
shopt -u nullglob
grep -v '^[[:space:]]*\(#\|$\)' "$PKG/patches/series" >>debian/patches/series || true

# pikko_shell_control_v1 has one source, protocols/ here (the Rust bindings
# in core/pikko-wl-protocols read the same file). The compositor's copy leaves
# the window argument untyped: labwc then needs no wlr-foreign-toplevel type
# table and tells a window handle from any other object itself (the
# unknown_window error). The wire format is the same.
SHELL_XML=pikko-shell-control-v1.xml
grep -q 'interface="zwlr_foreign_toplevel_handle_v1"' "$PKG/protocols/$SHELL_XML" \
  || { echo "build.sh: $SHELL_XML no longer types the window argument; update build.sh" >&2; exit 1; }
sed 's/ interface="zwlr_foreign_toplevel_handle_v1"//' "$PKG/protocols/$SHELL_XML" >"protocols/$SHELL_XML"
# plutos_agent_v1 has one source too (patches/0012 builds it; the Rust
# bindings read the same file), copied as it is.
cp "$PKG/protocols/plutos-agent-v1.xml" protocols/
# gtk_shell1 is GTK's own protocol (patches/0013), kept here as GTK has it.
cp "$PKG/protocols/gtk-shell.xml" protocols/

# Rename the binary package (R22): pikko-labwc stands in for labwc.
sed -i -e '/^Package: labwc$/{
s/.*/Package: pikko-labwc/
r '"$PKG"'/debian/control.in
}' debian/control
for f in debian/labwc.*; do
  mv "$f" "debian/pikko-labwc.${f#debian/labwc.}"
done

DEBFULLNAME="Pikko OS" DEBEMAIL="pikko-os@localhost" \
  dch --newversion "$VERSION" --distribution "$(dpkg-parsechangelog -S Distribution)" \
      --force-distribution "Rebuild as pikko-labwc (Provides, Conflicts and Replaces labwc)."

dpkg-buildpackage -us -uc -b
cp ../pikko-labwc_"${VERSION}"_*.deb "$PKG/out/"
# wlroots is built into the binary; nothing of it may be left in the package.
if dpkg-deb -c ../pikko-labwc_"${VERSION}"_*.deb | grep -q -E '/(include|pkgconfig)/|libwlroots'; then
  echo "build.sh: the package carries wlroots files" >&2
  dpkg-deb -c ../pikko-labwc_"${VERSION}"_*.deb | grep -E '/(include|pkgconfig)/|libwlroots' >&2
  exit 1
fi

if [ "$TEST_HOOKS" -eq 1 ]; then
  # dpkg-buildpackage unapplies the series after building; apply it again so
  # the test binary carries the same patches as the .deb.
  rc=0
  QUILT_PATCHES=debian/patches quilt push -a -q || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 2 ] || exit "$rc"
  OPTS=(--prefix=/usr "--buildtype=${PIKKO_LABWC_BUILDTYPE:-release}" "${WLR_OPTS[@]}")
  if grep -q pikko_test_hooks meson_options.txt; then
    OPTS+=(-Dpikko_test_hooks=true)
  else
    echo "build.sh: this source has no pikko_test_hooks option (no patch applied); building stock" >&2
  fi
  meson setup "$WORK/hooks-build" "${OPTS[@]}"
  ninja -C "$WORK/hooks-build"
  DESTDIR="$PKG/out/test" meson install -C "$WORK/hooks-build" --no-rebuild --skip-subprojects
fi
chmod -R a+rX "$PKG/out"
