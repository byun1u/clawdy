"""Builds the New Year atlas from the default one: every clip dressed in a knitted beanie and a
red-green striped scarf, plus `hat_fall` and a New Year `knocked` (the beanie flies off).

    python tools/newyear_atlas.py [sprites_dir]

Reads <sprites_dir>/clawdy.json, writes <sprites_dir>/clawdy-newyear.json (default: shared/sprites).
Cells: 'h' beanie/scarf red, 'c' beanie cuff, 'w' white (pompom, knit stripe), 'G' scarf green.
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
H = 38
NEW_COLOURS = {"h": "#D63B3B", "c": "#A82A2A", "w": "#F2F2F2", "G": "#2E8B57"}


# ---------------------------------------------------------------- atlas rows (run-length encoded)
def decode(rle, w):
    return [''.join(ch * (int(n) if n else 1) for n, ch in re.findall(r'(\d*)(\D)', r)).ljust(w, '.')
            for r in rle.split('|')]


def encode(rows):
    out = []
    for row in rows:
        parts, i = [], 0
        while i < len(row):
            j = i
            while j < len(row) and row[j] == row[i]:
                j += 1
            parts.append((str(j - i) if j - i > 1 else '') + row[i])
            i = j
        out.append(''.join(parts))
    return '|'.join(out)


def grid(f):
    return [list(r) for r in f]


def rows_of(g):
    return [''.join(r) for r in g]


# ---------------------------------------------------------------- the dresser
def pets(g):
    """Connected components of pet cells (body, shade, eyes) big enough to be a pet."""
    W = len(g[0]); seen = set(); out = []
    for y in range(H):
        for x in range(W):
            if (x, y) in seen or g[y][x] not in 'oOk':
                continue
            st = [(x, y)]; seen.add((x, y)); comp = []
            while st:
                cx, cy = st.pop(); comp.append((cx, cy))
                for nx, ny in ((cx + 1, cy), (cx - 1, cy), (cx, cy + 1), (cx, cy - 1)):
                    if 0 <= nx < W and 0 <= ny < H and (nx, ny) not in seen and g[ny][nx] in 'oOk':
                        seen.add((nx, ny)); st.append((nx, ny))
            if len(comp) >= 150:
                out.append(set(comp))
    return out


def runs(xs):
    xs = sorted(xs); out, cur = [], [xs[0]]
    for a in xs[1:]:
        if a == cur[-1] + 1:
            cur.append(a)
        else:
            out.append(cur); cur = [a]
    out.append(cur)
    return out


def anatomy(g, comp, from_eyes=False):
    """Head top row, head left/right, eye row, facing (-1 left, 1 right, 0 front)."""
    rows = {}
    for x, y in comp:
        rows.setdefault(y, []).append(x)
    top = None
    eye_cells = [(x, y) for x, y in comp if g[y][x] == 'k']
    if eye_cells and from_eyes:
        # the head's top: straight up from the eyes (raised arms beside the head do not count)
        cs = set(comp)
        ex = min(x for x, _ in eye_cells) + 1
        y = min(y for _, y in eye_cells)
        while (ex, y - 1) in cs:
            y -= 1
        top = y
    if top is None:
        top = next((y for y in sorted(rows) if max(map(len, runs(rows[y]))) >= 15), None)
    if top is None:  # small/flat pose: take the widest row
        top = max(rows, key=lambda y: len(rows[y]))
    head = max(runs(rows[top]), key=len); L, R = head[0], head[-1]
    # an arm raised beside the head is not the head: an overshoot of 5+ columns past the torso
    # (the lowest wide row) on one side is cut off
    for y in sorted(rows, reverse=True):
        t = max(runs(rows[y]), key=len)
        if len(t) >= 15:
            if t[0] - L >= 5:
                L = t[0]
            if R - t[-1] >= 5:
                R = t[-1]
            break
    eyes = [y for x, y in comp if g[y][x] == 'k']
    ey = max(eyes) if eyes else top + 6
    probe = min(top + 3, H - 1)
    right_shade = g[probe][R] == 'O' and g[probe][R - 1] == 'O'
    left_shade = g[probe][L] == 'O' and g[probe][L + 1] == 'O'
    facing = -1 if right_shade else (1 if left_shade else 0)
    return top, L, R, ey, facing


HEAD = None  # (L, R) of the head being dressed: beanie cells beside it never cover an arm


def put(g, x, y, v):
    if 0 <= y < H and 0 <= x < len(g[0]):
        if HEAD and not (HEAD[0] <= x <= HEAD[1]) and g[y][x] in 'oOk':
            return
        g[y][x] = v


def beanie(g, top, L, R, facing, dy=0, dx=0):
    """Knitted beanie: ribbed cuff (2 rows), a dome with a white knit stripe, white pompom."""
    t = top + dy
    for y in (t - 2, t - 1):
        for x in range(L - 1, R + 2):
            put(g, x + dx, y, 'c' if (x - L) % 2 == 0 else 'h')
    widths = [(L + 1, R - 1), (L + 2, R - 2), (L + 4, R - 4), (L + 7, R - 7)]
    for i, (a, b) in enumerate(widths):
        y = t - 3 - i
        for x in range(a, b + 1):
            put(g, x + dx, y, 'w' if i == 1 else 'h')
    cx = (L + R) // 2 + dx - facing  # the pompom leans a little to the back
    for y in range(t - 9, t - 6):
        for x in range(cx - 2, cx + 2):
            put(g, x, y, 'w')


def scarf(g, comp, L, R, ey, facing, flutter=0):
    """Scarf wrapped around the body under the eyes (body columns only, never on the arms),
    with a tail hanging at the side (at the back in 3/4 view)."""
    for y in range(ey + 1, ey + 4):
        for x in range(L, R + 1):
            if (x, y) in comp and g[y][x] in 'oO':
                g[y][x] = 'h' if ((x - L) // 3) % 2 == 0 else 'G'
    tx = R - 3 + flutter if facing == -1 else (L - flutter if facing == 1 else R - 7)
    for i, y in enumerate(range(ey + 4, ey + 10)):
        off = (flutter if i >= 3 else 0) * (1 if facing != 1 else -1)
        for x in range(tx + off, tx + off + 4):
            put(g, x, y, 'h' if (i // 2) % 2 == 0 else 'G')
    y = ey + 10
    for x in range(tx, tx + 4):
        if (x - tx) % 2 == 0:
            put(g, x + (flutter if facing != 1 else -flutter), y, 'G')


def dress(f, hat=True, hat_dy=0, hat_dx=0, flutter=0, from_eyes=False):
    global HEAD
    g = grid(f)
    for comp in pets(g):
        top, L, R, ey, facing = anatomy(g, comp, from_eyes)
        scarf(g, comp, L, R, ey, facing, flutter)
        if hat:
            HEAD = (L, R)
            beanie(g, top, L, R, facing, hat_dy, hat_dx)
            HEAD = None
    return rows_of(g)


def hat_on_floor(f, x0):
    g = grid(f)
    for y in (H - 2, H - 1):
        for x in range(x0, x0 + 12):
            put(g, x, y, 'c' if (x - x0) % 2 == 0 else 'h')
    for x in range(x0 + 2, x0 + 10):
        put(g, x, H - 3, 'h')
    for x in range(x0 + 4, x0 + 8):
        put(g, x, H - 4, 'w')
    return rows_of(g)


def look(f, dx):
    g = grid(f)
    eyes = [(x, y) for y in range(H) for x in range(len(g[0])) if g[y][x] == 'k']
    for x, y in eyes:
        g[y][x] = 'o'
    for x, y in eyes:
        put(g, x + dx, y, 'k')
    return rows_of(g)


# ---------------------------------------------------------------- clips
def dress_clip(name, frames):
    if name == 'walk':
        return [dress(f, flutter=(1 if i % 2 else 2)) for i, f in enumerate(frames)]
    if name in ('lie_down', 'sleep', 'wake_up'):
        def covered(i):  # asleep: the beanie slides over the eyes
            return (name == 'sleep' or (name == 'lie_down' and i == len(frames) - 1)
                    or (name == 'wake_up' and i == 0))
        return [dress(f, hat_dy=3 if covered(i) else 0) for i, f in enumerate(frames)]
    if name == 'done':
        tops = [anatomy(grid(f), pets(grid(f))[0], True)[0] for f in frames]
        base = tops[-1]  # the standing pose the jump lands in
        out = []
        for f, t in zip(frames, tops):
            # the beanie (9 rows above the head) stays inside the frame: frames with the head
            # above row 9 move down, so the New Year jump is a bit lower
            shift = max(0, 9 - t)
            if shift:
                f = ['.' * len(f[0])] * shift + list(f[:-shift])
                t += shift
            lift = base - t
            fly = min(lift * 2, t - 9) if lift >= 2 else 0  # the beanie flies up with the jump
            out.append(dress(f, hat_dy=-fly, flutter=1 if lift else 0, from_eyes=True))
        return out
    return [dress(f) for f in frames]


def hat_fall(stand, squash):
    g0 = grid(stand)
    _, _, R, _, _ = anatomy(g0, pets(g0)[0])
    floor_x = min(R + 2, 52 - 12)
    return [
        (dress(stand), 400),
        (dress(stand, hat_dx=2, hat_dy=1), 200),
        (dress(stand, hat_dx=6, hat_dy=3), 150),
        (dress(stand, hat_dx=9, hat_dy=9), 120),
        (hat_on_floor(look(dress(stand, hat=False), 1), floor_x), 800),
        (hat_on_floor(dress(squash, hat=False), floor_x), 180),
        (dress(stand, hat_dy=-3), 150),
        (dress(stand), 400),
    ]


def rot(b, k):
    """Turns a block 90 degrees clockwise k times."""
    for _ in range(k % 4):
        b = [''.join(r) for r in zip(*b[::-1])]
    return b


def knocked(frames, ms, dx, stand, squash):
    """The default `knocked` clip re-dressed: the beanie flies off at the hit and lands beside the
    pet; it sits up, picks the beanie up and puts it back on; the scarf flutters while it tumbles
    and shakes the dust off. Frame offsets (dx) follow the default clip."""
    W = len(stand[0])
    top = min(y for y, r in enumerate(stand) if r.strip('.'))
    dressed = dress(stand)
    hat = [(x, y, dressed[y][x]) for y in range(top) for x in range(W) if dressed[y][x] in 'hcw']
    # the armless body: the columns of the legs' row
    legs = [x for x in range(W) if stand[-3][x] != '.']
    x0, x1 = min(legs), max(legs)
    body = [''.join(stand[y][x] if x0 <= x <= x1 and y >= top else '.' for x in range(W)) for y in range(H)]
    scarfed = [r[x0:x1 + 1] for r in dress(body, hat=False, flutter=2)[top:H - 2]]

    def with_hat(f, hx, hy):
        g = grid(f)
        for x, y, c in hat:
            if 0 <= x + hx < W and 0 <= y + hy < H:
                g[y + hy][x + hx] = c
        return rows_of(g)

    def tumble(f, k):
        # where the default frame drew the turned body, the turned body with its scarf
        cells = [(x, y) for y, r in enumerate(f) for x, c in enumerate(r) if c in 'oOk']
        bx = min(x for x, _ in cells); by = min(y for _, y in cells)
        g = grid(f)
        for y, r in enumerate(rot(scarfed, k)):
            for x, c in enumerate(r):
                if c != '.' and 0 <= by + y < H and 0 <= bx + x < W:
                    g[by + y][bx + x] = c
        return rows_of(g)

    floor_x = W - 13
    end = dx[-1]
    out = [(with_hat(dress(frames[0], hat=False), 1, -2), ms[0], dx[0])]
    for i, (hx, hy) in zip((1, 2, 3), ((4, -3), (7, -3), (10, -1))):
        out.append((with_hat(tumble(frames[i], i), hx, hy), ms[i], dx[i]))
    for i in (4, 5):
        out.append((hat_on_floor(tumble(frames[i], 3), floor_x), ms[i], dx[i]))
    out += [
        (hat_on_floor(dress(squash, hat=False), floor_x), ms[6], end),
        (hat_on_floor(dress(stand, hat=False), floor_x), ms[7], end),
        (hat_on_floor(dress(squash, hat=False), floor_x), 180, end),   # picks the beanie up
        (dress(stand, hat_dy=-3), 150, end),
        (dress(stand), 140, end),
    ]
    for j, i in enumerate(range(8, len(frames) - 1)):
        out.append((dress(frames[i], flutter=1 + j % 2), ms[i], dx[i]))
    out.append((dress(stand), ms[-1], end))
    return out


def build(default):
    rows = {k: [decode(f, c['w']) for f in c['frames']] for k, c in default['clips'].items()}
    out = {}
    for name, c in default['clips'].items():
        if name != 'knocked':
            out[name] = {**c, 'frames': [encode(f) for f in dress_clip(name, rows[name])]}
    stand, squash = rows['idle'][0], rows['wave'][0]
    W = default['clips']['idle']['w']
    fall = hat_fall(stand, squash)
    out['hat_fall'] = {'w': W, 'h': H, 'ms': [m for _, m in fall], 'frames': [encode(f) for f, _ in fall]}
    if 'knocked' in rows:
        c = default['clips']['knocked']
        k = knocked(rows['knocked'], c['ms'], c['dx'], stand, squash)
        out['knocked'] = {'w': W, 'h': H, 'ms': [m for _, m, _ in k], 'dx': [d for _, _, d in k],
                          'frames': [encode(f) for f, _, _ in k]}
    return {**default, 'palette': {**default['palette'], **NEW_COLOURS}, 'clips': out}


def main():
    sprites = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'shared' / 'sprites'
    default = json.loads((sprites / 'clawdy.json').read_text(encoding='utf-8'))
    atlas = build(default)
    (sprites / 'clawdy-newyear.json').write_text(json.dumps(atlas, separators=(',', ':'), ensure_ascii=False),
                                                 encoding='utf-8', newline='\n')
    print(sprites / 'clawdy-newyear.json', len(atlas['clips']), 'clips')


if __name__ == '__main__':
    main()
