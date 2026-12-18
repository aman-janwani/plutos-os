#!/usr/bin/env bash
# App test: zip files in Files (#78), with the real app and a real disk.
#   - a zip another program opened is shown in its folder, with what is inside,
#     and nothing is written until a person presses Enter; then its folder is
#     there, Files says so, and Undo puts that folder in the Bin;
#   - with Files already open, a zip from a folder Files can't show gets a
#     window of its own, and its files go to Downloads;
#   - Compress makes a zip that other programs read too; the name that is typed
#     next is its name, and Undo puts the zip in the Bin;
#   - the page: a zip is opened by looking at it; "Extract to…" uses the folder
#     that was picked; a zip that grows huge asks first; other apps reach none
#     of it; a Word file, which is a zip inside, isn't opened by Files; a folder
#     that was compressed comes out again as it was;
#   - the window closed halfway: the files still come out, and a zip is still
#     made; a notification says so, and then Files ends; the same when it is
#     closed while the zip is only being read;
#   - Cancel halfway, in both directions: it stops at once, and nothing is left;
#   - killed halfway, in both directions: what was half-made goes at the next
#     start, and nothing of the person's own does.
# rig_wait takes its command in single quotes on purpose; it is eval'd later.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=../rig/rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
# shellcheck source=apphost.sh
. desktop/docker/app-tests/apphost.sh
trap rig_down EXIT

shell_build
app_build

rig_up
# A home of the test's own, with a Downloads folder in it.
export HOME="$RIG_RUNTIME/home"
export XDG_DATA_HOME="$HOME/.local/share"
DOWN="$HOME/Downloads"
DOCS="$HOME/Documents"
MAIL="$RIG_RUNTIME/mail" # a mail program's own folder
# shellcheck disable=SC2034 # read by a command that is eval'd later
TRASH="$XDG_DATA_HOME/Trash/files"
APPS="$XDG_DATA_HOME/applications"
mkdir -p "$DOWN" "$DOCS" "$MAIL" "$APPS" "$XDG_CONFIG_HOME"
echo 'XDG_DOWNLOAD_DIR="$HOME/Downloads"' >"$XDG_CONFIG_HOME/user-dirs.dirs"
# Files is the program for zips here, as in the package; started, it would
# leave a mark.
sed "s|^Exec=.*|Exec=touch $RIG_RUNTIME/started|" desktop/apps/data/org.pikkoos.Files.desktop \
  >"$APPS/org.pikkoos.Files.desktop"
update-desktop-database "$APPS"
gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
  -m org.freedesktop.DBus.UpdateActivationEnvironment \
  "{'HOME': '$HOME', 'XDG_DATA_HOME': '$XDG_DATA_HOME'}" >/dev/null

python3 -I - "$DOWN" "$MAIL" <<'PY'
import sys
import zipfile

down, mail = sys.argv[1:]


def make(path, **files):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for name, text in files.items():
            z.writestr(name, text)


make(f"{down}/Goa trip.zip", **{"Goa trip/notes.txt": "Bring the blue towel.\n", "Goa trip/day 1/beach.txt": "Sand\n" * 500})
make(f"{down}/Plan.docx", **{"[Content_Types].xml": "<Types/>", "word/document.xml": "<w:document/>"})
make(f"{mail}/Invoices.zip", **{"june.txt": "12", "july.txt": "34"})
# 1.5 GB of zeros, in little over 1 MB.
with zipfile.ZipFile(f"{down}/Big.zip", "w") as z:
    info = zipfile.ZipInfo("zeros")
    info.compress_type = zipfile.ZIP_DEFLATED
    with z.open(info, "w", force_zip64=True) as f:
        for _ in range(1500):
            f.write(bytes(1_000_000))
PY

# What the person has: every file and folder that isn't hidden.
theirs() { find "$HOME" -mindepth 1 -name '.*' -prune -o -print | LC_ALL=C sort; }
# What a job is making.
parts() { find "$DOWN" "$DOCS" -maxdepth 1 \( -name '.Big.*.pikko-part' -o -name '.Long.*.pikko-part' \); }
# All there is in FOLDER but links: kinds, dates, and the rights and contents of
# its files.
inside() { # FOLDER
  (cd "$1" && find . ! -type l -printf '%p %y %Ts\n' -type f -printf '%p %m\n' -exec sha256sum {} \; | LC_ALL=C sort)
}

# One line per accessible object on screen, "role:name:text".
on_screen() {
  python3 - <<'PY'
import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib


def walk(acc, depth=0):
    try:
        text = ""
        t = acc.get_text_iface()
        if t is not None:
            text = Atspi.Text.get_text(t, 0, Atspi.Text.get_character_count(t)).replace("\n", " ")
        print(f"{acc.get_role_name()}:{acc.get_name() or ''}:{text}")
        kids = [acc.get_child_at_index(i) for i in range(acc.get_child_count())]
    except GLib.Error:
        return  # it went away meanwhile
    if depth < 64:
        for k in kids:
            if k is not None:
                walk(k, depth + 1)


walk(Atspi.get_desktop(0))
PY
}
shows() { grep -q -- "$1" <<<"$(on_screen)"; }
# The side panel is about NAME.
about() { shows "^heading:$1"; }

# Presses the button NAME, as a screen reader would.
press() {
  python3 - "$1" <<'PY'
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi


def find(acc):
    if acc.get_role_name() in ("button", "push button") and acc.get_name() == sys.argv[1]:
        return acc
    for i in range(acc.get_child_count()):
        child = acc.get_child_at_index(i)
        hit = find(child) if child is not None else None
        if hit is not None:
            return hit
    return None


hit = find(Atspi.get_desktop(0))
if hit is None:
    sys.exit(f"no button {sys.argv[1]!r}")
hit.get_action_iface().do_action(0)
PY
}

# Fails with what there is to see.
expect() { # CMD SECONDS WHAT
  rig_wait "$1" "$2" && return
  rig_shot files-zip-failed || true
  on_screen | grep -v '^[^:]*::$' | head -n 120 >&2 || true
  theirs >&2
  tail -n 20 "$RIG_OUT/app-files.log" >&2 || true
  rig_assert_eq "not after $2 s" "seen" "$3"
}

files_windows() { shell_json '[t["id"] for t in s["toplevels"] if t["app_id"] == "org.pikkoos.Files"]'; }
# Files has ended, and its name on the bus is free: a process that is gone can
# still hold it for a moment, and the next start would ask that one to open a
# window and get no answer.
files_gone() { [ "$(app_procs files)" = 0 ] && ! rig_bus_has session org.pikkoos.Files; }
has_keyboard() {
  [ "$(shell_json '[t["activated"] for t in s["toplevels"] if t["app_id"] == "org.pikkoos.Files"]')" = "[True]" ]
}
close_windows() {
  local id
  for id in $(files_windows | tr -d '[],'); do shell_test Window Close "$id"; done
  expect '[ "$(files_windows)" = "[]" ]' 10 "the window is closed"
}

call() { app_call_as files "{\"id\":1,\"body\":$1}"; } # JSON-body -> the Reply (as Files)
err() { json_get "$1" 'j.get("err")'; }
kind() { json_get "$1" 'j["ok"]["kind"]'; }
zip_call() { call "{\"call\":\"$1\",\"args\":{\"token\":\"$2\",\"anyway\":$3}}"; } # CALL TOKEN ANYWAY
compress() { call "{\"call\":\"files_compress\",\"args\":{\"tokens\":[\"$(token_of "$1")\"]}}"; } # NAME
token_of() { # NAME: of a file in Downloads
  local down
  down="$(json_get "$(call '{"call":"files_places"}')" '[p["token"] for p in j["ok"] if p["id"] == "downloads"][0]')"
  json_get "$(call "{\"call\":\"files_list\",\"args\":{\"token\":\"$down\",\"offset\":0}}")" \
    "[e[\"token\"] for e in j[\"ok\"][\"entries\"] if e[\"name\"] == \"$1\"][0]"
}
# What came of the jobs since it was asked before, kept in ENDED.
ended() {
  ENDED="$(json_get "$(call '{"call":"files_jobs"}')" '[(e["message"], e["undoable"]) for e in j["ok"]["ended"]]')"
  [ "$ENDED" != "[]" ]
}
# Presses Cancel for the job that runs.
cancel_first() {
  local job
  job="$(json_get "$(call '{"call":"files_jobs"}')" 'j["ok"]["jobs"][0]["job"]')"
  call "{\"call\":\"files_job_cancel\",\"args\":{\"job\":$job}}" >/dev/null
}

shell_start
# Every notification, in full: on the screen one is gone after five seconds.
rig_spawn dbus-monitor --session "interface='org.freedesktop.Notifications',member='Notify'" >"$RIG_OUT/files-zip-notify.txt"
notified() { grep -qx " *string \"$1\"" "$RIG_OUT/files-zip-notify.txt"; }
before="$(theirs)"

# ------------------------------------------------ opened by another program
APP_PAGE="" app_start files "$DOWN/Goa trip.zip"
expect 'about "Goa trip.zip"' 60 "the zip is chosen in its folder"
expect 'shows "2 files, "' 10 "what is inside"
expect 'has_keyboard' 30 "Files has the keyboard"
# The first key may be lost while the window takes the keyboard: go to the next
# file and back.
expect 'rig_key Right; sleep 0.5; about Plan.docx' 30 "the keys reach Files"
rig_key Left
expect 'about "Goa trip.zip" && shows "2 files, "' 10 "back on the zip"
rig_assert_eq "$(theirs)" "$before" "a zip that was opened writes nothing"

rig_key Return
expect 'shows "Goa trip is ready\."' 30 "Enter takes the files out"
rig_assert_eq "$(cat "$DOWN/Goa trip/notes.txt")" "Bring the blue towel." "a file that came out"
rig_assert_eq "$(wc -c <"$DOWN/Goa trip/day 1/beach.txt")" 2500 "and one in a folder"
press Undo
expect '[ -f "$TRASH/Goa trip/day 1/beach.txt" ]' 20 "Undo puts the folder in the Bin"
rig_assert_eq "$(theirs)" "$before" "and only that folder"

# ------------------------------- from a place Files can't show, Files open
PIKKO_APP_TEST_PAGE="" "$APP_BIN" files "$MAIL/Invoices.zip"
expect 'about Invoices.zip && shows "^[a-z ]*button:Extract to Downloads"' 60 "a window for the second zip"
rig_assert_eq "$(app_json 'len(s["windows"])')" 2 "beside the one that was there"
rig_assert_eq "$(theirs)" "$before" "this zip only shows too"
press "Extract to Downloads"
expect 'shows "Invoices is ready\."' 30 "its files come out"
rig_assert_eq "$(cat "$DOWN/Invoices/june.txt" "$DOWN/Invoices/july.txt")" 1234 "in Downloads"
rig_assert_eq "$(ls -A "$MAIL")" Invoices.zip "not in the mail program's folder"
rig_assert_eq "$(app_json 's["refused_loads"]')" "[]" "nothing was loaded from outside pikko://"
close_windows
expect files_gone 20 "Files ends with its last window"
rm -r "$DOWN/Invoices"

# ------------------------------------------------------------- making a zip
mkdir -p "$DOWN/Recipes/Empty" "$DOWN/Recipes/.drafts"
echo "Rice and lentils" >"$DOWN/Recipes/சாம்பார் 🍲.txt"
echo "Secret" >"$DOWN/Recipes/.drafts/sauce.txt"
printf '#!/bin/sh\necho dinner\n' >"$DOWN/Recipes/cook"
chmod 755 "$DOWN/Recipes/cook"
ln -s "$MAIL/Invoices.zip" "$DOWN/Recipes/Invoices.zip"
touch -d "1975-05-01 10:00" "$DOWN/Recipes/.drafts/sauce.txt"
touch -d "2019-03-04 05:06:07" "$DOWN/Recipes/Empty" "$DOWN/Recipes/cook"
mine="$(theirs)"

APP_PAGE="" app_start files "$DOWN/Goa trip.zip"
expect 'about "Goa trip.zip" && has_keyboard' 60 "Files shows Downloads"
expect 'rig_key Home; sleep 0.5; about Recipes' 30 "the folder is chosen"
press Compress
expect 'shows "Recipes\.zip is ready\. 1 link was left out\."' 30 "the folder is in a zip"
# Its name is open: what is typed replaces it, and it stays a zip.
sleep 1
rig_type "For Priya"
rig_key Return
expect '[ -f "$DOWN/For Priya.zip" ]' 10 "the zip has the name that was typed"
rig_assert_eq "$(theirs | grep -vxF "$DOWN/For Priya.zip")" "$mine" "and nothing else is new"
press Undo
expect '[ -f "$TRASH/For Priya.zip" ]' 20 "Undo finds the zip under its new name"
rig_assert_eq "$(theirs)" "$mine" "and takes nothing else"
python3 -I - "$TRASH/For Priya.zip" <<'PY'
import sys
import zipfile

with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    names = ["", ".drafts/", ".drafts/sauce.txt", "Empty/", "cook", "சாம்பார் 🍲.txt"]
    assert sorted(z.namelist()) == sorted(f"Recipes/{n}" for n in names), z.namelist()
    assert z.read("Recipes/சாம்பார் 🍲.txt") == b"Rice and lentils\n"
    assert z.getinfo("Recipes/cook").external_attr >> 16 == 0o100755
    assert z.getinfo("Recipes/.drafts/sauce.txt").date_time[0] == 1980
PY
close_windows
expect files_gone 20 "Files ends with its window"

# ------------------------------------------------------ what a page may ask
export PIKKO_TEST_PICK="$DOCS" # the folder the person picks
app_start files
goa="$(token_of "Goa trip.zip")"
big="$(token_of Big.zip)"
r="$(call "{\"call\":\"files_open\",\"args\":{\"token\":\"$goa\"}}")"
rig_assert_eq "$(kind "$r")" zip "a zip is for Files to show"

# A Word file with no program: the system would offer Files, for what is inside.
docx=application/vnd.openxmlformats-officedocument.wordprocessingml.document
grep -q org.pikkoos.Files.desktop <<<"$(gio mime "$docx")" ||
  rig_assert_eq "$(gio mime "$docx")" org.pikkoos.Files.desktop "Files is what the system offers for a Word file"
r="$(call "{\"call\":\"files_open\",\"args\":{\"token\":\"$(token_of Plan.docx)\"}}")"
rig_assert_eq "$(err "$r")" "Plutos couldn't find a program to open that." "Files isn't the program for a Word file"
rig_assert_eq "$([ -e "$RIG_RUNTIME/started" ] && echo started || echo no)" no "and isn't started for it"

for other in calculator notes viewer office; do
  for body in "{\"call\":\"files_zip_look\",\"args\":{\"token\":\"$goa\"}}" \
    "{\"call\":\"files_zip_extract\",\"args\":{\"token\":\"$goa\",\"anyway\":true}}" \
    "{\"call\":\"files_compress\",\"args\":{\"tokens\":[\"$goa\"]}}" '{"call":"files_jobs"}'; do
    r="$(app_call_as "$other" "{\"id\":1,\"body\":$body}")"
    rig_assert_eq "$(err "$r")" "This app can't do that." "$other may not: $body"
  done
done

r="$(zip_call files_zip_extract "$big" false)"
rig_assert_eq "$(kind "$r")" ask "a zip that grows huge asks first"
[[ "$(json_get "$r" 'j["ok"]["message"]')" =~ ^This\ [0-9.]+\ MB\ zip\ holds\ 1\.5\ GB\.\ Extract\ it\ anyway\?$ ]] ||
  rig_assert_eq "$r" "This … MB zip holds 1.5 GB. Extract it anyway?" "the question"
rig_assert_eq "$(theirs)$(parts)" "$mine" "nothing so far wrote anything"

r="$(zip_call files_zip_extract_to "$goa" false)"
rig_assert_eq "$(kind "$r")" started "Extract to…"
expect ended 30 "it is done"
rig_assert_eq "$ENDED" "[('Goa trip is ready.', True)]" "what came of it"
rig_assert_eq "$(cat "$DOCS/Goa trip/notes.txt")" "Bring the blue towel." "in the folder that was picked"
rig_assert_eq "$([ -e "$DOWN/Goa trip" ] && echo there || echo no)" no "and not beside the zip"

# There and back.
rig_assert_eq "$(kind "$(compress Recipes)")" started "Compress"
expect ended 30 "the zip is made"
rig_assert_eq "$ENDED" "[('Recipes.zip is ready. 1 link was left out.', True)]" "what came of that"
rig_assert_eq "$(kind "$(zip_call files_zip_extract_to "$(token_of Recipes.zip)" false)")" started "and its files taken out"
expect ended 30 "they are out"
rig_assert_eq "$(inside "$DOCS/Recipes")" "$(inside "$DOWN/Recipes")" "all of it came back as it was"
rig_assert_eq "$(inside "$DOCS/Recipes" | wc -l)" 12 "and that is everything"
rm -r "$DOWN/Recipes" "$DOWN/Recipes.zip"

# ----------------------------------------------- the window closed halfway
idle="$(rig_mem "$APP_PID")"
r="$(zip_call files_zip_extract "$big" true)"
rig_assert_eq "$(kind "$r")" started "Extract anyway"
expect '[ -n "$(parts)" ]' 20 "it begins"
busy="$(rig_mem "$APP_PID")"
echo "Files: $idle kB, and $busy kB while 1.5 GB come out" | tee "$RIG_OUT/files-zip-mem.txt"
[ $((busy - idle)) -lt 51200 ] || rig_assert_eq "$((busy - idle)) kB" "under 50 MB" "what a job takes"
close_windows
[ -n "$(parts)" ] || rig_assert_eq "over" "halfway" "the window closed while the files came out"
expect '[ -e "$DOWN/Big" ]' 180 "the files still come out"
rig_assert_eq "$(stat -c %s "$DOWN/Big/zeros")" 1500000000 "all of them"
expect 'notified "Big is ready\."' 20 "a notification says so"
expect files_gone 30 "and then Files ends"
rig_assert_eq "$(parts)" "" "nothing half-made is left"

# ------------------------------------------------------------ Cancel halfway
rm -r "$DOWN/Big"
# One file and a million links: the list takes a moment to read.
python3 -I - "$DOWN/Long.zip" <<'PY'
import struct
import sys
import zlib

LINKS = 1_000_000
DAY = 0x5AEE
text = b"Found.\n"
crc = zlib.crc32(text)


def entry(name, mode, size=0, crc=0):
    sizes = (crc, size, size, len(name), 0, 0, 0, 0)
    return struct.pack("<4s4B4HL2L5H2L", b"PK\1\2", 20, 3, 20, 0, 0, 0, 0, DAY, *sizes, mode << 16, 0) + name


items = entry(b"a.txt", 0o100644, len(text), crc) + entry(b"l", 0o120777) * LINKS
start = 30 * (LINKS + 1) + len(text)
with open(sys.argv[1], "wb") as z:
    z.write(struct.pack("<4s5HL2L2H", b"PK\3\4", 20, 0, 0, 0, DAY, crc, len(text), len(text), 5, 0) + b"a.txt" + text)
    z.seek(start)
    z.write(items)
    z.write(struct.pack("<4sQ2H2L4Q", b"PK\6\6", 44, 45, 45, 0, 0, LINKS + 1, LINKS + 1, len(items), start))
    z.write(struct.pack("<4sLQL", b"PK\6\7", 0, start + len(items), 1))
    z.write(struct.pack("<4s4H2LH", b"PK\5\6", 0, 0, 0xFFFF, 0xFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0))
PY
app_start files
big="$(token_of Big.zip)"
long="$(token_of Long.zip)"
r="$(zip_call files_zip_extract "$big" true)"
rig_assert_eq "$(kind "$r")" started "Extract anyway, again"
expect '[ -n "$(parts)" ]' 20 "it begins"
cancel_first
expect ended 5 "Cancel stops it at once"
rig_assert_eq "$ENDED" "[('Stopped. Nothing was extracted.', False)]" "and it says so"
rig_assert_eq "$(parts)$([ -e "$DOWN/Big" ] && echo there)" "" "nothing is left of it"

# ------------------------------------- the window closed while it only reads
zip_call files_zip_extract "$long" false >"$RIG_OUT/files-zip-long.txt" &
asking="$!"
expect '[ -n "$(find "/proc/$APP_PID/fd" -lname "*/Long.zip")" ]' 20 "its list is being read"
close_windows
echo "the window closed while the list was $([ -e "/proc/$asking" ] && echo still || echo no longer) being read"
wait "$asking" || true
rig_assert_eq "$(kind "$(cat "$RIG_OUT/files-zip-long.txt")")" started "a zip whose window is gone"
expect 'notified "Long is ready\. .* links were left out\."' 60 "its file comes out all the same"
rig_assert_eq "$(cat "$DOWN/Long/a.txt")" "Found." "and it is the right one"
expect files_gone 30 "and then Files ends"
rm -r "$DOWN/Long" "$DOWN/Long.zip"

# ------------------------------------------ the same two while a zip is made
mkdir "$DOWN/Long"
# Random bytes don't get smaller, so the zip is as big as the film.
head -c 1G /dev/urandom >"$DOWN/Long/film"
app_start files
idle="$(rig_mem "$APP_PID")"
rig_assert_eq "$(kind "$(compress Long)")" started "Compress"
expect '[ -n "$(parts)" ]' 20 "it begins"
cancel_first
expect ended 5 "Cancel stops that at once too"
rig_assert_eq "$ENDED" "[('Stopped. No zip was made.', False)]" "and it says so"
rig_assert_eq "$(parts)$([ -e "$DOWN/Long.zip" ] && echo there)" "" "nothing is left of it"

rig_assert_eq "$(kind "$(compress Long)")" started "Compress, again"
expect '[ -n "$(parts)" ]' 20 "it begins"
busy=0
for _ in 1 2 3; do
  now="$(rig_mem "$APP_PID")"
  if [ "$now" -gt "$busy" ]; then busy="$now"; fi
  sleep 0.5
done
echo "Files: $idle kB, and $busy kB while 1.1 GB go into a zip" | tee -a "$RIG_OUT/files-zip-mem.txt"
[ $((busy - idle)) -lt 51200 ] || rig_assert_eq "$((busy - idle)) kB" "under 50 MB" "what making a zip takes"
close_windows
[ -n "$(parts)" ] || rig_assert_eq "over" "halfway" "the window closed while the zip was made"
expect '[ -e "$DOWN/Long.zip" ]' 600 "the zip is still made"
expect 'notified "Long\.zip is ready\."' 20 "a notification says so"
expect files_gone 30 "and then Files ends"
rig_assert_eq "$(parts)" "" "nothing half-made is left"
python3 -I - "$DOWN/Long.zip" <<'PY'
import sys
import zipfile

with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    assert z.getinfo("Long/film").file_size == 1024**3
PY
rig_assert_eq "$(($(stat -c %s "$DOWN/Long.zip") > 1024 ** 3))" 1 "a zip of over a gigabyte"

# ------------------------------------------------------------ killed halfway
# The person's own, whatever they are called.
mkdir "$DOWN/Mine.pikko-part" "$DOWN/.Holiday.0123.pikko-part"
echo mine | tee "$DOWN/Mine.pikko-part/a" >"$DOWN/.Holiday.0123.pikko-part/a"
app_start files
r="$(zip_call files_zip_extract "$(token_of Big.zip)" true)"
rig_assert_eq "$(kind "$r")" started "once more"
expect '[ -n "$(parts)" ]' 20 "it begins"
kill -KILL "$APP_PID"
expect files_gone 10 "Files was killed"
[ -n "$(parts)" ] || rig_assert_eq "nothing" "a hidden folder" "what was half-made"
rig_assert_eq "$([ -e "$DOWN/Big" ] && echo there || echo no)" no "never under the name it would get"
app_start files
call '{"call":"files_places"}' >/dev/null
expect '[ -z "$(parts)" ]' 30 "the next start removes what was half-made"

rig_assert_eq "$(kind "$(compress Long)")" started "and a zip"
expect '[ -n "$(parts)" ]' 20 "it begins"
kill -KILL "$APP_PID"
expect files_gone 10 "Files was killed"
[ -f "$(parts)" ] || rig_assert_eq "nothing" "a hidden file" "what was half-made"
rig_assert_eq "$([ -e "$DOWN/Long (2).zip" ] && echo there || echo no)" no "never under the name it would get"
APP_PAGE="" app_start files
expect '[ -z "$(parts)" ]' 30 "the next start removes that too"
rig_assert_eq "$(cat "$DOWN/Mine.pikko-part/a" "$DOWN/.Holiday.0123.pikko-part/a" | tr '\n' ' ')" "mine mine " \
  "and nothing else"

echo "files zip ok"
