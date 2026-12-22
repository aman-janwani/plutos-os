#!/usr/bin/env bash
# Session test: the ready-made web apps in the launcher (pikko-webapps'
# ready.rs), with their own desktop entries from desktop/apps/data.
# - Each one is an app the shell lists, by its name, and marked so the Apps
#   grid shows it under "From the web", never as built in.
# - Opening one runs `pikko-browser --web-app <id>` in a service of its own.
# - Removing one takes it out of the list and out of the dock with a hidden
#   entry in the person's own launchers folder; the installed entry stays,
#   and with the hidden one gone the app is back.
# - A website the person added is removed for good; somebody else's launcher
#   with a web app's name, and a built-in app, are refused and kept.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
trap rig_down EXIT

SCHEMA_DIR="$(mktemp -d /tmp/pikko-schemas.XXXXXX)"
glib-compile-schemas --strict --targetdir="$SCHEMA_DIR" "$PWD/desktop/session/data/schemas"
export GSETTINGS_SCHEMA_DIR="$SCHEMA_DIR"
export GSETTINGS_BACKEND=keyfile

shell_build
rig_up
export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
export XDG_DATA_HOME="$RIG_RUNTIME/data"
APPS="$XDG_DATA_HOME/applications"
SYSTEM="$RIG_RUNTIME/system"
mkdir -p "$XDG_CONFIG_HOME" "$APPS" "$SYSTEM/applications"

# The entries as the package installs them. GIO lists only an entry whose
# program is there, so a stand-in for the browser is on the path.
cp desktop/apps/data/org.pikkoos.WebApp.*.desktop desktop/apps/data/org.pikkoos.Notes.desktop "$SYSTEM/applications/"
BIN="$RIG_RUNTIME/bin"
mkdir -p "$BIN"
printf '#!/bin/sh\necho "$*" >>"%s"\n' "$RIG_RUNTIME/opened" >"$BIN/pikko-browser"
cp "$BIN/pikko-browser" "$BIN/pikko-app"
chmod +x "$BIN"/*
export PATH="$BIN:$PATH"
export XDG_DATA_DIRS="$SYSTEM:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
cat >"$APPS/pikko-web-maps.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Maps
Exec=pikko-browser "https://maps.example.com/"
Icon=pikko-web-letter
X-Pikko-WebApp=true
X-Pikko-WebUrl=https://maps.example.com/
EOF

GITHUB=org.pikkoos.WebApp.GitHub.desktop
gsettings set org.pikkoos.shell pinned-apps "['org.pikkoos.Notes.desktop', '$GITHUB']"

# systemd's user manager starts the apps (the mock runs them), with the apps'
# own socket.
rig_mock_systemd
ln -s "$(rig_real_display)" "$RIG_RUNTIME/wayland-1"
rig_mock_systemd_units
gdbus call --session -d org.freedesktop.systemd1 -o /org/freedesktop/systemd1 \
  -m org.freedesktop.DBus.Mock.AddProperty org.freedesktop.systemd1.Manager \
  Environment "<['HOME=$HOME', 'PATH=$PATH', 'WAYLAND_DISPLAY=wayland-1']>" >/dev/null
shell_start

as_grid() { shell_call_as apps_grid "{\"id\":1,\"body\":$1}"; }
# The names the shell lists, of the entries this test installed.
names() {
  json_get "$(shell_call_as dock '{"id":2,"body":{"call":"apps_list"}}')" \
    '",".join(a["name"] for a in j["ok"] if "WebApp" in a["desktop_id"] or "pikko-web-" in a["desktop_id"])'
}
remove() { json_get "$(as_grid "{\"call\":\"apps_remove\",\"args\":{\"id\":\"$1\"}}")" 'j.get("err")'; }

ALL="GitHub,Gmail,Google Calendar,Google Drive,Maps,Wikipedia,YouTube"
rig_assert_eq "$(names)" "$ALL" "every web app is in the list"

# Opened from the grid: the browser, told which app, in the app's own service.
reply="$(as_grid "{\"call\":\"apps_launch\",\"args\":{\"desktop_id\":\"$GITHUB\"}}")"
rig_assert_eq "$(json_get "$reply" 'j.get("err")')" None "GitHub opens"
rig_wait 'grep -q "StartTransientUnit \"app-pikko-org.pikkoos.WebApp.GitHub@[0-9a-f]\{8\}.service\"" "$RIG_SYSTEMD_CALLS"' 10 ||
  { cat "$RIG_SYSTEMD_CALLS" >&2; rig_assert_eq "no unit" "app-pikko-org.pikkoos.WebApp.GitHub@*.service" "GitHub gets its own service"; }
rig_wait '[ -s "$RIG_RUNTIME/opened" ]' 10 || true
rig_assert_eq "$(cat "$RIG_RUNTIME/opened" 2>/dev/null)" "--web-app github" "what the browser is told"

# Only the grid removes, and only what it lists; a built-in app stays.
reply="$(shell_call_as dock "{\"id\":3,\"body\":{\"call\":\"apps_remove\",\"args\":{\"id\":\"$GITHUB\"}}}")"
[ "$(json_get "$reply" 'j.get("err") is not None')" = True ] || rig_assert_eq "$reply" "an error" "the dock can't remove an app"
rig_assert_eq "$(remove org.pikkoos.Notes.desktop)" "Built-in apps can't be removed." "a built-in app"
rig_assert_eq "$(remove ../../evil.desktop)" "That isn't in the list any more. Look again." "an app the grid never listed"

# Removed: out of the list and the dock, the installed entry untouched.
rig_assert_eq "$(remove "$GITHUB")" None "GitHub is removed"
rig_wait '[ "$(names)" = "Gmail,Google Calendar,Google Drive,Maps,Wikipedia,YouTube" ]' 15 ||
  rig_assert_eq "$(names)" "(no GitHub)" "GitHub is out of the list"
rig_assert_eq "$(gsettings get org.pikkoos.shell pinned-apps)" "['org.pikkoos.Notes.desktop']" "GitHub left the dock"
grep -qx 'Hidden=true' "$APPS/$GITHUB" || rig_assert_eq "missing" "Hidden=true" "a hidden entry stands in"
cmp "desktop/apps/data/$GITHUB" "$SYSTEM/applications/$GITHUB"
rig_assert_eq "$(remove "$GITHUB")" "That isn't in the list any more. Look again." "it can't be removed twice"

# The App store puts it back by deleting the hidden entry.
rm "$APPS/$GITHUB"
rig_wait '[ "$(names)" = "$ALL" ]' 15 || rig_assert_eq "$(names)" "$ALL" "GitHub is back"

# A website the person added is deleted.
rig_assert_eq "$(remove pikko-web-maps.desktop)" None "Maps is removed"
[ ! -e "$APPS/pikko-web-maps.desktop" ] || rig_assert_eq "still there" "gone" "the added website's launcher"

# Somebody else's launcher with a web app's name is left alone.
sed 's/^Name=.*/Name=Mine/' "desktop/apps/data/org.pikkoos.WebApp.Gmail.desktop" >"$APPS/org.pikkoos.WebApp.Gmail.desktop"
rig_wait '[[ "$(names)" == *Mine* ]]' 15 || rig_assert_eq "$(names)" "with Mine" "the other launcher is listed"
rig_assert_eq "$(remove org.pikkoos.WebApp.Gmail.desktop)" "Plutos didn't make that one, so I left it alone." "somebody else's launcher"
grep -qx 'Name=Mine' "$APPS/org.pikkoos.WebApp.Gmail.desktop"

echo "t_web_apps ok"
