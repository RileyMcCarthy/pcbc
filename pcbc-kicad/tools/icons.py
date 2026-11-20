# SPDX-License-Identifier: GPL-3.0-or-later
"""Draws the actions' toolbar icons (`icons/`): one letter per action on a rounded tile, 24 and 48 px, light and
dark, as PNG through the standard library alone. Run it again after changing a glyph; the PNGs are committed."""
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(os.path.dirname(HERE), "icons")
# 5 x 7 glyphs.
GLYPHS = {
    "physics": ["11110", "10001", "10001", "11110", "10000", "10000", "10000"],
    "verify": ["10001", "10001", "10001", "10001", "01010", "01010", "00100"],
    "full": ["11111", "10000", "10000", "11110", "10000", "10000", "10000"],
    "sync": ["01111", "10000", "10000", "01110", "00001", "00001", "11110"],
}
# (tile, letter) RGBA for each theme.
THEMES = {"light": ((0x2a, 0x4d, 0x7a, 255), (255, 255, 255, 255)), "dark": ((0x9c, 0xc3, 0xf0, 255), (0x10, 0x18, 0x24, 255))}


def png(width, height, pixels):
    raw = b"".join(b"\x00" + bytes(c for px in row for c in px) for row in pixels)
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def icon(glyph, size, tile, ink):
    clear = (0, 0, 0, 0)
    px = [[clear] * size for _ in range(size)]
    r = size // 6
    for y in range(size):
        for x in range(size):
            dx = max(r - x, x - (size - 1 - r), 0)
            dy = max(r - y, y - (size - 1 - r), 0)
            if dx * dx + dy * dy <= r * r:
                px[y][x] = tile
    cell = size // 10
    ox, oy = (size - 5 * cell) // 2, (size - 7 * cell) // 2
    for gy, line in enumerate(glyph):
        for gx, bit in enumerate(line):
            if bit == "1":
                for y in range(oy + gy * cell, oy + (gy + 1) * cell):
                    for x in range(ox + gx * cell, ox + (gx + 1) * cell):
                        px[y][x] = ink
    return png(size, size, px)


def main():
    os.makedirs(OUT, exist_ok=True)
    for name, glyph in GLYPHS.items():
        for theme, (tile, ink) in THEMES.items():
            for size in (24, 48):
                with open(os.path.join(OUT, f"{name}-{theme}-{size}.png"), "wb") as f:
                    f.write(icon(glyph, size, tile, ink))


if __name__ == "__main__":
    main()
