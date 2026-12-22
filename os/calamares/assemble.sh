#!/usr/bin/env bash
# Builds a Calamares configuration directory (the `-c` argument) from this source tree.
#   assemble.sh OUTDIR [--modules-dir DIR] [--sequence "view,view,..."]
# OUTDIR gets settings.conf, settings-stop.conf (welcome, preflight, choices only: for a computer
# that cannot be installed on, where Try stays available), modules/*.conf, mods/ (our job module),
# branding/pikko/ (with the QML views and a generated palette.js), qml/ (Calamares's own).
# --sequence replaces the first `show` list of settings.conf (tests use it to open one view).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="${1:?usage: assemble.sh OUTDIR [--modules-dir DIR] [--sequence LIST]}"; shift
SEQ=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --sequence) SEQ="$2"; shift 2 ;;
    --modules-dir) shift 2 ;; # accepted for compatibility; modules always go to OUT/mods
    *) echo "assemble.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
rm -rf "$OUT"
mkdir -p "$OUT/modules" "$OUT/mods" "$OUT/branding/pikko"
cp "$HERE"/stdconf/*.conf "$OUT/modules/"
cp -R "$HERE/copy" "$OUT/copy" # the job finds screens.toml at ../../copy from its module directory
cp "$HERE"/branding/pikko/{branding.desc,show.qml,calamares-sidebar.qml,stylesheet.qss,palette.toml,logo.png,wordmark.png,window.png} "$OUT/branding/pikko/"
python3 "$HERE/gen-palette.py" "$HERE/branding/pikko/palette.toml" "$OUT/branding/pikko/palette.js"
for d in "$HERE"/modules/*/; do
  n="$(basename "$d")"
  cp "$d"/*.conf "$OUT/modules/" 2>/dev/null || true
  cp "$d"/*.qml "$OUT/branding/pikko/" 2>/dev/null || true
  if [ -f "$d/module.desc" ]; then mkdir -p "$OUT/mods/$n"; cp "$d/module.desc" "$d/main.py" "$OUT/mods/$n/"; fi
done
# modules-search must also find our job module here.
python3 - "$HERE/settings.conf" "$OUT" "$SEQ" <<'PY'
import re, sys
src, out, seq = sys.argv[1:4]
text = open(src, encoding="utf-8").read()
text = text.replace("modules-search: [ local,", f"modules-search: [ local, {out}/mods,", 1)
if seq:
    items = "\n".join("  - " + s for s in seq.split(","))
    text = re.sub(r"(?s)(sequence:\n- show:\n).*?(\n- exec:)", lambda m: m.group(1) + items + m.group(2), text, count=1)
open(out + "/settings.conf", "w", encoding="utf-8").write(text)
stop = re.sub(r"(?s)sequence:\n.*?\n\nbranding:", "sequence:\n- show:\n  - welcome\n  - notesqml@pikko-preflight\n  - notesqml@pikko-choices\n\nbranding:", text, count=1)
open(out + "/settings-stop.conf", "w", encoding="utf-8").write(stop)
# The Advanced run (ruling P32): keyboard, language, account again (the first run closed), then
# Calamares's own partition view, whose changes the partition and mount jobs apply before pikko-job.
adv = re.sub(r"(?s)sequence:\n.*?\n\nbranding:",
  "sequence:\n- show:\n  - keyboard\n  - locale\n  - users\n  - partition\n  - notesqml@pikko-progress\n"
  "- exec:\n  - partition\n  - mount\n  - pikko-job\n- show:\n  - notesqml@pikko-finish\n\nbranding:", text, count=1)
open(out + "/settings-advanced.conf", "w", encoding="utf-8").write(adv)
PY
# Calamares's own app-data dir (-c names it and it must hold qml/); absent when Calamares is not installed.
if [ -d /usr/share/calamares/qml ]; then cp -R /usr/share/calamares/qml "$OUT/qml"; fi
echo "assembled $OUT"
