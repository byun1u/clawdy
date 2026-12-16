"""Compact (3/4) pet for small and side taskbars, made from the full atlases by the same rules
as the full pet, and checked frame by frame.

    python tools/compact_atlas.py [sprites_dir]

Reads clawdy.json and clawdy-newyear.json, writes clawdy-compact.json and
clawdy-newyear-compact.json (default dir: shared/sprites). Fails on any check problem other than
the known ones (the second pet entering the needs-permission scene, cut by the frame edge).

Rules
- A pet (a part with eyes) loses one column and one row in every four, counted symmetrically from
  its two eyes: each 3x3 eye loses its middle line (2x2, both alike). Leg columns and the 2-px
  shade column are never dropped, so legs stay 2 px and the shade stays 2 px. A pet lying on its
  side (eyes one above the other) is scaled turned upright.
- A part without eyes that also appears attached to a pet (a beanie that flies off) reuses the shape
  it has on the pet; other parts (laptop) are scaled from their own corner; bits under 14 cells
  (z letters, confetti) keep their size.
- Every identical part of the original gives one identical compact part in every frame.
- Per-frame offsets (`dx`) and scene anchors are scaled by 3/4 too.
"""
import json, re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "shared" / "sprites"
HAT = set('hcw')


def decode(rle):
    return [''.join(ch * (int(n) if n else 1) for n, ch in re.findall(r'(\d*)(\D)', r)) for r in rle.split('|')]


def encode(rows):
    out = []
    for r in rows:
        s, i = '', 0
        while i < len(r):
            j = i
            while j < len(r) and r[j] == r[i]:
                j += 1
            s += (str(j - i) if j - i > 1 else '') + r[i]
            i = j
        out.append(s)
    return '|'.join(out)


def components(rows):
    H, W = len(rows), len(rows[0])
    seen, comps = set(), []
    for y in range(H):
        for x in range(W):
            if rows[y][x] == '.' or (x, y) in seen:
                continue
            stack, comp = [(x, y)], []
            seen.add((x, y))
            while stack:
                cx, cy = stack.pop(); comp.append((cx, cy))
                for dx in (-1, 0, 1):
                    for dy in (-1, 0, 1):
                        nx, ny = cx + dx, cy + dy
                        if 0 <= nx < W and 0 <= ny < H and rows[ny][nx] != '.' and (nx, ny) not in seen:
                            seen.add((nx, ny)); stack.append((nx, ny))
            comps.append(comp)
    return comps


def groups(cells):
    cells = set(cells); out = []
    while cells:
        stack = [cells.pop()]; g = set(stack)
        while stack:
            cx, cy = stack.pop()
            for n in ((cx + 1, cy), (cx - 1, cy), (cx, cy + 1), (cx, cy - 1)):
                if n in cells:
                    cells.remove(n); g.add(n); stack.append(n)
        out.append(g)
    return sorted(out, key=lambda g: min(x for x, _ in g))


def pattern(cells, rows):
    """Translation-free key of a set of cells."""
    x0 = min(x for x, _ in cells); y0 = min(y for _, y in cells)
    return tuple(sorted((x - x0, y - y0, rows[y][x]) for x, y in cells))


def axis_map(lo, hi, dropped, origin, origin_to):
    out, pos = {}, origin_to
    for v in range(origin, hi + 1):
        if not dropped(v):
            out[v] = pos; pos += 1
    pos = origin_to - 1
    for v in range(origin - 1, lo - 1, -1):
        if not dropped(v):
            out[v] = pos; pos -= 1
    return out


def protected_columns(comp, rows):
    xs = sorted({x for x, _ in comp}); ys = sorted({y for _, y in comp})
    cells = set(comp)
    shade = {x for x in xs if all(rows[y][x] in 'O.' for y in ys if (x, y) in cells)
             and any(rows[y][x] == 'O' for y in ys if (x, y) in cells)}
    legs = set()
    bottom = ys[-1]
    ends = range(bottom - 4, bottom + 1)
    top_runs = []
    for x in xs + [None]:
        if x is not None and (x, ys[0]) in cells and rows[ys[0]][x] in 'oO':
            if top_runs and top_runs[-1][-1] == x - 1:
                top_runs[-1].append(x)
            else:
                top_runs.append([x])
    if len(top_runs) >= 3 and all(len(r) <= 3 for r in top_runs):  # upside down: legs on top
        ends = range(ys[0], ys[0] + 5)
    for y in ends:
        run = [x for x in xs if (x, y) in cells]
        cur = []
        for x in run + [None]:
            if x is not None and (not cur or x == cur[-1] + 1):
                cur.append(x); continue
            if cur and len(cur) <= 2:
                legs.update(cur)
            cur = [x] if x is not None else []
    return shade | legs


HAT_SHAPES = {}   # original beanie pattern -> compact beanie pattern (from beanies on a pet)


def scale_pet(comp, rows):
    eyes = groups([(x, y) for x, y in comp if rows[y][x] == 'k'])
    if len(eyes) >= 2:
        xa = {x for x, _ in eyes[0]}; xb = {x for x, _ in eyes[-1]}
        if xa & xb:  # eyes one above the other: the pet lies on its side; scale it turned upright
            t_rows = [''.join(rows[y][x] if y < len(rows) else '.' for y in range(len(rows)))
                      for x in range(len(rows[0]))]
            out = scale_upright([(y, x) for x, y in comp], t_rows)
            return {(y, x): ch for (x, y), ch in out.items()}
    return scale_upright(comp, rows)


def scale_upright(comp, rows):
    eyes = groups([(x, y) for x, y in comp if rows[y][x] == 'k'])
    xs = [x for x, _ in comp]; ys = [y for _, y in comp]
    keep = protected_columns(comp, rows)
    left = min(x for x, _ in eyes[0]); right = max(x for x, _ in eyes[-1])
    top = min(y for g in eyes for _, y in g)
    mid = (left + right) / 2
    dropped = {x for x in range(min(xs), max(xs) + 1)
               if x not in keep and ((x - left) % 4 == 1 if x <= mid else (right - x) % 4 == 1)}
    # every eye loses exactly one column: its middle one, or another one when the middle is a leg
    for g in eyes:
        cols = sorted({x for x, _ in g})
        if len(cols) < 3:
            continue
        dropped -= set(cols)
        choice = [cols[1]] + [c for c in (cols[0], cols[2]) if c not in keep]
        dropped.add(next((c for c in choice if c not in keep), cols[1]))
    drop_x = lambda x: x in dropped
    drop_y = lambda y: (y - top) % 4 == 1
    mx = axis_map(min(xs), max(xs), drop_x, left, round(left * 0.75))
    my = axis_map(min(ys), max(ys), drop_y, top, round(top * 0.75))
    out = {(mx[x], my[y]): rows[y][x] for x, y in comp if x in mx and y in my}
    hat = [(x, y) for x, y in comp if rows[y][x] in HAT]
    if hat:
        ckey = [(mx[x], my[y], rows[y][x]) for x, y in hat if x in mx and y in my]
        x0 = min(c[0] for c in ckey); y0 = min(c[1] for c in ckey)
        HAT_SHAPES.setdefault(pattern(hat, rows), tuple(sorted((x - x0, y - y0, ch) for x, y, ch in ckey)))
    return out


def scale_part(comp, rows):
    xs = [x for x, _ in comp]; ys = [y for _, y in comp]
    x0, y0 = min(xs), min(ys)
    bx, by = round(x0 * 0.75), round(y0 * 0.75)
    if len(comp) < 14:  # z letters, confetti: full size
        return {(bx + x - x0, by + y - y0): rows[y][x] for x, y in comp}
    key = pattern(comp, rows)
    if key in HAT_SHAPES:  # a beanie off the head: the same shape it has on the head
        return {(bx + dx, by + dy): ch for dx, dy, ch in HAT_SHAPES[key]}
    drop = lambda v, o: (v - o) % 4 == 3
    mx = axis_map(x0, max(xs), lambda x: drop(x, x0), x0, bx)
    my = axis_map(y0, max(ys), lambda y: drop(y, y0), y0, by)
    return {(mx[x], my[y]): rows[y][x] for x, y in comp if x in mx and y in my}


def down(rows, log):
    H, W = len(rows), len(rows[0])
    h, w = round(H * 0.75), round(W * 0.75)
    grid = [['.'] * w for _ in range(h)]
    for comp in sorted(components(rows), key=len):
        has_eyes = any(rows[y][x] == 'k' for x, y in comp)
        cells = scale_pet(comp, rows) if has_eyes else scale_part(comp, rows)
        for (x, y), ch in cells.items():
            if 0 <= x < w and 0 <= y < h:
                grid[y][x] = ch
        if cells:
            x0 = min(x for x, _ in cells); y0 = min(y for _, y in cells)
            log.append((pattern(comp, rows), tuple(sorted((x - x0, y - y0, ch) for (x, y), ch in cells.items())), has_eyes))
    return [''.join(r) for r in grid]


def check(name, clips):
    """Frame-by-frame check: eyes alike and at most 2x2, no 1-px legs."""
    problems = []
    for clip, frames in clips.items():
        for i, rows in enumerate(frames):
            for comp in components(rows):
                eyes = groups([(x, y) for x, y in comp if rows[y][x] == 'k'])
                if not eyes:
                    continue
                if len({pattern(g, rows) for g in eyes}) > 1:
                    problems.append(f"{name} {clip}[{i}]: eyes differ {[len(g) for g in eyes]}")
                for g in eyes:
                    gx = {x for x, _ in g}; gy = {y for _, y in g}
                    if len(gx) > 2 or len(gy) > 2:
                        problems.append(f"{name} {clip}[{i}]: eye {len(gx)}x{len(gy)}")
                ys = [y for _, y in comp]
                for y in range(max(ys) - 3, max(ys) + 1):
                    run = sorted(x for x, yy in comp if yy == y)
                    cur = []
                    for x in run + [None]:
                        if x is not None and (not cur or x == cur[-1] + 1):
                            cur.append(x); continue
                        if cur and len(cur) == 1 and rows[y][cur[0]] in 'oO':
                            problems.append(f"{name} {clip}[{i}]: 1-px leg at x{cur[0]} y{y}")
                        cur = [x] if x is not None else []
    return problems


KNOWN = ("attention_scene[9]", "attention_scene[10]", "attention_scene[46]")


def main():
    sprites = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT
    report = []
    for name in ("clawdy.json", "clawdy-newyear.json"):
        atlas = json.loads((sprites / name).read_text(encoding='utf-8'))
        originals = {k: [decode(f) for f in c['frames']] for k, c in atlas['clips'].items()}
        for _ in range(2):  # the first pass learns the beanie shapes on the head
            log, clips = [], {}
            for k, frames in originals.items():
                clips[k] = [down(f, log) for f in frames]
        seen = {}
        for okey, ckey, pet in log:
            seen.setdefault(okey, set()).add(ckey)
        for okey, cs in seen.items():
            if len(cs) > 1:
                report.append(f"{name}: one original part ({len(okey)} cells) gives {len(cs)} different compact shapes")
        report += check(name, clips)
        out_clips = {}
        for k, c in atlas['clips'].items():
            fr = clips[k]
            out_clips[k] = {**c, 'w': len(fr[0][0]), 'h': len(fr[0]), 'frames': [encode(f) for f in fr]}
            if 'anchor' in c:
                out_clips[k]['anchor'] = round(c['anchor'] * 0.75)
            if 'dx' in c:
                out_clips[k]['dx'] = [round(d * 0.75) for d in c['dx']]
        out = {**atlas, 'clips': out_clips}
        target = sprites / name.replace('.json', '-compact.json')
        target.write_text(json.dumps(out, separators=(',', ':'), ensure_ascii=False), encoding='utf-8', newline='\n')
        print(target)
    unknown = [r for r in report if not any(k in r for k in KNOWN)]
    print("\n".join(unknown) if unknown else "all checks passed", f"({len(report) - len(unknown)} known)")
    sys.exit(1 if unknown else 0)


if __name__ == '__main__':
    main()
