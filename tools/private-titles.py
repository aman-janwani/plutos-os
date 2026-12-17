#!/usr/bin/env python3
"""Writes core/pikko-agent/src/computer/private_titles/words.rs (what browsers
put in the title of a private window, in every language they ship) and
samples.rs (each of those titles as the browser writes it, with a page in it,
which the tests check). Copied from the browsers' own translations, never
typed by hand. Run on a Mac with Safari:

  tools/private-titles.py SRC core/pikko-agent/src/computer/private_titles

SRC holds one folder for each source, named <source>-<revision> (get them with
a blobless, sparse clone; nothing in them is run):
  firefox-<rev>/   github.com/mozilla-l10n/firefox-l10n at <rev>, one for each
                   revision wanted (a release's is in its l10n-changesets.json)
                   <locale>/browser/browser/browser.ftl
  chromium-<rev>/  chrome/app/resources/generated_resources_<locale>.xtb
  brave-<rev>/     github.com/brave/brave-core
                   app/resources/generated_resources_<locale>.xtb
  opera-<version>/ the localization/*.pak files of opera-stable's .deb

Titles the words "private" and "incognito" already find are left out
(rules.rs looks for those anywhere in a title). Microsoft Edge needs nothing
here: its .deb (159.0.4402.55) keeps "InPrivate" in all its 84 languages.
"""

import glob
import os
import plistlib
import re
import struct
import sys
import unicodedata

HOLE = "\0"
PAGE = "\1"
PROFILE = "\2"
PAGE_NAME, PROFILE_NAME = "Example", "Work"
BRANDS = {"firefox": "Mozilla Firefox", "chromium": "Google Chrome", "brave": "Brave", "opera": "Opera"}
SAFARI = "/System/Cryptexes/OS/System/Library/PrivateFrameworks/Safari.framework/Versions/A/Resources"
# grit's ids of IDS_ACCESSIBLE_INCOGNITO_WINDOW_TITLE_FORMAT: "$1 (Incognito)"
# in Chromium, "$1 (Private)" in Brave.
CHROMIUM_IDS = {"6751344591405861699", "6827869674836193263"}
FTL_MESSAGES = (
    "browser-main-private-window-title",
    "browser-main-private-suffix-for-content",
    # Firefox ESR 140 and older: the attributes named "...private...".
    "browser-main-window-titles",
    "browser-main-window-mac-titles",
    "browser-main-window-window-titles",
    "browser-main-window-mac-window-titles",
)


def firefox(src):
    """(locale, template, the title it makes): the template with holes for
    the browser's name, and the title with a page in it."""
    for path in sorted(glob.glob(src + "/*/browser/browser/browser.ftl")):
        locale = path[len(src) + 1 :].split("/")[0]
        with open(path, encoding="utf-8") as f:
            text = f.read()
        for m in re.finditer(r"^([\w-]+) =(.*(?:\n(?:[ \t}].*)?)*)", text, re.M):
            if m.group(1) not in FTL_MESSAGES:
                continue
            attrs = re.split(r"^\s+\.([\w-]+) =", m.group(2), flags=re.M)
            values = [attrs[0]] + [v for k, v in zip(attrs[1::2], attrs[2::2]) if "private" in k]
            for value in values:
                if "->" in value:
                    found = re.findall(r"^\s*\*?\[[\w-]+\][ \t]*(\S.*)$", value, re.M)
                    found = [v for v in found if "->" not in v]
                else:
                    found = [" ".join(value.split())] if value.strip() else []
                for v in found:
                    v = v.replace("{ $content-title }", PAGE).replace("{ $profile-name }", PROFILE)
                    v = re.sub(r"\{[^{}]*\}", HOLE, v)
                    yield locale, v
                    if PAGE not in v:
                        # The title with a page in it: the page first, as
                        # Tabbrowser.getWindowTitleForBrowser writes it.
                        yield locale, PAGE + " \u2014 " + v


def xtb(src):
    for path in sorted(glob.glob(src + "/**/generated_resources_*.xtb", recursive=True)):
        locale = path.rsplit("_", 1)[1][: -len(".xtb")]
        with open(path, encoding="utf-8") as f:
            for m in re.finditer(r'<translation id="(\d+)">(.*?)</translation>', f.read(), re.S):
                if m.group(1) in CHROMIUM_IDS:
                    yield locale, re.sub(r"<ph [^>]*/>", PAGE + " - " + HOLE, m.group(2))


def pak(path):
    """A Chromium resource pack (version 5) as {id: text}."""
    with open(path, "rb") as f:
        d = f.read()
    version, encoding, count, aliases = struct.unpack_from("<IB3xHH", d)
    if version != 5 or encoding != 1:
        raise SystemExit(f"{path}: not a version 5 UTF-8 pack")
    at = [struct.unpack_from("<HI", d, 12 + 6 * i) for i in range(count + 1)]
    out = {a[0]: d[a[1] : b[1]] for a, b in zip(at, at[1:])}
    for i in range(aliases):
        new, old = struct.unpack_from("<HH", d, 12 + 6 * (count + 1) + 4 * i)
        out[new] = out[at[old][0]]
    return {k: v.decode("utf-8", "replace") for k, v in out.items()}


def opera(src):
    (english,) = glob.glob(src + "/**/en-US.pak", recursive=True)
    (key,) = [k for k, v in pak(english).items() if v == "$1 (Private)"]
    for path in sorted(glob.glob(os.path.dirname(english) + "/*.pak")):
        yield os.path.basename(path)[:-4], pak(path)[key].replace("$1", PAGE + " - " + HOLE)


def safari():
    for path in sorted(glob.glob(SAFARI + "/*.lproj/Localizable.strings")):
        locale = os.path.basename(os.path.dirname(path))[: -len(".lproj")]
        with open(path, "rb") as f:
            d = plistlib.load(f)
        yield locale, re.sub(r"%(\[\w+\])?@", PAGE, d["%@, Private Browsing"])
        yield locale, d["Private Browsing (window title)"]


def safari_version():
    with open("/Applications/Safari.app/Contents/Info.plist", "rb") as f:
        d = plistlib.load(f)
    return f"{d['CFBundleShortVersionString']} ({d['CFBundleVersion']})"


def clean(s):
    """As `clean` in private_titles.rs: accents joined (NFC), small letters,
    no marks for writing direction, single spaces."""
    s = unicodedata.normalize("NFC", s)
    s = re.sub("[؜‎‏‪-‮⁦-⁩]", "", s)
    return re.sub(r"\s+", " ", s).lower()


def words(s):
    return any(c.isalpha() for c in s)


def start(s):
    """`s` from its first letter or opening bracket."""
    return re.sub(r"^[^\w(（]+", "", s)


def rust(s):
    """`s` as a Rust string literal."""
    out = []
    for c in s:
        if c in '"\\':
            out.append("\\" + c)
        elif unicodedata.category(c) in ("Cc", "Cf", "Zl", "Zp") or (c.isspace() and c != " "):
            out.append(f"\\u{{{ord(c):x}}}")
        else:
            out.append(c)
    return '"' + "".join(out) + '"'


def main(src, out_dir):
    tails, heads, openings, before_profile = set(), set(), set(), set()
    samples = {}

    def add(source, locale, template, brand):
        # Text and holes, in turn: text, hole, text, ...
        parts = re.split("([\0\1\2])", template)
        text = [clean(p) for p in parts[0::2]]
        holes = parts[1::2]
        last = max(i for i, t in enumerate(text) if words(t))
        if last == len(text) - 1:
            tails.add(start(text[last]).rstrip())
        elif last == 0 and holes[0] != HOLE:
            # The words, then the page: the title starts with them.
            openings.add(start(text[0]))
        elif holes[last] == PROFILE:
            # The words, then the profile's name, then the browser's.
            before_profile.add(start(text[last]))
        else:
            # The words, then the browser's name.
            heads.add(start(text[last]))
        title = template.replace(PAGE, PAGE_NAME).replace(PROFILE, PROFILE_NAME).replace(HOLE, brand)
        title = unicodedata.normalize("NFC", " ".join(title.split()))
        samples.setdefault(title, f"{source} {locale}")

    sources = []
    for d in sorted(os.listdir(src)):
        name = re.match("[a-z]+", d).group()
        read = {"firefox": firefox, "chromium": xtb, "brave": xtb, "opera": opera}[name]
        found = list(read(os.path.join(src, d)))
        if len(found) < 40:
            raise SystemExit(f"{d}: only {len(found)} titles found")
        locales = {locale for locale, _ in found}
        sources.append(f"{name} {d[len(name) + 1 :]} ({len(locales)} languages)")
        for locale, t in found:
            add(name, locale, t, BRANDS[name])
    found = list(safari())
    sources.append(f"safari {safari_version()} ({len({l for l, _ in found})} languages)")
    for locale, t in found:
        add("safari", locale, t, "")

    def needed(found):
        return sorted(w for w in found if "private" not in w and "incognito" not in w)

    header = [
        "//! Written by tools/private-titles.py from the browsers' own translations.",
        "//! Don't edit by hand. Sources:",
    ] + [f"//! - {s}" for s in sources]
    with open(os.path.join(out_dir, "words.rs"), "w", encoding="utf-8") as f:
        f.write("\n".join(header) + "\n")
        for name, doc, found in (
            ("TAILS", "How a private window's title ends.", tails),
            ("HEADS", "What comes just before the browser's name, which ends the title.", heads),
            ("BEFORE_PROFILE", "What comes just before a profile's name, then the browser's.", before_profile),
            ("OPENINGS", "How a private window's title starts, before the page's title.", openings),
        ):
            f.write(f"\n/// {doc}\n#[rustfmt::skip]\npub(super) const {name}: &[&str] = &[\n")
            for w in needed(found):
                f.write(f"    {rust(w)},\n")
            f.write("];\n")
    with open(os.path.join(out_dir, "samples.rs"), "w", encoding="utf-8") as f:
        f.write("\n".join(header) + "\n")
        f.write(
            f"\n/// Each private window's title as a browser writes it, with the page\n"
            f'/// "{PAGE_NAME}" and the profile "{PROFILE_NAME}": (source and language, title).\n'
            "#[rustfmt::skip]\npub(super) const SAMPLES: &[(&str, &str)] = &[\n"
        )
        for title, where in sorted(samples.items(), key=lambda x: (x[1], x[0])):
            f.write(f"    ({rust(where)}, {rust(title)}),\n")
        f.write("];\n")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    main(sys.argv[1], sys.argv[2])
