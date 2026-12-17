#!/usr/bin/env bash
# Plutos Browser's AppArmor profile, live (Task 45a, Step 5). Ubuntu limits
# unprivileged user namespaces, which WebKit's sandbox (bubblewrap) needs;
# pikko-apps ships /etc/apparmor.d/pikko-browser (userns for
# /usr/bin/pikko-browser only) and loads it in its postinst.
#   before_profile_sandbox_off   the limit on, no profile: --doctor says off (exit 3)
#   install_loads_profile        apt install pikko-apps: the kernel lists pikko-browser
#   after_profile_sandbox_on     --doctor says on: own pid namespace, Seccomp 2 (exit 0)
#   remove_unloads_profile       apt remove pikko-apps: the kernel no longer lists it
#
# It loads a profile into the running kernel and sets the userns sysctl, so it
# runs ONLY on GitHub's throwaway runners (a fresh VM per job), never on a
# person's computer:
#   tools/remote-test.sh --runner ubuntu-24.04 -- 'bash desktop/docker/browser-apparmor-test.sh'
# It builds desktop/docker/apps-package.Dockerfile (image pikko-apps-pkg) unless
# that image exists, and copies the debs to test-artifacts/debs.
# Inside a privileged throwaway container (Ubuntu 26.04, the debs' own
# release) the doctor runs as an ordinary user under a headless labwc.
set -euo pipefail

fail() {
  echo "FAIL: $*"
  exit 1
}

# ---------------------------------------------------------------- inside
if [ "${1:-}" = --inside ]; then
  phase="$2"
  case "$phase" in
  setup)
    export DEBIAN_FRONTEND=noninteractive
    [ -d /sys/kernel/security/apparmor ] || mount -t securityfs securityfs /sys/kernel/security
    [ -f /sys/kernel/security/apparmor/profiles ] || fail "no AppArmor in this kernel"
    apt-get update -qq >/dev/null
    # The browser's own runtime (pikko-apps' Depends that it uses), a
    # headless compositor and a session bus. Not pikko-apps itself yet.
    apt-get install -y -qq --no-install-recommends labwc dbus-daemon dbus-bin apparmor \
      libwebkitgtk-6.0-4 gstreamer1.0-plugins-base gstreamer1.0-plugins-good >/tmp/setup.log 2>&1 || {
      tail -n 40 /tmp/setup.log
      fail "setup"
    }
    useradd -m -s /bin/bash tester
    # The same binary, outside /usr/bin, so no profile can attach to it.
    mkdir -p /opt/before
    dpkg-deb -x /debs/pikko-apps_*.deb /tmp/apps
    cp /tmp/apps/usr/bin/pikko-browser /opt/before/pikko-browser
    cat >/tmp/doctor-as-tester.sh <<'EOF'
#!/bin/sh
# $1: the pikko-browser to run. A headless labwc and a session bus of its own.
XDG_RUNTIME_DIR="$(mktemp -d)"
chmod 700 "$XDG_RUNTIME_DIR"
export XDG_RUNTIME_DIR WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 GDK_BACKEND=wayland
exec dbus-run-session -- sh -c '
  labwc >"$XDG_RUNTIME_DIR/labwc.log" 2>&1 &
  L=$!
  i=0
  while [ ! -S "$XDG_RUNTIME_DIR/wayland-0" ] && [ "$i" -lt 100 ]; do sleep 0.1; i=$((i + 1)); done
  export WAYLAND_DISPLAY=wayland-0
  rc=0
  "$0" --doctor --json 2>"$XDG_RUNTIME_DIR/doctor.err" || rc=$?
  kill "$L" 2>/dev/null
  echo "exit=$rc"
  [ "$rc" = 0 ] || [ "$rc" = 3 ] || cat "$XDG_RUNTIME_DIR/doctor.err" "$XDG_RUNTIME_DIR/labwc.log" >&2
' "$1"
EOF
    chmod 755 /tmp/doctor-as-tester.sh
    echo "setup OK"
    ;;
  doctor) # BINARY
    runuser -u tester -- env HOME=/home/tester /tmp/doctor-as-tester.sh "$3"
    ;;
  install)
    apt-get install -y -qq /debs/pikko_*.deb /debs/pikko-desktop_*.deb /debs/pikko-apps_*.deb >/tmp/install.log 2>&1 || {
      tail -n 40 /tmp/install.log
      fail "install pikko-apps"
    }
    grep -i apparmor /tmp/install.log || true
    ;;
  loaded)
    grep '^pikko-browser ' /sys/kernel/security/apparmor/profiles || true
    ;;
  remove)
    apt-get remove -y -qq pikko-apps >/tmp/remove.log 2>&1 || {
      tail -n 40 /tmp/remove.log
      fail "remove pikko-apps"
    }
    ;;
  *) fail "unknown phase $phase" ;;
  esac
  exit 0
fi

# ---------------------------------------------------------------- host
cd "$(dirname "$0")/../.."
if [ "${GITHUB_ACTIONS:-}" != true ] || [ "${RUNNER_ENVIRONMENT:-}" != github-hosted ]; then
  echo "refused: this loads an AppArmor profile into the running kernel; it runs only on GitHub's throwaway runners" >&2
  exit 2
fi
grep PRETTY_NAME /etc/os-release
# As a stock install has it (the workflow lifts it for the rig).
sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=1
echo "userns-restrict=$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns)"
[ "$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns)" = 1 ] || fail "could not turn the userns limit on"
! sudo aa-status 2>/dev/null | grep -q pikko-browser || fail "a pikko-browser profile is loaded before the test"

docker image inspect pikko-apps-pkg >/dev/null 2>&1 ||
  docker build -f desktop/docker/apps-package.Dockerfile -t pikko-apps-pkg .
mkdir -p test-artifacts/debs
id="$(docker create pikko-apps-pkg)"
docker cp "$id:/debs/." test-artifacts/debs/
docker rm "$id" >/dev/null

C=pikko-browser-apparmor
docker rm -f "$C" >/dev/null 2>&1 || true
trap 'docker rm -f "$C" >/dev/null 2>&1 || true' EXIT
docker run -d --privileged --name "$C" -v "$PWD:/src:ro" pikko-apps-pkg sleep infinity >/dev/null
inside() { docker exec "$C" bash /src/desktop/docker/browser-apparmor-test.sh --inside "$@"; }
inside setup

# before_profile_sandbox_off
out="$(inside doctor /opt/before/pikko-browser)"
echo "$out"
grep -q '"sandbox":"off"' <<<"$out" || fail "before_profile_sandbox_off: the sandbox is not off without the profile"
grep -qx 'exit=3' <<<"$out" || fail "before_profile_sandbox_off: --doctor did not exit 3"
echo "PASS before_profile_sandbox_off"

# install_loads_profile
inside install
sudo aa-status | grep pikko || fail "install_loads_profile: aa-status does not list pikko-browser"
[ -n "$(inside loaded)" ] || fail "install_loads_profile: the kernel does not list pikko-browser"
echo "PASS install_loads_profile"

# after_profile_sandbox_on
out="$(inside doctor /usr/bin/pikko-browser)"
echo "$out"
grep -q '"sandbox":"on"' <<<"$out" || fail "after_profile_sandbox_on: the sandbox is not on"
grep -q '"own_pid_namespace":true' <<<"$out" || fail "after_profile_sandbox_on: no pid namespace of its own"
grep -q '"seccomp":2' <<<"$out" || fail "after_profile_sandbox_on: not Seccomp 2"
grep -Eq '"web_process":[0-9]+' <<<"$out" || fail "after_profile_sandbox_on: no web process"
grep -qx 'exit=0' <<<"$out" || fail "after_profile_sandbox_on: --doctor did not exit 0"
echo "PASS after_profile_sandbox_on"

# remove_unloads_profile
inside remove
[ -z "$(inside loaded)" ] || fail "remove_unloads_profile: the kernel still lists pikko-browser"
! sudo aa-status | grep -q pikko-browser || fail "remove_unloads_profile: aa-status still lists pikko-browser"
echo "PASS remove_unloads_profile"

echo "BROWSER APPARMOR TEST OK"
