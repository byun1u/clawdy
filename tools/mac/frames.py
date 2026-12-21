#!/usr/bin/env python3
"""Reads a recording of the screen's top strip frame by frame: the pet's copy against the menu
bar of a full-screen app (docs/macos.md §1.1).

Record with `screencapture -x -v -V <seconds> -R0,0,<display width pt>,150 file.mov` while the
mouse is put at the top edge and away again (tools/mac/move.swift), a full-screen app in front.
Needs ffmpeg, numpy; a display at 2 px per point without a notch (the bar is told by its black
rows, the pet by its orange).

usage: frames.py <file.mov> [--pet <x0,x1 pt>] [--bar <pt>] [--dump]
Per reveal and hide: when the bar started and ended its slide, when the pet's copy showed and
went, and the two against each other in ms (a frame at 60 fps is 16.7 ms).
"""
import subprocess, sys, re
import numpy as np

args = sys.argv[1:]
path = args[0]
def opt(name, default):
    return args[args.index(name) + 1] if name in args else default
pet0, pet1 = [float(v) for v in opt("--pet", "690,850").split(",")]
bar_pt = float(opt("--bar", "30"))

probe = subprocess.run(["ffmpeg", "-hide_banner", "-i", path], capture_output=True, text=True).stderr
w, h = [int(v) for v in re.search(r", (\d+)x(\d+)", probe).groups()]
p = subprocess.run(
    ["ffmpeg", "-hide_banner", "-loglevel", "info", "-i", path, "-vf", "showinfo",
     "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
    capture_output=True)
times = [float(t) for t in re.findall(r"pts_time:([0-9.]+)", p.stderr.decode())]
raw = np.frombuffer(p.stdout, dtype=np.uint8)
n = raw.size // (w * h * 3)
frames = raw[: n * w * h * 3].reshape(n, h, w, 3)
times = times[:n]
bar_px = int(bar_pt * 2)

rows = []
for t, f in zip(times, frames):
    f = f.astype(np.int16)
    # the menu bar over a full-screen app is black: black rows at the right end, from the top
    right = f[: bar_px + 8, w - 500 : w - 300].max(axis=2)
    dark = (right < 10).mean(axis=1) > 0.6
    # the bar slides down from the top: count the black rows (its part that is in)
    bar = int(dark[:bar_px].sum())
    # the pet: its orange
    reg = f[: bar_px + 4, int(pet0 * 2) : int(pet1 * 2)]
    r, g, b = reg[..., 0], reg[..., 1], reg[..., 2]
    pet = int(((r > 150) & (g > 60) & (g < 150) & (b < 120) & (r - b > 70)).sum())
    rows.append((t, None, bar, pet))

if "--dump" in args:
    for t, _, bar, pet in rows:
        print(f"{t:8.4f}  bar {bar:3d}  pet {pet:5d}")

petmax = max(r[3] for r in rows) or 1
full = max(r[2] for r in rows)

def first(i0, cond):
    for i in range(i0, len(rows)):
        if cond(rows[i]):
            return i
    return None

print(f"{n} frames, {w}x{h}, pet at most {petmax} px, bar down = {full} black rows")
i, k = 0, 0
stats = {"in": [], "in_start": [], "out": [], "out_start": []}
while True:
    up = first(i, lambda r: r[2] == 0 and r[3] == 0)
    if up is None:
        break
    b0 = first(up, lambda r: r[2] > 0)
    if b0 is None:
        break
    b1 = first(b0, lambda r: r[2] >= full - 1)
    p0 = first(up, lambda r: r[3] > 0.05 * petmax)
    p1 = first(up, lambda r: r[3] >= 0.6 * petmax)
    if None in (b1, p0, p1):
        break
    k += 1
    ms = lambda j: (rows[j][0] - rows[b0][0]) * 1000
    stats["in"].append(ms(p0) - ms(b1)); stats["in_start"].append(ms(p0))
    print(f"reveal {k}: bar starts {rows[b0][0]:8.4f} s, down after {ms(b1):6.1f} ms | pet first seen {ms(p0):6.1f}, "
          f"full {ms(p1):6.1f} ms after the bar started | pet after bar down: {ms(p0) - ms(b1):+6.1f} ms")
    u0 = first(max(b1, p1), lambda r: r[2] < full - 1)
    if u0 is None:
        break
    u1 = first(u0, lambda r: r[2] == 0)
    q0 = first(p1, lambda r: r[3] < 0.6 * petmax)
    q1 = first(p1, lambda r: r[3] <= 0.05 * petmax)
    if None in (u1, q0, q1):
        break
    ms = lambda j: (rows[j][0] - rows[u0][0]) * 1000
    stats["out"].append(ms(q1) - ms(u1)); stats["out_start"].append(ms(q1))
    print(f"hide   {k}: bar leaves {rows[u0][0]:8.4f} s, gone after {ms(u1):6.1f} ms | pet fading {ms(q0):6.1f}, "
          f"gone {ms(q1):6.1f} ms after the bar started to leave | pet after bar gone: {ms(q1) - ms(u1):+6.1f} ms")
    i = max(u1, q1)
for key, label in [("in", "pet shows after the bar is down"), ("in_start", "pet shows after the bar starts"),
                   ("out", "pet gone after the bar is gone"), ("out_start", "pet gone after the bar starts to leave")]:
    v = stats[key]
    if v:
        print(f"{label:42s}: n {len(v)}  min {min(v):+7.1f}  mean {sum(v)/len(v):+7.1f}  max {max(v):+7.1f} ms")
