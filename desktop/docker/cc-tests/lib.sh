# shellcheck shell=bash
# Helpers for the computer-control session tests (Tasks 33-36), run inside the
# rig with agentd on the default socket. Needs $PIKKO (the pikko CLI) and jq.
#   cc_wait_pending [TIMEOUT_S]   print the first pending id; fails after TIMEOUT_S (default 10)
#   cc_answer_start [OUTPUT]      `pikko approve` the start question that `pikko do` printed
#                                 (OUTPUT, else $CC_DO_OUT)
#   cc_watch FILE                 background python3 reader: subscribes to agentd and appends
#                                 every event line to FILE (sets CC_WATCH_PID)
#   cc_phase FILE                 the last SessionView phase in FILE (Done, HandedOver, ...)
#   cc_text FILE                  the last SessionView text in FILE
#   cc_screenshot_loop            after rig_up: agentd's sessions use today's screenshot loop
#                                 ([pap] text_loop = false; the text loop is on by default),
#                                 for the tests of that loop

cc_wait_pending() {
  local timeout="${1:-10}" tries id
  tries=$((timeout * 5))
  while [ "$tries" -gt 0 ]; do
    id="$("$PIKKO" pending --ids 2>/dev/null | head -n 1)"
    if [ -n "$id" ]; then
      printf '%s\n' "$id"
      return 0
    fi
    sleep 0.2
    tries=$((tries - 1))
  done
  echo "cc_wait_pending: nothing pending after ${timeout}s" >&2
  return 1
}

cc_answer_start() {
  local out="${1:-${CC_DO_OUT:-}}" id
  id="$(printf '%s\n' "$out" | sed -n 's/^Run: pikko approve \(.*\)$/\1/p' | head -n 1)"
  if [ -z "$id" ]; then
    echo "cc_answer_start: no 'Run: pikko approve <id>' in: $out" >&2
    return 1
  fi
  "$PIKKO" approve "$id"
}

cc_watch() {
  local file="$1"
  : >"$file"
  python3 -c '
import os
import socket
import sys
import time

path = os.path.join(os.environ["XDG_RUNTIME_DIR"], "pikko", "agentd.sock")
s = socket.socket(socket.AF_UNIX)
for _ in range(100):
    try:
        s.connect(path)
        break
    except OSError:
        time.sleep(0.1)
else:
    sys.exit("cc_watch: no agentd socket")
s.sendall(b"{\"type\":\"subscribe\"}\n")
out = open(sys.argv[1], "a", buffering=1)
buf = b""
while True:
    data = s.recv(65536)
    if not data:
        break
    buf += data
    while b"\n" in buf:
        line, buf = buf.split(b"\n", 1)
        out.write(line.decode("utf-8", "replace") + "\n")
' "$file" &
  # shellcheck disable=SC2034
  CC_WATCH_PID=$!
  # The first line is the Status every subscriber gets: the reader is attached.
  local tries=100
  while [ ! -s "$file" ] && [ "$tries" -gt 0 ]; do
    sleep 0.1
    tries=$((tries - 1))
  done
  [ -s "$file" ] || { echo "cc_watch: no first event" >&2; return 1; }
}

cc_phase() {
  jq -r 'select(.type == "session") | .data.phase | split("_") | map((.[:1] | ascii_upcase) + .[1:]) | join("")' "$1" 2>/dev/null | tail -n 1
}

cc_text() {
  jq -r 'select(.type == "session") | .data.text' "$1" 2>/dev/null | tail -n 1
}

cc_screenshot_loop() {
  # agentd --fake-system reads its config beside its socket.
  mkdir -p "$XDG_RUNTIME_DIR/pikko"
  printf '[pap]\ntext_loop = false\n' >"$XDG_RUNTIME_DIR/pikko/config.toml"
}
