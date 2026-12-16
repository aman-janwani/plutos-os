"""Make the app's font files from the ones the phone web app used.

The @fontsource-variable packages ship one variable WOFF2 per face. Phones
want plain TTF files, and React Native picks a font by its file (Android) or
PostScript name (iOS), not by weight, so each weight the app uses becomes its
own static file named Family-Weight.ttf, with the same PostScript name.

Run from mobile/ after npm install, with fonttools and brotli installed:
    python3 scripts/fonts.py
then link them into the native projects with npx react-native-asset.
"""

from pathlib import Path
import shutil

from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

HERE = Path(__file__).resolve().parent.parent
SRC = HERE / "node_modules" / "@fontsource-variable"
OUT = HERE / "assets" / "fonts"
LICENSES = HERE / "assets" / "font-licenses"

NAMES = {400: "Regular", 500: "Medium", 600: "SemiBold", 700: "Bold"}
FACES = {
    "Inter": ("inter/files/inter-latin-wght-normal.woff2", [400, 500, 600, 700]),
    "Unbounded": ("unbounded/files/unbounded-latin-wght-normal.woff2", [500, 600, 700]),
}


def rename(font: TTFont, family: str, weight: int) -> None:
    style = NAMES[weight]
    ribbi = style in ("Regular", "Bold")
    table = font["name"]
    for rec in list(table.names):
        if rec.nameID in (1, 2, 3, 4, 6, 16, 17, 25):
            table.removeNames(nameID=rec.nameID)
    table.setName(family if ribbi else f"{family} {style}", 1, 3, 1, 0x409)
    table.setName(style if ribbi else "Regular", 2, 3, 1, 0x409)
    table.setName(f"{family}-{style}", 3, 3, 1, 0x409)
    table.setName(f"{family} {style}", 4, 3, 1, 0x409)
    table.setName(f"{family}-{style}", 6, 3, 1, 0x409)
    table.setName(family, 16, 3, 1, 0x409)
    table.setName(style, 17, 3, 1, 0x409)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    LICENSES.mkdir(parents=True, exist_ok=True)
    for family, (path, weights) in FACES.items():
        for weight in weights:
            font = TTFont(SRC / path)
            font.flavor = None
            static = instancer.instantiateVariableFont(font, {"wght": weight})
            rename(static, family, weight)
            static.save(OUT / f"{family}-{NAMES[weight]}.ttf")
        shutil.copy(SRC / path.split("/")[0] / "LICENSE", LICENSES / f"{family}-OFL.txt")


if __name__ == "__main__":
    main()
