#!/usr/bin/env bash
# Puts the Plutos page tools add-on, as it ships, into DEST (an empty or new
# folder): desktop/browser/extension without its TypeScript, and the PAP
# scripts built from it (desktop/ui/dist-addon/pap, not minified: build them
# first with `cd desktop/ui && npm ci && PIKKO_UI_ONLY=addon node build.mjs`).
#   desktop/browser/stage-extension.sh DEST
# Used by build-deb.sh and sign.sh. Fails if the built scripts are missing.
set -euo pipefail
[ $# -eq 1 ] || { echo "usage: desktop/browser/stage-extension.sh DEST" >&2; exit 2; }
mkdir -p "$1"
DEST=$(cd "$1" && pwd)
cd "$(dirname "$0")/../.."
SRC=desktop/browser/extension
BUILT=desktop/ui/dist-addon/pap
for f in background.js page.js; do
  [ -f "$BUILT/$f" ] || {
    echo "stage-extension: $BUILT/$f is missing; build it: cd desktop/ui && npm ci && PIKKO_UI_ONLY=addon node build.mjs" >&2
    exit 1
  }
done
(cd "$SRC" && find . -type f ! -name '*.ts' -print0 | xargs -0 -I{} install -D -m 0644 {} "$DEST/{}")
install -D -m 0644 "$BUILT/background.js" "$DEST/pap/background.js"
install -D -m 0644 "$BUILT/page.js" "$DEST/pap/page.js"
