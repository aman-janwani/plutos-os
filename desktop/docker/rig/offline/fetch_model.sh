#!/usr/bin/env bash
# Downloads the on-device model and its server, as pinned in model.lock, into
# DIR, and checks each against its sum. Run it in the rig with the network,
# before the offline test (t_pap_offline.sh), which then runs without one:
#   desktop/docker/rig-run.sh desktop/docker/rig/offline/fetch_model.sh DIR
# A file already in DIR with the right sum is kept. A download whose sum is
# wrong is deleted, and the script fails.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
[ "$#" -eq 1 ] || { echo "usage: $0 DIR" >&2; exit 2; }
DIR="$1"
mkdir -p "$DIR"
# shellcheck source=model.lock
. "$HERE/model.lock"

sum_ok() { [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ]; }

fetch() { # URL FILE SHA256
  local url="$1" file="$DIR/$2" want="$3"
  if [ -f "$file" ] && sum_ok "$file" "$want"; then
    echo "fetch_model: $2 is here already"
    return 0
  fi
  rm -f "$file" "$file.part"
  echo "fetch_model: downloading $2"
  curl --proto '=https' --tlsv1.2 -fL --retry 5 --retry-all-errors --connect-timeout 30 \
    -o "$file.part" "$url"
  if ! sum_ok "$file.part" "$want"; then
    rm -f "$file.part"
    echo "fetch_model: $2 does not match its pinned sum; deleted" >&2
    exit 1
  fi
  mv "$file.part" "$file"
}

fetch "$MODEL_URL" "$MODEL_FILE" "$MODEL_SHA256"
fetch "$LLAMA_URL" "$LLAMA_DIR.tar.gz" "$LLAMA_SHA256"
rm -rf "${DIR:?}/$LLAMA_DIR"
tar -xzf "$DIR/$LLAMA_DIR.tar.gz" -C "$DIR"
[ -x "$DIR/$LLAMA_DIR/llama-server" ] || { echo "fetch_model: no llama-server in $LLAMA_DIR" >&2; exit 1; }
echo "fetch_model: ready in $DIR"
