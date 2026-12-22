"""Builds shared/icons/clawdy.ico (Windows) and clawdy.icns (macOS) from the pet's standing frame
(stdlib only).

Usage: python tools/make_icon.py
The frame below is a small hand-drawn version of the pet for the icon (not taken from the atlas).
"""

import struct
import zlib
from pathlib import Path

STAND = [
    "................",
    "................",
    "....oooooooo....",
    "....okooooko....",
    "..oooooooooooo..",
    "..oooooooooooo..",
    "....oooooooo....",
    "....oooooooo....",
    "....o.o..o.o....",
    "....o.o..o.o....",
]
COLORS = {"o": (0xD9, 0x77, 0x57, 255), "k": (0x1A, 0x1A, 0x1A, 255)}
SIZES = [16, 24, 32, 48, 64, 128, 256]
# macOS: the pet on a light rounded tile (Apple's grid: 824 of 1024, corner radius 185); an icon
# without a tile of its own is put on a grey one by the system. (type, pixels) of each picture.
TILE = (0xFA, 0xF0, 0xE6)
# No icp4 / icp5 (16 and 32 at 1x): macOS 27 draws noise from a PNG in them, and scales ic11 / ic12.
ICNS = [(b"ic11", 32), (b"ic12", 64), (b"ic07", 128), (b"ic13", 256), (b"ic08", 256),
        (b"ic14", 512), (b"ic09", 512), (b"ic10", 1024)]


def png(size: int) -> bytes:
    rows = STAND[2:]  # drop the empty top rows: 16x8 art
    art_w, art_h = len(rows[0]), len(rows)
    scale = max(1, size // art_w)
    ox = (size - art_w * scale) // 2
    oy = (size - art_h * scale) // 2
    pixels = [[(0, 0, 0, 0)] * size for _ in range(size)]
    for y, row in enumerate(rows):
        for x, c in enumerate(row):
            if c in COLORS:
                for dy in range(scale):
                    for dx in range(scale):
                        pixels[oy + y * scale + dy][ox + x * scale + dx] = COLORS[c]
    return encode(pixels)


def encode(pixels: list[list[tuple[int, int, int, int]]]) -> bytes:
    """An RGBA PNG of a square picture."""
    size = len(pixels)
    raw = b"".join(b"\x00" + b"".join(bytes(p) for p in row) for row in pixels)

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def tile_png(size: int) -> bytes:
    side, radius = size * 824 / 1024, size * 185 / 1024
    half = side / 2 - radius

    def tile(x: int, y: int) -> tuple[int, int, int, int]:
        dx = max(0.0, abs(x + 0.5 - size / 2) - half)
        dy = max(0.0, abs(y + 0.5 - size / 2) - half)
        cover = min(1.0, max(0.0, radius - (dx * dx + dy * dy) ** 0.5 + 0.5))
        return (*TILE, round(255 * cover))

    pixels = [[tile(x, y) for x in range(size)] for y in range(size)]
    rows = [row[2:14] for row in STAND[2:]]  # the pet itself: 12x8
    scale = max(1, round(side * 0.72 / 12))
    ox, oy = (size - 12 * scale) // 2, (size - 8 * scale) // 2
    for y in range(8 * scale):
        for x in range(12 * scale):
            c = rows[y // scale][x // scale]
            if c in COLORS:
                pixels[oy + y][ox + x] = COLORS[c]
    return encode(pixels)


def icns() -> bytes:
    pngs = {size: tile_png(size) for size in {s for _, s in ICNS}}
    body = b"".join(t + struct.pack(">I", 8 + len(pngs[s])) + pngs[s] for t, s in ICNS)
    return b"icns" + struct.pack(">I", 8 + len(body)) + body


def ico(images: list[tuple[int, bytes]]) -> bytes:
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, data = b"", b""
    for size, blob in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset + len(data))
        data += blob
    return header + entries + data


if __name__ == "__main__":
    out = Path(__file__).resolve().parent.parent / "shared" / "icons" / "clawdy.ico"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(ico([(s, png(s)) for s in SIZES]))
    print(f"wrote {out}")
    mac = out.with_suffix(".icns")
    mac.write_bytes(icns())
    print(f"wrote {mac}")
