#!/usr/bin/env bash
# The build caches of CI jobs on the pikko-box runners (ci.yml's self-hosted
# jobs; on GitHub's runners those jobs use actions/cache instead).
#
#   tools/box-ci-cache.sh env            lines for $GITHUB_ENV (below)
#   tools/box-ci-cache.sh room [GB]      make room when less than GB (60) is free
#   tools/box-ci-cache.sh stamp          mark this runner's cache volumes as used now
#   tools/box-ci-cache.sh report         what the caches take on this computer
#
# env: the run scripts (desktop/docker/rig-run.sh, ui-run.sh, os/pikko-labwc/
# build-run.sh) keep Rust target folders, the cargo registry, node_modules and
# npm's cache in named Docker volumes, and build their images only when the
# image's Dockerfile changed. On a runner they get:
#   - volumes of their own runner (pikko-ci-<runner>-...): several runners share
#     one computer, and two builds must never write one target folder at once.
#     A runner runs one job at a time, so its volumes have one writer.
#   - images tagged with their Dockerfile's hash (pikko-rig:<hash>), built once
#     per computer and kept while the Dockerfile is unchanged; a branch with
#     another Dockerfile gets its own tag instead of replacing the one a
#     running job uses.
#   - the rig's AppArmor profile (tools/box/pikko-rig.apparmor) when the
#     computer has it loaded, and 9 GB a container (three runners share 32 GB).
#
# room: the computer may be someone's own (the home PC), so only what the
# project's runs made goes: Docker volumes and images named pikko-*.
#   1. Every pikko-* volume bigger than PIKKO_VOLUME_MAX_GB (40). A cargo
#      target folder only grows (each feature set and test binary adds to
#      it); on 2026-12-22 one had reached 117 GB. The next run rebuilds it.
#   2. The least recently used pikko-* volumes, one by one: while less than GB
#      is free, and while the CI volumes (pikko-ci-*) together take more than
#      PIKKO_CI_CACHE_MAX_GB (200; three runners' unit and full-run caches).
#   3. Still less than GB free: pikko-* images made more than 3 days ago,
#      oldest first, except the ones this checkout's jobs use (env, below).
# Nothing else is pruned: no build cache, no other image, nothing another
# project made. A volume or image in use is never removed (Docker refuses).
# stamp (at the end of every job, success or not) records when this runner's
# volumes were last used; a volume never stamped counts from when it was made.
set -euo pipefail

# Pinned: a job could retag ubuntu:26.04 on a kept computer.
IMG=ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db
STAMP=.pikko-last-use

runner_prefix() {
  local name="${RUNNER_NAME:?RUNNER_NAME is not set (run this from a CI job)}"
  # Docker volume names allow [a-zA-Z0-9_.-].
  printf 'pikko-ci-%s' "$(printf '%s' "$name" | tr -c 'a-zA-Z0-9_.-' '-')"
}

hash12() { sha256sum "$1" | cut -c1-12; }

cmd_env() {
  local root p
  root="$(cd "$(dirname "$0")/.." && pwd)"
  p="$(runner_prefix)"
  echo "RIG_IMAGE=pikko-rig:$(hash12 "$root/desktop/docker/rig.Dockerfile")"
  echo "UI_IMAGE=pikko-ui:$(hash12 "$root/desktop/docker/ui.Dockerfile")"
  echo "PIKKO_LABWC_IMAGE=pikko-labwc-build:$(hash12 "$root/os/pikko-labwc/build.Dockerfile")"
  echo "RIG_VOLUME_PREFIX=$p-rig"
  echo "UI_VOLUME_PREFIX=$p-ui"
  echo "PIKKO_DOCKER_MEMORY=9g"
  if docker run --rm --network none --security-opt apparmor=pikko-rig "$IMG" true >/dev/null 2>&1; then
    echo "PIKKO_RIG_APPARMOR=pikko-rig"
  else
    echo "box-ci-cache: the pikko-rig AppArmor profile is not loaded here (tools/box-apparmor.sh); the rig runs under Docker's default profile" >&2
  fi
}

free_gb() {
  local dir
  dir="$(docker info -f '{{.DockerRootDir}}' 2>/dev/null || echo /)"
  df --output=avail -k "$dir" 2>/dev/null | tail -1 | awk '{ print int($1 / 1024 / 1024) }' ||
    df --output=avail -k / | tail -1 | awk '{ print int($1 / 1024 / 1024) }'
}

# "<epoch> <volume>" for every pikko-* volume, least recently used first.
volumes_by_last_use() {
  local vols=() args=() v t
  mapfile -t vols < <(docker volume ls -q --filter name='^pikko-')
  [ "${#vols[@]}" -gt 0 ] || return 0
  for v in "${vols[@]}"; do args+=(-v "$v:/c/$v:ro"); done
  declare -A seen=()
  while read -r t v; do seen[$v]=$t; done < <(
    docker run --rm --network none "${args[@]}" "$IMG" \
      sh -c "for d in /c/*; do [ -f \"\$d/$STAMP\" ] && echo \"\$(cat \"\$d/$STAMP\") \${d#/c/}\"; done; true")
  for v in "${vols[@]}"; do
    t="${seen[$v]:-}"
    if [ -z "$t" ]; then
      t="$(date -d "$(docker volume inspect -f '{{.CreatedAt}}' "$v")" +%s 2>/dev/null || echo 0)"
    fi
    echo "$t $v"
  done | sort -n
}

# Size in GB of each pikko-* volume: "<name> <GB>" (Docker's own count).
volume_sizes() {
  local out=""
  # docker system df fails now and then while another job builds or removes an
  # image ("failed to calculate image disk usage: ... snapshot ... does not
  # exist"). Under set -e and pipefail that ended the whole job, so: try again,
  # and if it still fails, go on as if there were no sizes (room then frees by
  # free space alone) rather than fail the job.
  for _ in 1 2 3; do
    out="$(docker system df -v 2>/dev/null)" && break
    out=""
    sleep 2
  done
  printf '%s\n' "$out" | sed -n '/^Local Volumes/,/^Build [Cc]ache/p' | awk '
    $1 ~ /^pikko-/ {
      v = $NF; n = v + 0; u = v; sub(/^[0-9.]+/, "", u)
      g = (u == "GB") ? n : (u == "TB") ? n * 1024 : (u == "MB") ? n / 1024 : (u == "kB") ? n / 1048576 : 0
      printf "%s %.2f\n", $1, g
    }'
}

ci_total_gb() {
  volume_sizes | awk '$1 ~ /^pikko-ci-/ { t += $2 } END { printf "%d\n", t }'
}

# The images this checkout's jobs use (the tags env prints).
current_images() {
  cmd_env 2>/dev/null | sed -n 's/^\(RIG_IMAGE\|UI_IMAGE\|PIKKO_LABWC_IMAGE\)=//p'
}

# 1. pikko-* volumes over the size cap ($1: volume_sizes' output). Exits 0
# when it removed one.
remove_big_volumes() {
  local cap="${PIKKO_VOLUME_MAX_GB:-40}" v g removed=1
  while read -r v g; do
    [ -n "$v" ] || continue
    awk -v g="$g" -v c="$cap" 'BEGIN { exit !(g > c) }' || continue
    if docker volume rm "$v" >/dev/null 2>&1; then
      echo "removed $v ($g GB, over $cap GB)"
      removed=0
    fi
  done <<<"$1"
  return "$removed"
}

# 3. pikko-* images older than 3 days, oldest first, but not the current ones.
remove_old_images() {
  local want="$1" keep img made cutoff
  keep="$(current_images)"
  cutoff=$(($(date +%s) - 3 * 86400))
  while read -r made img; do
    [ "$(free_gb)" -lt "$want" ] || return 0
    [ "$made" -lt "$cutoff" ] || continue
    if printf '%s\n' "$keep" | grep -qxF "$img"; then continue; fi
    if docker image rm "$img" >/dev/null 2>&1; then
      echo "removed image $img (made $(date -u -d "@$made" '+%F'))"
    fi
  done < <(docker images --format '{{.Repository}}:{{.Tag}}' | grep '^pikko' | grep -v ':<none>$' | while read -r img; do
    echo "$(date -d "$(docker image inspect -f '{{.Created}}' "$img")" +%s 2>/dev/null || echo 0) $img"
  done | sort -n)
}

cmd_room() {
  local want="${1:-60}" max="${PIKKO_CI_CACHE_MAX_GB:-200}" free total t v sizes
  sizes="$(volume_sizes || true)"
  if remove_big_volumes "$sizes"; then sizes="$(volume_sizes || true)"; fi
  free="$(free_gb)"
  total="$(printf '%s\n' "$sizes" | awk '$1 ~ /^pikko-ci-/ { t += $2 } END { printf "%d\n", t }')"
  echo "free: $free GB (wanted: $want GB); CI cache volumes: $total GB (at most $max GB)"
  [ "$free" -lt "$want" ] || [ "$total" -gt "$max" ] || return 0
  while { [ "$free" -lt "$want" ] || [ "$total" -gt "$max" ]; } && read -r t v; do
    # Over the cap only: the CI's own volumes go, not those of hand-started runs.
    if [ "$free" -ge "$want" ] && [[ "$v" != pikko-ci-* ]]; then continue; fi
    if docker volume rm "$v" >/dev/null 2>&1; then
      echo "removed $v (last used $(date -u -d "@$t" '+%F %H:%M') UTC)"
      free="$(free_gb)"
      total="$(ci_total_gb)"
    fi
  done < <(volumes_by_last_use)
  [ "$free" -ge "$want" ] || remove_old_images "$want"
  free="$(free_gb)"
  echo "free now: $free GB; CI cache volumes: $total GB"
}

cmd_stamp() {
  local p args=() v
  p="$(runner_prefix)"
  while read -r v; do args+=(-v "$v:/c/$v"); done < <(docker volume ls -q --filter name="^$p-")
  [ "${#args[@]}" -gt 0 ] || return 0
  docker run --rm --network none "${args[@]}" "$IMG" \
    sh -c "now=\$(date +%s); for d in /c/*; do echo \"\$now\" > \"\$d/$STAMP\"; done"
}

cmd_report() {
  echo "free: $(free_gb) GB"
  docker system df || true
  echo "--- volumes and their size"
  docker system df -v 2>/dev/null | sed -n '/^Local Volumes/,/^Build [Cc]ache/p' | grep -E '^VOLUME NAME|^pikko-' || true
  echo "--- CI cache volumes (last used, oldest first)"
  volumes_by_last_use | while read -r t v; do echo "$(date -u -d "@$t" '+%F %H:%M') $v"; done
}

case "${1:-}" in
  env) cmd_env ;;
  room) shift; cmd_room "$@" ;;
  stamp) cmd_stamp ;;
  report) cmd_report ;;
  *) echo "usage: tools/box-ci-cache.sh env | room [GB] | stamp | report" >&2; exit 2 ;;
esac
