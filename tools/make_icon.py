"""Builds shared/icons/clawdy.ico from the pet's standing frame (stdlib only).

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
    raw = b"".join(b"\x00" + b"".join(bytes(p) for p in row) for row in pixels)

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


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
