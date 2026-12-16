"""Renders the pet's animations from windows/clawdy/src/sprite.rs into GIFs for review.

Usage: python tools/preview_gifs.py <out_dir> [ffmpeg_path]
Every new or changed animation is shown to the user as a GIF before it goes into the app.
Timings match the app (100 ms ticks).
"""

import re
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
COLORS = {
    "o": (0xD9, 0x77, 0x57),
    "O": (0xB8, 0x5F, 0x43),
    "k": (0x1A, 0x1A, 0x1A),
    "g": (0x8A, 0x8A, 0x8A),
    "z": (0xE6, 0xE6, 0xE6),
}
BG = (0x1F, 0x1F, 0x1F)  # dark taskbar
SCALE = 6
STRIP_W = 40  # art pixels: room to walk


def sequences():
    """name -> list of (frame, ticks, x offset in art pixels, mirrored)."""
    walk = []
    for i in range(STRIP_W - 16):
        walk.append(("WALK_A" if (i // 2) % 2 == 0 else "WALK_B", 1, i, True))
    for i in range(STRIP_W - 16, -1, -1):
        walk.append(("WALK_A" if (i // 2) % 2 == 0 else "WALK_B", 1, i, False))
    return {
        "working": [("TYPE_A", 2, 0, False), ("TYPE_B", 2, 0, False)] * 6,
        "waiting-wave": [("WAVE", 4, 0, False), ("STAND", 4, 0, False)] * 4,
        "walking": walk,
        "idle": [("STAND", 38, 0, False), ("BLINK", 2, 0, False)],
        "sleeping": [("SLEEP_A", 10, 0, False), ("SLEEP_B", 10, 0, False)] * 2,
    }


def load_frames():
    src = (ROOT / "windows" / "clawdy" / "src" / "sprite.rs").read_text(encoding="utf-8")
    return {
        name: re.findall(r'"([^"]+)"', body)
        for name, body in re.findall(r"const (\w+): \[&str; H\] = \[(.*?)\];", src, re.S)
    }


def png(path, pixels):
    h, w = len(pixels), len(pixels[0])
    raw = b"".join(b"\0" + b"".join(bytes(p) for p in row) for row in pixels)

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


def render(rows, x_off, mirror, width):
    h = len(rows)
    img = [[BG] * (width * SCALE) for _ in range(h * SCALE)]
    for y, row in enumerate(rows):
        if mirror:
            row = row[::-1]
        for x, c in enumerate(row):
            if c in COLORS:
                for dy in range(SCALE):
                    for dx in range(SCALE):
                        img[y * SCALE + dy][(x + x_off) * SCALE + dx] = COLORS[c]
    return img


def main():
    out = Path(sys.argv[1])
    ffmpeg = sys.argv[2] if len(sys.argv) > 2 else "ffmpeg"
    out.mkdir(parents=True, exist_ok=True)
    frames = load_frames()
    for name, seq in sequences().items():
        width = STRIP_W if name == "walking" else 16
        with tempfile.TemporaryDirectory() as tmp:
            n = 0
            for frame, ticks, x_off, mirror in seq:
                img = render(frames[frame], x_off, mirror, width)
                for _ in range(ticks):  # one image per 100 ms tick
                    png(Path(tmp) / f"f{n:04d}.png", img)
                    n += 1
            subprocess.run(
                [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-framerate", "10",
                 "-i", str(Path(tmp) / "f%04d.png"), "-vf", "split[a][b];[a]palettegen[p];[b][p]paletteuse",
                 "-loop", "0", str(out / f"{name}.gif")],
                check=True,
            )
        print(out / f"{name}.gif")


if __name__ == "__main__":
    main()
