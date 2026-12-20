#!/usr/bin/env bash
# Produces pikko-browser.xpi and pikko-theme.xpi in OUT_DIR (default out/xpi).
#   desktop/browser/sign.sh [OUT_DIR]
# With WEB_EXT_API_KEY and WEB_EXT_API_SECRET in the environment, each add-on is
# signed with `web-ext sign --channel=unlisted`; the page tools go with their
# source (their PAP scripts are bundled from TypeScript: Mozilla reads the
# source of a bundled add-on). Without the keys, or if signing fails, the xpi
# is left unsigned and the script prints UNSIGNED. It never prints the key or
# the secret. It exits 0 when both xpis are made, signed or not, and 1 when
# either is missing (the page tools' scripts not built, say). build-deb.sh
# ships the xpis from OUT_DIR when PIKKO_XPI_DIR points at it.
set -uo pipefail
cd "$(dirname "$0")/../.."
OUT=${1:-out/xpi}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

SIGN=1
if [ -z "${WEB_EXT_API_KEY:-}" ] || [ -z "${WEB_EXT_API_SECRET:-}" ]; then
  SIGN=0
  echo "UNSIGNED: WEB_EXT_API_KEY / WEB_EXT_API_SECRET are not set"
fi

# The page tools as they ship: their PAP scripts are built from TypeScript
# (desktop/ui/dist-addon; `cd desktop/ui && npm ci && PIKKO_UI_ONLY=addon node build.mjs`).
desktop/browser/stage-extension.sh "$WORK/extension" || {
  echo "FAILED: the page tools' scripts are not built; no xpi is made"
  exit 1
}

# The page tools' source, for Mozilla: what the PAP scripts are built from,
# and how.
SOURCE=$WORK/pikko-browser-source.zip
mkdir -p "$WORK/source/desktop/ui/src/lib" "$WORK/source/desktop/ui/src/gen" "$WORK/source/desktop/browser"
cp -R desktop/browser/extension "$WORK/source/desktop/browser/"
cp -R desktop/ui/src/lib/pap "$WORK/source/desktop/ui/src/lib/"
cp -R desktop/ui/src/gen/apps "$WORK/source/desktop/ui/src/gen/"
cp desktop/ui/build.mjs desktop/ui/package.json desktop/ui/package-lock.json desktop/ui/tsconfig.json "$WORK/source/desktop/ui/"
cat >"$WORK/source/README.txt" <<'EOT'
Plutos page tools: how pap/background.js and pap/page.js are built.

They are bundled, not minified, by esbuild from
desktop/browser/extension/pap/{background,page}.ts and desktop/ui/src/lib/pap.
With Node.js 22 or later:

  cd desktop/ui
  npm ci
  PIKKO_UI_ONLY=addon node build.mjs

The scripts are then in desktop/ui/dist-addon/pap/. Every other file of the
add-on is in desktop/browser/extension as it ships.
EOT
(cd "$WORK/source" && zip -q -X -r "$SOURCE" .)

for pair in extension:pikko-browser theme:pikko-theme; do
  dir=${pair%%:*}
  name=${pair##*:}
  src=desktop/browser/$dir
  [ "$dir" = extension ] && src=$WORK/extension
  dest=$OUT/$name.xpi
  signed=0
  if [ "$SIGN" = 1 ]; then
    art=$WORK/$name
    mkdir -p "$art"
    # web-ext reads the credentials from the environment; they are not
    # passed as arguments and the tool's output is not echoed.
    with_source=()
    [ "$dir" = extension ] && with_source=(--upload-source-code "$SOURCE")
    if npx --yes web-ext sign --channel=unlisted --source-dir "$src" \
        --artifacts-dir "$art" "${with_source[@]}" >"$WORK/$name.log" 2>&1; then
      xpi=$(find "$art" -name '*.xpi' -type f | head -n 1)
      if [ -n "$xpi" ]; then
        cp "$xpi" "$dest"
        signed=1
        echo "SIGNED: $name.xpi"
      fi
    fi
    [ "$signed" = 1 ] || echo "UNSIGNED: signing $name failed; the log is not printed because it may name credentials"
  fi
  if [ "$signed" = 0 ]; then
    rm -f "$dest"
    (cd "$src" && zip -q -X -r "$dest" .)
    echo "UNSIGNED: $name.xpi"
  fi
done
for name in pikko-browser pikko-theme; do
  [ -f "$OUT/$name.xpi" ] || { echo "FAILED: no $name.xpi"; exit 1; }
done
exit 0
