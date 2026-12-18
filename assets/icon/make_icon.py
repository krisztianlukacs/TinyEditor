#!/usr/bin/env python3
"""Draw the TinyEditor app icon as pixel art, in a light and a dark variant.

    python3 assets/icon/make_icon.py

Writes icon-light.png and icon-dark.png (1024x1024) next to this script. The
picture is a 32x32 grid: an editor window with a title bar, the Markdown source on
the left and the preview on the right. Standard library only. The PNGs are
committed; scripts/bundle-mac.sh turns the light one into the bundle's .icns and
the app shows the one matching its theme in the Dock while it runs.
"""
import struct
import zlib
from pathlib import Path

GRID = 32    # the picture, in cells
CELL = 26    # pixels per cell: 32 * 26 = 832, about the 824 px macOS icon body
SIZE = 1024  # canvas; the rest is the transparent margin macOS icons keep

PALETTES = {
    "light": {
        "bg": "#c2410c", "bg_hi": "#dd5a1e", "bg_lo": "#9a3412",
        "shadow": "#7c2d12",
        "paper": "#fff8ee", "bar": "#7c2d12", "dots": "#fdba74",
        "ink": "#7c2d12", "mark": "#c2410c", "rule": "#e7d3bd",
        "head": "#c2410c", "text": "#e08a5b",
    },
    "dark": {
        "bg": "#1c1917", "bg_hi": "#2d2825", "bg_lo": "#0f0d0c",
        "shadow": "#0a0908",
        "paper": "#322c28", "bar": "#ea580c", "dots": "#431407",
        "ink": "#d6c7b8", "mark": "#fb923c", "rule": "#4a413b",
        "head": "#fb923c", "text": "#a8826a",
    },
}

# Rows of the rounded background: how many cells are cut off at each end.
CORNER = [5, 3, 2, 1, 1]


def draw(palette):
    cells = [[None] * GRID for _ in range(GRID)]

    def box(x0, y0, x1, y1, color):
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                cells[y][x] = palette[color]

    # background with stepped corners, a lit top edge and a shaded bottom edge
    for y in range(GRID):
        edge = min(y, GRID - 1 - y)
        cut = CORNER[edge] if edge < len(CORNER) else 0
        color = "bg_hi" if y < 2 else "bg_lo" if y > GRID - 3 else "bg"
        box(cut, y, GRID - 1 - cut, y, color)

    # window: shadow, paper, title bar with three buttons
    box(6, 9, 27, 27, "shadow")
    box(5, 7, 26, 25, "paper")
    box(5, 7, 26, 10, "bar")
    for x, y in [(5, 7), (26, 7), (5, 25), (26, 25)]:
        cells[y][x] = palette["bg"] if y == 7 else palette["shadow"]
    cells[25][5] = palette["bg"]
    for x in (7, 9, 11):
        box(x, 8, x, 9, "dots")

    # divider between the two panes
    box(16, 11, 16, 25, "rule")

    # left pane: Markdown source, a "#" mark in front of the heading line
    box(7, 13, 7, 14, "mark")
    box(9, 13, 13, 14, "ink")
    for y, x1 in [(17, 14), (19, 12), (21, 13), (23, 10)]:
        box(7, y, x1, y, "ink")

    # right pane: the rendered preview, heading and paragraph
    box(18, 13, 23, 14, "head")
    for y, x1 in [(17, 24), (19, 22), (21, 24), (23, 20)]:
        box(18, y, x1, y, "text")
    return cells


def png(cells):
    margin = (SIZE - GRID * CELL) // 2
    clear = b"\x00\x00\x00\x00"
    rows = []
    for y in range(SIZE):
        cy = (y - margin) // CELL
        row = bytearray(b"\x00")  # filter type: none
        for cx in range(GRID):
            color = cells[cy][cx] if 0 <= cy < GRID else None
            pixel = bytes.fromhex(color[1:]) + b"\xff" if color else clear
            row += pixel * CELL
        rows.append(clear * margin + bytes(row[1:]) + clear * margin)
    raw = b"".join(b"\x00" + row for row in rows)

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def main():
    here = Path(__file__).resolve().parent
    for name, palette in PALETTES.items():
        target = here / f"icon-{name}.png"
        target.write_bytes(png(draw(palette)))
        print(f"wrote {target.name} ({target.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
