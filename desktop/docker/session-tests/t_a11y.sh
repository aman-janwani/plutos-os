#!/usr/bin/env bash
# Session test: the accessibility pass (Task 31, design 9.2.16), with
# labwc's shipped bindings (their pikko-shellctl is the one just built).
# - Every surface opens in turn (menu bar, dock, desktop icons, control
#   centre, notification history, command bar, banners, OSD, Bin window,
#   wallpaper picker, the power question, the first-plug card), and
#   atspi_check.py passes on pikko-shell's AT-SPI tree each time: no
#   focusable node without a name or with a role a screen reader can't use.
# - The control centre's Sound slider shows its value through AT-SPI, and
#   the value it shows follows a key press.
# - GNOME's settings reach every surface live: high-contrast sets
#   data-hc on every page, enable-animations off sets data-reduce-motion,
#   and text-scaling-factor 1.5 makes GTK's font DPI 1.5 × 96 (native
#   surfaces, such as the desktop icons' labels, grow) while every page's
#   root font is 24 px with WebKit's own zoom undone (the page's CSS px are
#   the window's px: its text is scaled once, by the page).
# - Fix round 1: the command bar's field is a combo box (expanded, its
#   picked result selected); Super+Shift+D holds through a relist (Delete)
#   and gives the keyboard back on a click off the icons or an approval
#   card; the icons' labels follow high contrast; Super+P gives the
#   first-plug card the keyboard (nothing without a card), Esc closes it.
# - Keyboard only: Super+Shift+D puts the keyboard in the desktop icons
#   (Home focused, Down moves); Esc gives it back to the app being typed
#   into, and so does a second Super+Shift+D. Super+M, Enter, Down to
#   Restart, Enter asks "Restart now?" with the keyboard in the question;
#   Esc cancels it and the keyboard is back with the app. Each "back with
#   the app" is one key typed once.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=shell.sh
. desktop/docker/session-tests/shell.sh
trap 'rig_down; kill ${EDITOR_PID:-} 2>/dev/null || true' EXIT

CHECK="$PWD/desktop/docker/rig/atspi_check.py"
SCHEMA_DIR="$(mktemp -d /tmp/pikko-schemas.XXXXXX)"
glib-compile-schemas --strict --targetdir="$SCHEMA_DIR" "$PWD/desktop/session/data/schemas"
export GSETTINGS_SCHEMA_DIR="$SCHEMA_DIR"
export GSETTINGS_BACKEND=keyfile

shell_build
SHELLCTL="$PWD/desktop/target/debug/pikko-shellctl"
cargo build -q --manifest-path desktop/Cargo.toml -p rig-probe --bin rig-click
CLICK="$PWD/desktop/target/debug/rig-click"

LABWC_DIR="$(mktemp -d /tmp/pikko-labwc.XXXXXX)"
cp -R "$PWD/desktop/session/data/labwc/." "$LABWC_DIR/"
grep -q '<keybind key="W-S-d"><action name="Execute" command="/usr/bin/pikko-shellctl focus-desktop" /></keybind>' \
  "$LABWC_DIR/rc.xml" || rig_assert_eq "missing" "W-S-d focus-desktop" "the shipped Super+Shift+D binding"
grep -q '<keybind key="W-p"><action name="Execute" command="/usr/bin/pikko-shellctl focus-card" /></keybind>' \
  "$LABWC_DIR/rc.xml" || rig_assert_eq "missing" "W-p focus-card" "the shipped Super+P binding"
sed -i "s#command=\"/usr/bin/pikko-shellctl #command=\"$SHELLCTL #" "$LABWC_DIR/rc.xml" "$LABWC_DIR/menu.xml"
rig_up --labwc-config "$LABWC_DIR"
# A home of the test's own (after the build: cargo keeps the real one),
# with one file on the desktop.
export HOME="$RIG_RUNTIME/home"
mkdir -p "$HOME/Desktop"
: >"$HOME/Desktop/note.txt"
export XDG_CONFIG_HOME="$RIG_RUNTIME/config"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"
# wpctl and pw-dump stand-ins (the control centre and the OSD read them).
export PIKKO_TEST_AUDIO_BIN="$PWD/desktop/docker/rig/audio"
export RIG_OUT
: >"$RIG_OUT/wpctl.calls"
rm -f "$RIG_OUT/wpctl.volume" "$RIG_OUT/wpctl.muted"
rig_mock_start_file "$PWD/desktop/docker/rig/logind_mock.py" org.freedesktop.login1

# The dock is checked here as it is when it is shown (it hides itself by
# default, and a hidden dock is out of the accessibility tree on purpose).
gsettings set org.pikkoos.appearance dock-autohide false
PIKKO_TEST_NO_WALLPAPER=0 PIKKO_TEST_NO_MENUBAR=0 PIKKO_TEST_NO_DOCK=0 PIKKO_TEST_NO_DISPLAYS=0 shell_start

visible() { shell_json 'sorted(x["kind"] for x in s["surfaces"] if x["visible"])'; }
shows() { visible | grep -q "'$1'"; }
expect_shown() { # KIND WHAT
  rig_wait "shows $1" 30 || {
    shell_state >&2 || true
    rig_assert_eq "$(visible)" "… '$1' …" "$2"
  }
}
expect_gone() { # KIND WHAT
  rig_wait "! shows $1" 15 || rig_assert_eq "$(visible)" "no '$1'" "$2"
}
check() { # WHAT [ROLE:NAME…]: atspi_check passes, retried while the tree settles
  local what="$1" req=() r
  shift
  for r in "$@"; do req+=(--require "$r"); done
  if ! rig_wait "python3 '$CHECK' ${req[*]@Q}" 30; then
    python3 "$CHECK" "${req[@]}" || true
    rig_assert_eq "fails" "passes" "atspi_check: $what"
  fi
}
probe() { shell_test A11yProbe; }
probe_get() { json_get "$(probe)" "$1"; }

# The editor the keyboard goes back to (testapp --record).
TYPED="$RIG_RUNTIME/typed.txt"
python3 desktop/docker/rig/testapp.py --record "$TYPED" "Editor" >"$RIG_OUT/editor.log" 2>&1 &
EDITOR_PID=$!
typed() { cat "$TYPED" 2>/dev/null || true; }
rig_wait '[ "$(shell_json "[t[\"activated\"] for t in s[\"toplevels\"]]")" = "[True]" ]' 20 ||
  rig_assert_eq "$(shell_json 's["toplevels"]')" "the editor, activated" "the editor has the keyboard"
# Typed until the editor shows it (it may still be coming up).
rig_wait 'rig_type a; sleep 0.5; [ -n "$(typed)" ]' 30 || {
  shell_state >&2 || true
  cat "$RIG_OUT/editor.log" >&2 || true
  rig_atspi_dump | python3 -c 'import json,sys
def w(n,d=0):
    print("  "*d+n["role"]+":"+n["name"])
    for c in n.get("children",[]):
        if d<4: w(c,d+1)
w(json.load(sys.stdin))' >&2 || true
  rig_assert_eq "$(typed)" "a" "typing reaches the editor"
}
# The keyboard is back with the editor: CHAR typed once, after the
# compositor has had time to move it (no retyping: a key that lands on a
# surface instead is lost, and this fails).
keyboard_back() { # CHAR WHAT
  sleep 1
  rig_type "$1"
  rig_wait "[ \"\$(typed | tail -c 1)\" = $1 ]" 5 || rig_assert_eq "$(typed)" "…$1" "$2"
}

# ------------------------------------------------ menu bar, dock, icons
expect_shown menu_bar "the menu bar"
expect_shown dock "the dock"
check "menu bar, dock and desktop icons" \
  "combo box:Plutos menu" "entry:Ask the computer" "push button:Home" "push button:Bin"

# -------------------------------------------- desktop icons, keyboard
icons_focus() {
  python3 - <<'PY'
import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi


def walk(n, inside, depth):
    name = n.get_name() or ""
    inside = inside or (n.get_role() == Atspi.Role.APPLICATION and name == "pikko-shell")
    if inside and n.get_state_set().contains(Atspi.StateType.FOCUSED) and n.get_role() == Atspi.Role.PUSH_BUTTON:
        print(name)
    if depth < 40:
        for i in range(n.get_child_count()):
            c = n.get_child_at_index(i)
            if c is not None:
                walk(c, inside, depth + 1)


walk(Atspi.get_desktop(0), False, 0)
PY
}
focus_is() { # NAME WHAT
  rig_wait "[ \"\$(icons_focus)\" = $(printf %q "$1") ]" 10 || rig_assert_eq "$(icons_focus)" "$1" "$2"
}
rig_key super+shift+d
focus_is "Home" "Super+Shift+D puts the keyboard on the first desktop icon"
rig_key Down
focus_is "Wallpaper" "Down moves to the next icon (the rig has no Downloads folder)"
rig_key Escape
keyboard_back b "Esc gives the keyboard back from the desktop icons"
rig_key super+shift+d
focus_is "Home" "Super+Shift+D again"
rig_key super+shift+d
keyboard_back c "a second Super+Shift+D gives the keyboard back"

# Held through a relist (Delete moves a file to the Bin): the surface
# still takes every click, so a click off the icons gives it back.
engaged() { probe_get 'j["icons_engaged"]'; }
shell_names() {
  rig_atspi_dump | python3 -c '
import json, sys

def walk(n, inside):
    inside = inside or (n["role"] == "application" and n["name"] == "pikko-shell")
    if inside and n["name"]:
        yield n["role"] + ":" + n["name"]
    for c in n.get("children", []):
        yield from walk(c, inside)

print("\n".join(walk(json.load(sys.stdin), False)))'
}
rig_key super+shift+d
focus_is "Home" "Super+Shift+D"
for _ in 1 2 3; do rig_key Down; done
focus_is "note.txt" "Down to the desktop's file"
rig_key Delete
rig_wait 'shell_names | grep -qx "label:Move note.txt to the Bin?"' 10 ||
  rig_assert_eq "$(shell_names | grep Move || true)" "label:Move note.txt to the Bin?" "Delete asks first"
rig_key Return
rig_wait '[ ! -e "$HOME/Desktop/note.txt" ] && shell_names | grep -qx "button:Bin (1)"' 10 ||
  rig_assert_eq "$(ls "$HOME/Desktop")" "" "Enter moves it to the Bin and the icons are listed again"
rig_assert_eq "$(engaged)" True "the icons still hold the keyboard after the relist"
"$CLICK" 720 450
rig_wait '[ "$(engaged)" = False ]' 10 || rig_assert_eq "$(engaged)" False "a click off the icons gives the keyboard back"
keyboard_back f "after the click off the icons, the keyboard is back with the editor"

# An approval arriving on the dock puts the desktop back under the
# windows: it never hides a question waiting for an answer.
rig_key super+shift+d
focus_is "Home" "Super+Shift+D"
shell_test ShowCard '{"kind":"needs_approval","id":"6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d","summary":"Free up 22 GB?","details":["Browser cache, 6.1 GB"],"not_run":[],"approve_label":"Free up 22 GB","place":"device"}'
rig_wait '[ "$(engaged)" = False ]' 10 || rig_assert_eq "$(engaged)" False "an approval card gives the keyboard back"
keyboard_back g "after the approval card, the keyboard is back with the editor"

# --------------------------------------- live settings: text scale etc.
rig_assert_eq "$(probe_get 'j["xft_dpi"]')" 98304 "GTK's font DPI at scale 1"
rig_assert_eq "$(probe_get 'sorted(set(float(v["font_px"]) for v in j["views"]))')" "[16.0]" "every page's root font at scale 1"
label_px="$(probe_get 'j["icon_label_px"]')"
gsettings set org.gnome.desktop.interface text-scaling-factor 1.5
rig_wait '[ "$(probe_get "j[\"xft_dpi\"]")" = 147456 ]' 10 ||
  rig_assert_eq "$(probe_get 'j["xft_dpi"]')" 147456 "text-scaling-factor 1.5 reaches GTK live"
rig_wait '[ "$(probe_get "sorted(set(float(v[\"font_px\"]) for v in j[\"views\"]))")" = "[24.0]" ]' 10 ||
  rig_assert_eq "$(probe)" "every root font 24 px" "text-scaling-factor 1.5 reaches every page"
rig_assert_eq "$(probe_get 'all(abs(v["inner_width"] - v["width"]) < 1 for v in j["views"] if v["visible"])')" True \
  "WebKit's own zoom is undone: a page's CSS px are its window's px (text scaled once)"
rig_wait '[ "$(probe_get "j[\"icon_label_px\"] > '"$label_px"'")" = True ]' 10 ||
  rig_assert_eq "$(probe_get 'j["icon_label_px"]')" "> $label_px" "the desktop icons' labels grow"
gsettings set org.gnome.desktop.interface text-scaling-factor 1.0
rig_wait '[ "$(probe_get "sorted(set(float(v[\"font_px\"]) for v in j[\"views\"]))")" = "[16.0]" ]' 10 ||
  rig_assert_eq "$(probe)" "every root font 16 px" "and back"
rig_assert_eq "$(probe_get 'j["xft_dpi"]')" 98304 "GTK's font DPI back at scale 1"

rig_assert_eq "$(probe_get 'any(v["hc"] or v["rm"] for v in j["views"])')" False "no switches yet"
rig_assert_eq "$(probe_get 'j["icons_hc"]')" False "the icons' labels are plain"
gsettings set org.gnome.desktop.a11y.interface high-contrast true
rig_wait '[ "$(probe_get "j[\"icons_hc\"]")" = True ]' 10 ||
  rig_assert_eq "$(probe_get 'j["icons_hc"]')" True "high-contrast gives the icons' labels their solid backing"
rig_wait '[ "$(probe_get "all(v[\"hc\"] for v in j[\"views\"])")" = True ]' 10 ||
  rig_assert_eq "$(probe)" "data-hc on every page" "high-contrast reaches every page"
gsettings set org.gnome.desktop.interface enable-animations false
rig_wait '[ "$(probe_get "all(v[\"rm\"] for v in j[\"views\"])")" = True ]' 10 ||
  rig_assert_eq "$(probe)" "data-reduce-motion on every page" "enable-animations off reaches every page"
gsettings set org.gnome.desktop.a11y.interface high-contrast false
rig_wait '[ "$(probe_get "j[\"icons_hc\"]")" = False ]' 10 ||
  rig_assert_eq "$(probe_get 'j["icons_hc"]')" False "and takes it away"
gsettings set org.gnome.desktop.interface enable-animations true
rig_wait '[ "$(probe_get "any(v[\"hc\"] or v[\"rm\"] for v in j[\"views\"])")" = False ]' 10 ||
  rig_assert_eq "$(probe)" "no switches" "both off again"

# -------------------------------------------------------- control centre
rig_key super+c
expect_shown control_centre "Super+C opens the control centre"
check "control centre" "slider:Sound"
# A page opened while a setting is on gets it at once.
rig_assert_eq "$(probe_get '[float(v["font_px"]) for v in j["views"] if v["surface"] == "control_centre"]')" "[16.0]" \
  "the control centre's root font"
slider() { # value | focus
  python3 - "$1" <<'PY'
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi


def find(n, inside, depth):
    name = n.get_name() or ""
    inside = inside or (n.get_role() == Atspi.Role.APPLICATION and name == "pikko-shell")
    if inside and n.get_role() == Atspi.Role.SLIDER and name == "Sound":
        return n
    if depth < 40:
        for i in range(n.get_child_count()):
            c = n.get_child_at_index(i)
            if c is not None:
                hit = find(c, inside, depth + 1)
                if hit is not None:
                    return hit
    return None


s = find(Atspi.get_desktop(0), False, 0)
if s is None:
    sys.exit("no Sound slider")
if sys.argv[1] == "value":
    print(int(round(s.get_value_iface().get_current_value())))
else:
    sys.exit(0 if s.get_component_iface().grab_focus() else 1)
PY
}
rig_wait '[ "$(slider value)" = 40 ]' 10 || rig_assert_eq "$(slider value)" 40 "AT-SPI reads the Sound slider at 40"
slider focus || rig_assert_eq "not focused" "focused" "the Sound slider takes the focus"
sleep 0.5
rig_key Right
rig_wait '[ "$(slider value)" = 45 ]' 10 || rig_assert_eq "$(slider value)" 45 "AT-SPI reads the new value after Right"
rig_wait 'grep -q "\"set-volume\", \"@DEFAULT_AUDIO_SINK@\", \"45%\"" "$RIG_OUT/wpctl.calls"' 10 ||
  rig_assert_eq "$(tail -3 "$RIG_OUT/wpctl.calls")" "set-volume 45%" "the slider set the volume"
rig_key Escape
expect_gone control_centre "Esc closes the control centre"

# ------------------------------------------------- history, command bar
rig_key super+n
expect_shown notification_history "Super+N opens the history"
check "notification history"
rig_key Escape
expect_gone notification_history "Esc closes the history"

rig_key super+space
expect_shown command_bar "Super+Space opens the command bar"
rig_type "lock"
check "command bar" "document web:Command bar" "combo box:Search"
# The field reads as a combo box, expanded with results, and the result
# picked is the one marked selected.
combo() {
  python3 - <<'PY'
import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

S = Atspi.StateType
out = {"expanded": None, "selected": []}


def walk(n, inside, depth):
    name = n.get_name() or ""
    inside = inside or (n.get_role() == Atspi.Role.APPLICATION and name == "pikko-shell")
    if inside:
        st = n.get_state_set()
        if n.get_role() == Atspi.Role.COMBO_BOX and name == "Search":
            out["expanded"] = st.contains(S.EXPANDED)
        if st.contains(S.SELECTED) and name:
            out["selected"].append(name)
    if depth < 40:
        for i in range(n.get_child_count()):
            c = n.get_child_at_index(i)
            if c is not None:
                walk(c, inside, depth + 1)


walk(Atspi.get_desktop(0), False, 0)
print(f"expanded={out['expanded']} selected={bool(out['selected'])}")
PY
}
rig_wait '[ "$(combo)" = "expanded=True selected=True" ]' 15 ||
  rig_assert_eq "$(combo)" "expanded=True selected=True" "the search field is an expanded combo box with its picked result exposed"
rig_key Escape
expect_gone command_bar "Esc closes the command bar"

# ------------------------------------------------------ banners and OSD
notify-send -a Mail "New mail" "Lunch at 1?"
expect_shown banners "a banner"
check "banners" "document web:Notifications"
rig_key XF86AudioRaiseVolume
expect_shown osd "the volume key shows the OSD"
check "OSD"

# ------------------------------------------------------- wallpaper
# The Bin opens in Files now (its own app test checks it).
shell_test IconKey Wallpaper Return
expect_shown wallpaper_picker "the wallpaper picker"
check "wallpaper picker" "document web:Wallpaper"
rig_key Escape
expect_gone wallpaper_picker "Esc closes the picker"
keyboard_back d "after the panels, the keyboard is back with the editor"

# ------------------------------------- the power question, keys only
rig_key super+m
sleep 0.5
rig_key Return
sleep 0.5
# The Pikko menu: About, Settings, App store, Force quit, Sleep, then Restart
# (no Present item with one screen): five Downs from the first item.
for _ in 1 2 3 4 5; do rig_key Down; done
rig_key Return
expect_shown power_dialog "Super+M, Enter, Down to Restart, Enter asks first"
check "the power question" "push button:Cancel" "push button:Restart"
rig_key Escape
expect_gone power_dialog "Esc cancels the question"
keyboard_back e "the keyboard is back with the editor after the question"
rig_assert_eq "$(grep -c 'CALL Reboot' "$RIG_OUT/mock-logind.calls" || true)" 0 "nothing restarted"

# ------------------------------------------------- the first-plug card
# Super+P with no card up does nothing.
rig_key super+p
keyboard_back h "Super+P with no card up leaves the keyboard with the editor"
rig_output_add HEADLESS-2
expect_shown dialog "a new screen asks how to use it"
check "the first-plug card" "push button:Extend"
# It never takes the keyboard by itself: typing stays with the editor.
keyboard_back i "the card leaves the keyboard with the editor"
# Super+P gives it the keyboard; the host's Esc closes it.
rig_key super+p
sleep 1
rig_key Escape
expect_gone dialog "Super+P, then Esc, closes the card"
keyboard_back j "after the card, the keyboard is back with the editor"
kill -0 "$SHELL_PID" || rig_assert_eq "exited" "running" "the shell"
