"""Renders every clip of the four atlases in shared/sprites (default, New Year and their compact
versions; prefixes "", "newyear-", "compact-", "compact-newyear-") to a GIF for review (×3, dark ground).

Usage: python tools/preview_gifs.py <out_dir> [ffmpeg_path]
New or changed animations are shown to the user as GIFs before they go into the app.
"""

import json
import re
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GROUND = (0x1F, 0x1F, 0x1F)
SCALE = 3
FPS = 50


def decode(rle: str):
    rows = []
    for row in rle.split("|"):
        out = []
        for n, ch in re.findall(r"(\d*)(\D)", row):
            out += [ch] * (int(n) if n else 1)
        rows.append(out)
    return rows


def png(path: Path, rows, palette):
    h, w = len(rows), len(rows[0])
    pix = [[palette.get(c) or GROUND for c in r] for r in rows]
    big = [[p for p in r for _ in range(SCALE)] for r in pix for _ in range(SCALE)]
    raw = b"".join(b"\0" + b"".join(bytes(p) for p in r) for r in big)

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w * SCALE, h * SCALE, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


def main():
    out = Path(sys.argv[1])
    ffmpeg = sys.argv[2] if len(sys.argv) > 2 else "ffmpeg"
    out.mkdir(parents=True, exist_ok=True)
    for prefix, file in (("", "clawdy.json"), ("newyear-", "clawdy-newyear.json"),
                         ("compact-", "clawdy-compact.json"), ("compact-newyear-", "clawdy-newyear-compact.json")):
        render(json.loads((ROOT / "shared" / "sprites" / file).read_text(encoding="utf-8")), out, prefix, ffmpeg)


def render(atlas, out, prefix, ffmpeg):
    palette = {k: (tuple(int(v[i:i + 2], 16) for i in (1, 3, 5)) if v else None) for k, v in atlas["palette"].items()}
    for name, clip in atlas["clips"].items():
        with tempfile.TemporaryDirectory() as tmp:
            n = 0
            for _ in range(2 if len(clip["frames"]) < 20 else 1):
                for rle, ms in zip(clip["frames"], clip["ms"]):
                    rows = decode(rle)
                    for _ in range(max(1, round(ms * FPS / 1000))):
                        png(Path(tmp) / f"f{n:04d}.png", rows, palette)
                        n += 1
            subprocess.run(
                [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-framerate", str(FPS),
                 "-i", str(Path(tmp) / "f%04d.png"), "-vf", "split[a][b];[a]palettegen[p];[b][p]paletteuse",
                 "-loop", "0", str(out / f"{prefix}{name}.gif")],
                check=True,
            )
        print(out / f"{name}.gif")


if __name__ == "__main__":
    main()
