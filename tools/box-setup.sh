#!/usr/bin/env bash
# Setup of an Ubuntu (or Pikko OS) computer as Pikko's test box (see tools/box-run.sh).
# Run it ON that computer as yourself, or from the Mac (below); it asks for the box password once, for sudo:
#
#   bash box-setup.sh                  set up (safe to run again)
#   bash box-setup.sh --remove-runner  take the GitHub runner off again
#
# Set up: the SSH server, Docker, QEMU/KVM with UEFI firmware and rsync; you in the
# docker and kvm groups; SSH password sign-in turned off once a key is in place;
# ~/pikko-box, where test runs go.
#
# The GitHub runner (temporary, until the system is stable): when the Mac has put a
# registration token in ~/pikko-box/.runner-token over SSH (it is never typed or
# shown), this computer is registered as a runner for plutos-operating-system/plutos-os, labelled
# pikko-box. On GitHub the Hetzner computer's runners also carry hetzner, which
# ci.yml's unit jobs ask for, and one of them (the third) remote, which
# remote-test.yml (started by hand, tools/remote-test.sh) asks for, so remote
# tests never hold more than one slot there. The home PC's runners carry
# integration and remote instead (set
# on GitHub, and pikko-box comes off them; PIKKO_RUNNER_LABELS=integration
# when registering them again): they run only ci.yml's full runs, on pushes to
# release/** and integration-*. There are PIKKO_RUNNERS of them on a computer (3 by
# default), so three runs can go at once; each test container may use 9 GB. They
# run as one system
# user, pikko-runner (home /opt/pikko-runner), not as you, so it cannot read your
# files; it is in the docker and kvm groups, which amounts to administrator rights
# here, so only trusted workflows may use it (the repository requires approval for
# every outside contributor's workflows). --remove-runner stops it, removes its
# service, user and files; the Mac then deletes its registration on GitHub.
set -euo pipefail

RUNNER_USER=pikko-runner
RUNNER_HOME=/opt/pikko-runner
RUNNER_DIR="$RUNNER_HOME/runner"
# How many runners this computer has. The first keeps the folder and name it
# always had, so a computer set up before keeps its registration.
RUNNERS="${PIKKO_RUNNERS:-3}"
case "$RUNNERS" in [1-9]) ;; *) echo "box-setup: PIKKO_RUNNERS must be 1 to 9." >&2; exit 2 ;; esac
runner_dir() { if [ "$1" = 1 ]; then echo "$RUNNER_DIR"; else echo "$RUNNER_DIR-$1"; fi; }
runner_name() { if [ "$1" = 1 ]; then echo "$(hostname)-pikko-box"; else echo "$(hostname)-pikko-box-$1"; fi; }
TOKEN_FILE="$HOME/pikko-box/.runner-token"

# From the Mac: the same commands, done on the box over SSH (Host pikko-box, or
# PIKKO_BOX). A fresh runner token goes straight from GitHub (gh) to the box, this
# script is copied there, and it runs there; you type the box's password for sudo.
#   bash tools/box-setup.sh                  (on the Mac: SSH, Docker, KVM; no runner)
#   bash tools/box-setup.sh --runner         (on the Mac: also the GitHub runner)
#   bash tools/box-setup.sh --remove-runner  (on the Mac: removes it, and its registration)
if [ "$(uname -s)" = Darwin ]; then
  BOX="${PIKKO_BOX:-pikko-box}"
  REPO=plutos-operating-system/plutos-os
  ssh -o BatchMode=yes -o ConnectTimeout=10 "$BOX" true ||
    { echo "box-setup: can't reach $BOX over SSH with the Mac's key (run ssh-copy-id $BOX first)." >&2; exit 3; }
  # The runner only on request (--runner); a plain run sets up SSH and Docker only.
  if [ "${1:-}" = "--runner" ]; then
    echo "==> Mac: a fresh runner token to $BOX (never shown)"
    gh api -X POST "repos/$REPO/actions/runners/registration-token" --jq .token |
      ssh "$BOX" 'umask 077; mkdir -p ~/pikko-box && cat > ~/pikko-box/.runner-token'
  fi
  echo "==> Mac: copy this script to $BOX and run it there"
  scp -q "$0" "$BOX:box-setup.sh"
  status=0
  ssh -t "$BOX" "bash ~/box-setup.sh $*" || status=$?
  if [ "$status" = 0 ] && [ "${1:-}" = "--remove-runner" ]; then
    echo "==> Mac: delete the runner's registration on GitHub"
    for id in $(gh api "repos/$REPO/actions/runners" --jq '.runners[] | select(.labels[].name == "pikko-box") | .id' | sort -u); do
      gh api -X DELETE "repos/$REPO/actions/runners/$id" && echo "    removed runner $id"
    done
  elif [ "$status" = 0 ]; then
    echo "==> Mac: runners on GitHub"
    gh api "repos/$REPO/actions/runners" --jq '.runners[] | "    \(.name): \(.status)"'
  fi
  exit "$status"
fi

[ "$(id -u)" -ne 0 ] || { echo "box-setup: run it as yourself, not root (it uses sudo where needed)." >&2; exit 2; }
# Ubuntu itself, or Pikko OS (ID=pikko, ID_LIKE=ubuntu).
grep -Eq '^ID=ubuntu|^ID_LIKE=.*ubuntu' /etc/os-release || { echo "box-setup: this is for Ubuntu or Plutos OS." >&2; exit 2; }

# The runner's folder is closed to everyone else (you too), so work in it through
# sudo: in_runner DIR USER COMMAND... runs COMMAND in DIR as USER.
in_runner() {
  local dir="$1" user="$2"; shift 2
  # shellcheck disable=SC2016 # expanded by the inner shell
  sudo -u "$user" bash -c 'cd "$1" && shift && exec "$@"' _ "$dir" "$@"
}

remove_runner() {
  echo "==> Remove the GitHub runners"
  local dir
  # Every runner folder there is, however many were set up.
  for dir in $(sudo find "$RUNNER_HOME" -maxdepth 1 -type d -name 'runner*' 2>/dev/null); do
    if sudo test -f "$dir/svc.sh"; then
      in_runner "$dir" root ./svc.sh stop >/dev/null 2>&1 || true
      in_runner "$dir" root ./svc.sh uninstall >/dev/null 2>&1 || true
    fi
  done
  if id "$RUNNER_USER" >/dev/null 2>&1; then
    sudo pkill -u "$RUNNER_USER" 2>/dev/null || true
    sudo userdel "$RUNNER_USER"
  fi
  sudo rm -rf "$RUNNER_HOME"
  rm -f "$TOKEN_FILE"
  echo "Runners removed from this computer. (Its registration on GitHub is deleted from the Mac.)"
}

if [ "${1:-}" = "--remove-runner" ]; then
  remove_runner
  exit 0
fi
[ $# -eq 0 ] || [ "$1" = "--runner" ] || { echo "usage: bash box-setup.sh [--runner | --remove-runner]" >&2; exit 2; }
[ "$(uname -m)" = x86_64 ] || echo "box-setup: note: not x86_64; ISO tests will be emulated and slow." >&2

echo "==> Packages (SSH server, Docker, QEMU/KVM, UEFI firmware, rsync)"
# Automatic updates or a first-boot driver install may hold apt's lock: wait for
# it (up to 20 minutes) instead of failing with "Could not get lock".
WAIT=(-o DPkg::Lock::Timeout=1200)
echo "    (if updates are installing in the background, this waits for them)"
sudo apt-get "${WAIT[@]}" update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get "${WAIT[@]}" install -y -qq \
  openssh-server docker.io docker-buildx qemu-system-x86 qemu-utils ovmf rsync git curl

echo "==> Groups: docker (run containers), kvm (fast VMs). Takes effect at the next sign-in."
sudo usermod -aG docker,kvm "$USER"

echo "==> Services"
sudo systemctl enable --now ssh docker

mkdir -p "$HOME/pikko-box" "$HOME/.ssh"
chmod 700 "$HOME/.ssh" "$HOME/pikko-box"
touch "$HOME/.ssh/authorized_keys"
chmod 600 "$HOME/.ssh/authorized_keys"

# Key-only SSH, but only once a key is there (else this would lock the Mac out
# before ssh-copy-id has run).
if [ -s "$HOME/.ssh/authorized_keys" ]; then
  echo "==> SSH: keys only (password sign-in off)"
  printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin no\n' |
    sudo tee /etc/ssh/sshd_config.d/50-pikko-box.conf >/dev/null
  sudo systemctl reload ssh
else
  echo "==> SSH: password sign-in stays on until the Mac's key is added; run this script again after ssh-copy-id."
fi

setup_runner() {
  local token release version sum tarball tmp n dir name
  # The token stays in its file until every runner is registered, so a failed run
  # can simply be run again (it expires an hour after the Mac sent it). One token
  # registers any number of runners.
  token="$(cat "$TOKEN_FILE")"

  echo "==> GitHub runners: user $RUNNER_USER (docker, kvm)"
  if ! id "$RUNNER_USER" >/dev/null 2>&1; then
    sudo useradd --system --create-home --home-dir "$RUNNER_HOME" --shell /usr/sbin/nologin "$RUNNER_USER"
  fi
  sudo usermod -aG docker,kvm "$RUNNER_USER"
  sudo chmod 750 "$RUNNER_HOME"

  tmp=""
  for n in $(seq 1 "$RUNNERS"); do
    dir="$(runner_dir "$n")"
    if ! sudo test -x "$dir/config.sh"; then
      if [ -z "$tmp" ]; then
        echo "==> GitHub runner: download (latest release, checksum checked)"
        release="$(curl -fsSL https://api.github.com/repos/actions/runner/releases/latest)"
        version="$(printf '%s' "$release" | sed -n 's/.*"tag_name": *"v\([0-9.]*\)".*/\1/p' | head -1)"
        sum="$(printf '%s' "$release" | tr -d '\n' | sed -n 's/.*BEGIN SHA linux-x64 -->\([0-9a-f]\{64\}\)<!-- END SHA linux-x64.*/\1/p')"
        [ -n "$version" ] && [ -n "$sum" ] || { echo "box-setup: could not read the runner release." >&2; exit 1; }
        tarball="actions-runner-linux-x64-$version.tar.gz"
        tmp="$(mktemp -d)"
        curl -fsSL -o "$tmp/$tarball" "https://github.com/actions/runner/releases/download/v$version/$tarball"
        echo "$sum  $tmp/$tarball" | sha256sum -c --quiet
        chmod 755 "$tmp"
        chmod 644 "$tmp/$tarball"
      fi
      sudo -u "$RUNNER_USER" mkdir -p "$dir"
      sudo -u "$RUNNER_USER" tar -xzf "$tmp/$tarball" -C "$dir"
    fi
  done
  [ -z "$tmp" ] || rm -rf "$tmp"
  # The runner's own dependency installer uses apt without waiting for its lock
  # (background updates); wait here first, and don't stop if it still complains:
  # config.sh below says plainly if a library is really missing.
  sudo apt-get "${WAIT[@]}" install -y -qq libicu-dev libkrb5-3 zlib1g >/dev/null 2>&1 || true
  sudo "$RUNNER_DIR/bin/installdependencies.sh" >/dev/null 2>&1 ||
    echo "    (the runner's dependency check complained; carrying on)"

  for n in $(seq 1 "$RUNNERS"); do
    dir="$(runner_dir "$n")"
    name="$(runner_name "$n")"
    # A runner that is already registered is left alone, so a run in progress
    # on it isn't cut off.
    if sudo test -f "$dir/.runner"; then
      echo "==> GitHub runner $name: already registered"
    else
      echo "==> GitHub runner $name: register (label ${PIKKO_RUNNER_LABELS:-pikko-box})"
      in_runner "$dir" "$RUNNER_USER" ./config.sh --unattended --replace \
        --url https://github.com/plutos-operating-system/plutos-os --token "$token" \
        --name "$name" --labels "${PIKKO_RUNNER_LABELS:-pikko-box}" --work _work >/dev/null
    fi
    sudo test -f "$dir/.service" || in_runner "$dir" root ./svc.sh install "$RUNNER_USER" >/dev/null
    in_runner "$dir" root ./svc.sh start >/dev/null 2>&1 || true
  done
  token=""
  rm -f "$TOKEN_FILE"
  echo "    $RUNNERS runners registered and running as $RUNNER_USER (they start at boot)."
  echo "    Remove them later with: bash box-setup.sh --remove-runner"
}

if [ -s "$TOKEN_FILE" ]; then
  setup_runner
elif sudo test -f "$RUNNER_DIR/.runner"; then
  echo "==> GitHub runners: already registered (more with: bash tools/box-setup.sh --runner from the Mac; remove them with --remove-runner)"
else
  echo "==> GitHub runner: none (from the Mac, bash tools/box-setup.sh --runner adds one)"
fi

if [ -e /dev/kvm ]; then echo "KVM: usable"; else echo "KVM: NOT usable (turn on virtualisation (VT-x) in the BIOS setup)"; fi
echo
echo "Done. This computer's name on the network: $(hostname).local   Your user name: $(id -un)"
echo "Sign out and back in (or reboot) so the docker and kvm groups apply."
