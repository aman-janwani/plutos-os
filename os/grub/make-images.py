#!/usr/bin/env python3
"""Regenerates the PNGs in os/grub/pikko (except logo.png and icons/pikko.png, the brand mark) with the standard library only.
Not run at build time: the PNGs are committed. Usage: make-images.py <pikko-dir>
logo.png and icons/pikko.png come from brand/render-png.sh."""
import os
import struct
import sys
import zlib

GROUND = (0x0E, 0x11, 0x16)
BAR = (0x26, 0x2C, 0x37)  # behind the chosen entry
LIGHT = (0xF2, 0xF4, 0xF8)
BLUE = (0x8F, 0xB0, 0xFF)


def png(path, w, h, rows):
    raw = b"".join(b"\x00" + bytes(v for px in row for v in px) for row in rows)

    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    data = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
    with open(path, "wb") as f:
        f.write(data)


def solid(path, w, h, rgb, a=255):
    png(path, w, h, [[rgb + (a,)] * w for _ in range(h)])


def icon(path, fn):
    n = 32
    rows = []
    for y in range(n):
        row = []
        for x in range(n):
            c = fn(x + 0.5, y + 0.5)
            row.append(c + (255,) if c else (0, 0, 0, 0))
        rows.append(row)
    png(path, n, n, rows)


def disc(x, y, cx, cy, r):
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def main():
    out = sys.argv[1]
    solid(os.path.join(out, "background.png"), 64, 64, GROUND)
    # Selection bar: 9-slice, with rounded ends (w/c/e).
    h, w = 36, 18
    for name, left, right in (("select_w", True, False), ("select_c", False, False), ("select_e", False, True)):
        rows = []
        for y in range(h):
            row = []
            for x in range(w):
                ok = True
                if left and x < 8:
                    ok = disc(x + 0.5, y + 0.5, 8, h / 2, h / 2) or x + 0.5 >= 8
                if right and x >= w - 8:
                    ok = disc(x + 0.5, y + 0.5, w - 8, h / 2, h / 2) or x + 0.5 <= w - 8
                row.append(BAR + (255,) if ok else (0, 0, 0, 0))
            rows.append(row)
        png(os.path.join(out, name + ".png"), w, h, rows)
    ic = os.path.join(out, "icons")
    # pikko.png is the brand mark at 32 px: brand/render-png.sh.
    # ubuntu: a blue ring with three dots.
    def ubuntu(x, y):
        if 9 <= ((x - 16) ** 2 + (y - 16) ** 2) ** 0.5 <= 13:
            return BLUE
        for cx, cy in ((16, 5), (7, 21), (25, 21)):
            if disc(x, y, cx, cy, 3.2):
                return BLUE
        return None
    icon(os.path.join(ic, "ubuntu.png"), ubuntu)
    # windows: four panes.
    icon(os.path.join(ic, "windows.png"), lambda x, y: BLUE if (
        (4 <= x <= 15 or 17 <= x <= 28) and (5 <= y <= 15 or 17 <= y <= 27)) else None)
    # gnu-linux: a light penguin-ish blob (body + head).
    icon(os.path.join(ic, "gnu-linux.png"), lambda x, y: LIGHT if (
        disc(x, y, 16, 9, 6) or (((x - 16) / 10) ** 2 + ((y - 20) / 10) ** 2 <= 1)) else None)
    # recovery: a light ring with an arrow-ish gap and a centre dot.
    def recovery(x, y):
        d = ((x - 16) ** 2 + (y - 16) ** 2) ** 0.5
        if 10 <= d <= 13 and not (x > 16 and 6 < y < 14):
            return LIGHT
        if disc(x, y, 16, 16, 3):
            return BLUE
        return None
    icon(os.path.join(ic, "recovery.png"), recovery)


main()
