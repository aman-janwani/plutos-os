# shellcheck shell=bash
# Per-app memory helpers for rig tests. Source after rig.sh (it needs rig_spawn,
# rig_mem and rig_log), from the repository root:
#   . desktop/docker/rig/rig.sh
#   . desktop/docker/session-tests/lib_appmem.sh
#
# appmem_open APP    open the app under the rig (`pikko-app APP`, or
#                    `pikko-camera` for camera), settle 5 s, and print
#                    `PSS host=<kB> web=<kB> (anon=… shmem=… file=…)`: the
#                    app's own process and the WebKit processes it started
#                    (zero for camera, which has no web view), and what that
#                    PSS is made of. Sets APPMEM_HOST_KB, APPMEM_WEB_KB and
#                    APPMEM_PID, and APPMEM_ANON_KB, APPMEM_SHMEM_KB and
#                    APPMEM_FILE_KB: of host+web, the anonymous pages (what
#                    the processes wrote: heaps, the page's script and layout,
#                    libraries' relocated data), shared memory (the window's
#                    frames) and the share of files (libraries, the program).
#                    The app stays open; rig_down stops it.
# appmem_now         measure the app that is open again, and print the same.
# appmem_under MB WHAT
#                    exit 1 if the last measured host+web is over MB megabytes
#                    (1 MB = 1024 kB). Only a gate: the rig has no GPU, so
#                    Mesa's software renderer is in the app and its web
#                    process, and the share of files differs from runner to
#                    runner. A web app is 150-190 MB here before it does
#                    anything (the Calculator), so for one, use appmem_over.
# appmem_over BASE_KB MB WHAT
#                    exit 1 if the last measured host+web is more than MB
#                    megabytes over BASE_KB: another app's host+web, measured
#                    the same way in the same run, so what the rig adds is in
#                    both.
# appmem_gate APP MB open the app, then appmem_under MB APP.
#
# APPMEM_BIN_DIR is where the release binaries are (default
# desktop/target/release). Use release builds without test hooks.

APPMEM_HOST_KB=0
APPMEM_WEB_KB=0
APPMEM_ANON_KB=0
APPMEM_SHMEM_KB=0
APPMEM_FILE_KB=0
APPMEM_PID=""

# The WebKit processes under the app (children of the app, recursively).
_appmem_web_pids() {
  local root=$1 kid
  for kid in $(pgrep -P "$root" 2>/dev/null || true); do
    case "$(tr '\0' ' ' </proc/"$kid"/cmdline 2>/dev/null || true)" in
      *WebKit*) echo "$kid" ;;
    esac
    _appmem_web_pids "$kid"
  done
}

# "anon shmem file": the PIDs' summed Pss_Anon, Pss_Shmem and Pss_File in kB
# (vanished PIDs count 0).
_appmem_kinds() {
  local pid
  for pid in "$@"; do
    cat "/proc/$pid/smaps_rollup" 2>/dev/null || true
  done | awk '/^Pss_Anon:/ {a += $2} /^Pss_Shmem:/ {s += $2} /^Pss_File:/ {f += $2}
    END {print a + 0, s + 0, f + 0}'
}

appmem_open() {
  local app=${1:?appmem_open needs an app name}
  local bin_dir=${APPMEM_BIN_DIR:-desktop/target/release}
  if [ "$app" = camera ]; then
    rig_spawn "$bin_dir/pikko-camera"
  else
    rig_spawn "$bin_dir/pikko-app" "$app"
  fi
  APPMEM_PID="$RIG_LAST_PID"
  sleep 5
  if ! kill -0 "$APPMEM_PID" 2>/dev/null; then
    echo "appmem_open: $app is not running after 5 s" >&2
    return 1
  fi
  appmem_now
}

appmem_now() {
  local web_pids
  # shellcheck disable=SC2207 # pids are plain numbers
  web_pids=($(_appmem_web_pids "$APPMEM_PID"))
  APPMEM_HOST_KB="$(rig_mem "$APPMEM_PID")"
  if [ "${#web_pids[@]}" -gt 0 ]; then
    APPMEM_WEB_KB="$(rig_mem "${web_pids[@]}")"
  else
    APPMEM_WEB_KB=0
  fi
  read -r APPMEM_ANON_KB APPMEM_SHMEM_KB APPMEM_FILE_KB \
    <<<"$(_appmem_kinds "$APPMEM_PID" ${web_pids[@]+"${web_pids[@]}"})"
  echo "PSS host=$APPMEM_HOST_KB web=$APPMEM_WEB_KB (anon=$APPMEM_ANON_KB shmem=$APPMEM_SHMEM_KB file=$APPMEM_FILE_KB)"
}

appmem_gate() {
  local app=${1:?appmem_gate needs an app name} mb=${2:?appmem_gate needs a limit in MB}
  appmem_open "$app" || return 1
  appmem_under "$mb" "$app"
}

appmem_under() {
  local mb=${1:?appmem_under needs a limit in MB} what=${2:?appmem_under needs to know what it measured}
  local total=$((APPMEM_HOST_KB + APPMEM_WEB_KB))
  if [ "$total" -gt $((mb * 1024)) ]; then
    echo "$what uses $total kB (host $APPMEM_HOST_KB + web $APPMEM_WEB_KB); the limit is $mb MB" >&2
    exit 1
  fi
}

appmem_over() {
  local base=${1:?appmem_over needs the baseline in kB} mb=${2:?appmem_over needs a limit in MB}
  local what=${3:?appmem_over needs to know what it measured}
  local total=$((APPMEM_HOST_KB + APPMEM_WEB_KB))
  if [ $((total - base)) -gt $((mb * 1024)) ]; then
    echo "$what uses $total kB (host $APPMEM_HOST_KB + web $APPMEM_WEB_KB): $((total - base)) kB over the $base kB it is measured against; the limit is $mb MB over" >&2
    exit 1
  fi
}
