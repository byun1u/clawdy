#!/usr/bin/env python3
"""Compares when the app showed each frame with the atlas' frame times.

usage: frame_times.py <log with "clawdy frame <us> <clip> <frame>" lines> <atlas.json> [typing speed]
For each pair of frames one after the other in the same clip: how long the first one was shown,
against its time in the atlas (typing: times the speed, cut to whole ms as the player does).
"""
import json, sys, collections
log, atlas = sys.argv[1], json.load(open(sys.argv[2]))["clips"]
speed = float(sys.argv[3]) if len(sys.argv) > 3 else 1.0
rows = []
for line in open(log, errors="replace"):
    p = line.split()
    if len(p) == 5 and p[0] == "clawdy" and p[1] == "frame":
        rows.append((int(p[2]), p[3], int(p[4])))
dev = collections.defaultdict(list)
for (t0, c0, f0), (t1, c1, f1) in zip(rows, rows[1:]):
    ms = atlas[c0]["ms"]
    n = len(ms)
    # the next frame of the same clip (a loop goes back to the first)
    if c1 != c0 or f1 != (f0 + 1) % n:
        continue
    want = int(ms[f0] * speed) if c0 == "typing" else ms[f0]
    dev[c0].append((t1 - t0) / 1000 - want)
print(f"{len(rows)} frames shown")
for clip, d in dev.items():
    d.sort()
    n = len(d)
    mean = sum(d) / n
    print(f"{clip:14s} n {n:5d}  shown longer than the atlas says by: min {d[0]:+7.3f}  median {d[n // 2]:+7.3f}  "
          f"mean {mean:+7.3f}  p95 {d[int(n * 0.95)]:+7.3f}  max {d[-1]:+7.3f} ms")
