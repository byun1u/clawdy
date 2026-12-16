"""Renders the animated GIFs for the README from the sprite atlases (the same frames the app
draws), on a dark Windows 11 taskbar, with the app's speech bubbles.

Usage: python tools/readme_media.py [out_dir]      (default docs/media; needs Pillow)
Bubbles use Segoe UI Semibold (Windows). Screenshots of the list and the menu are taken from
the running app separately (list-*.png, menu-*.png).
"""

import json
import random
import re
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
S = 3                      # screen pixels per sprite cell (like a 300 % display)
W_CELLS = 170              # scene width in cells
SKY = 34                   # cells of desktop above the taskbar (room for the bubble)
BAR = 48                   # taskbar height in cells (Windows 11 default)
HOME = W_CELLS - 52 - 46   # the pet's home x (right of the icons, left of the tray)
DESK = (24, 28, 36)
BAR_BG = (32, 32, 32)
BAR_EDGE = (52, 52, 52)
BUBBLE_BG = (43, 43, 43)
BUBBLE_FG = (242, 242, 242)
ICON = (90, 120, 170)
ICON_NEW = (200, 120, 80)
FONT = "C:/Windows/Fonts/seguisb.ttf"
CLOCK_FONT = "C:/Windows/Fonts/segoeui.ttf"

TEXT = {
    "en": {"waiting": "Waiting for you", "attention": "Needs your approval", "error": "Error",
           "waiting_many": "Waiting for you · 2 chats"},
    "uk": {"waiting": "Чекаю на тебе", "attention": "Потрібен твій дозвіл", "error": "Помилка",
           "waiting_many": "Чекаю на тебе · чатів: 2"},
}


def load(name):
    atlas = json.loads((ROOT / "shared" / "sprites" / name).read_text(encoding="utf-8"))
    pal = {k: (tuple(int(v[i:i + 2], 16) for i in (1, 3, 5)) if v else None) for k, v in atlas["palette"].items()}
    clips = {}
    for cname, c in atlas["clips"].items():
        frames = []
        for rle in c["frames"]:
            rows = []
            for r in rle.split("|"):
                rows.append("".join(ch * (int(n) if n else 1) for n, ch in re.findall(r"(\d*)(\D)", r)))
            frames.append(rows)
        clips[cname] = {"frames": frames, "ms": c["ms"], "anchor": c.get("anchor", 0), "w": c["w"],
                        "dx": c.get("dx")}
    return clips, pal


def save_gif(images, durations, path):
    """GIF delays are in 1/100 s and browsers slow down anything under 20 ms: round each frame to
    10 ms carrying the remainder over, so the whole clip keeps the app's pace (83 ms frames become
    80, 80, 90, ... instead of all 80)."""
    out, carry = [], 0.0
    for ms in durations:
        want = ms + carry
        cs = max(2, round(want / 10))
        carry = want - cs * 10
        out.append(cs * 10)
    images[0].save(path, save_all=True, append_images=images[1:], duration=out, loop=0, optimize=True)


class Scene:
    def __init__(self, clips, pal, lang="en", snow=False, width=W_CELLS, bar=BAR):
        self.clips, self.pal, self.t = clips, pal, TEXT[lang]
        self.width, self.bar = width, bar
        self.frames, self.x, self.snow = [], HOME, snow
        self.icons = []  # taskbar icons: (x in cells, size in cells), drawn left of the pet
        self.flakes = [[random.uniform(0, W_CELLS), random.uniform(0, SKY + bar), random.uniform(4, 8)] for _ in range(10)]
        self.font = ImageFont.truetype(FONT, 13 * S)
        self.clock = ImageFont.truetype(CLOCK_FONT, 12 * S)

    # -- building ----------------------------------------------------------------------------
    def play(self, clip, loops=1, bubble=None, mirror=False, speed=1.0):
        c = self.clips[clip]
        for _ in range(loops):
            for i in range(len(c["frames"])):
                dx = c["dx"][i] if c.get("dx") else 0
                self.frames.append((clip, i, self.x + dx, mirror, int(c["ms"][i] / speed), bubble,
                                    list(self.icons)))
            if c.get("dx"):
                self.x += c["dx"][-1]  # it stays where the clip leaves it

    def hold(self, clip, frame, ms, bubble=None, mirror=False):
        self.frames.append((clip, frame, self.x, mirror, ms, bubble, list(self.icons)))

    def walk_to(self, x, bubble=None):
        d = -1 if x < self.x else 1
        n = len(self.clips["walk"]["frames"])
        i = 0
        while (self.x - x) * d < 0:
            self.x += d * 2
            self.frames.append(("walk", i % n, self.x, d > 0, self.clips["walk"]["ms"][i % n], bubble,
                                list(self.icons)))
            i += 1

    # -- drawing -----------------------------------------------------------------------------
    def base(self, icons=()):
        img = Image.new("RGB", (self.width * S, (SKY + self.bar) * S), DESK)
        d = ImageDraw.Draw(img)
        top = SKY * S
        d.rectangle((0, top, img.width, img.height), fill=BAR_BG)
        d.line((0, top, img.width, top), fill=BAR_EDGE, width=1)
        for i, (x, size) in enumerate(icons):
            cy = SKY + self.bar // 2
            d.rounded_rectangle(((x - size / 2) * S, (cy - size / 2) * S, (x + size / 2) * S, (cy + size / 2) * S),
                                3 * S, fill=ICON_NEW if i == len(icons) - 1 and len(icons) > 3 else ICON)
        # the tray on the right: chevron and clock
        cx = (self.width - 22) * S
        mid = top + self.bar // 2 * S
        d.text((cx - 14 * S, mid), "^", font=self.clock, fill=(200, 200, 200), anchor="mm")
        if self.bar >= 40:
            d.text((cx + 6 * S, mid - 7 * S), "12:00", font=self.clock, fill=(230, 230, 230), anchor="mm")
            d.text((cx + 6 * S, mid + 7 * S), "16.12", font=self.clock, fill=(230, 230, 230), anchor="mm")
        else:  # a small taskbar shows the time only
            d.text((cx + 6 * S, mid), "12:00", font=self.clock, fill=(230, 230, 230), anchor="mm")
        return img

    def sprite(self, img, clip, i, x, mirror):
        c = self.clips[clip]
        rows = c["frames"][i]
        w = c["w"]
        fw, fh = self.clips["idle"]["w"], len(self.clips["idle"]["frames"][0])
        anchor = (w - fw - c["anchor"]) if mirror else c["anchor"]
        # centred on the taskbar, or standing on the bottom edge of a lower one
        y0 = SKY + ((self.bar - fh) // 2 if self.bar >= fh else self.bar - fh)
        px = img.load()
        for cy, row in enumerate(rows):
            for cx in range(w):
                ch = row[w - 1 - cx] if mirror else row[cx]
                col = self.pal.get(ch)
                if not col:
                    continue
                X = (x - anchor + cx) * S
                Y = (y0 + cy) * S
                if 0 <= X and X + S <= img.width:
                    for dy in range(S):
                        for dx in range(S):
                            px[X + dx, Y + dy] = col

    def bubble(self, img, text, x):
        d = ImageDraw.Draw(img)
        l, t, r, b = d.textbbox((0, 0), text, font=self.font)
        pad_x, pad_y, tail, rad = 12 * S, 7 * S, 6 * S, 7 * S
        w, h = (r - l) + 2 * pad_x, 13 * S + 2 * pad_y
        tip_x = (x + self.clips["idle"]["w"] // 2) * S
        bx = max(4, min(img.width - w - 4, tip_x - w // 2))
        by = SKY * S - 2 * S - tail - h
        d.rounded_rectangle((bx, by, bx + w, by + h), rad, fill=BUBBLE_BG)
        d.polygon([(tip_x - tail, by + h - 1), (tip_x + tail, by + h - 1), (tip_x, by + h + tail)], fill=BUBBLE_BG)
        d.text((bx + w // 2, by + h // 2), text, font=self.font, fill=BUBBLE_FG, anchor="mm")

    def render(self, path):
        images, durations = [], []
        # the app moves the snow every 60-100 ms whatever the pet does: long frames are split so
        # the snow does not stand still while the pet sleeps or stands
        steps = []
        for clip, i, x, mirror, ms, bubble, icons in self.frames:
            parts = max(1, ms // 100) if self.snow else 1
            for k in range(parts):
                part = ms // parts + (1 if k < ms % parts else 0)
                steps.append((clip, i, x, mirror, part, bubble, icons))
        for clip, i, x, mirror, ms, bubble, icons in steps:
            img = self.base(icons)
            self.sprite(img, clip, i, x, mirror)
            if self.snow:
                px = img.load()
                for f in self.flakes:
                    f[1] += f[2] * ms / 1000
                    if random.random() < 0.05:
                        f[0] += random.choice((-1, 1))
                    if f[1] >= SKY + self.bar - 1:
                        f[:] = [random.uniform(0, self.width), 0, random.uniform(4, 8)]
                    X, Y = int(f[0]) * S, int(f[1]) * S
                    if 0 <= X < img.width - S and 0 <= Y < img.height - S and px[X, Y] in (DESK, BAR_BG):
                        for dy in range(S):
                            for dx in range(S):
                                px[X + dx, Y + dy] = (242, 242, 242)
            if bubble:
                self.bubble(img, self.t[bubble], x)
            images.append(img)
            durations.append(ms)
        save_gif(images, durations, path)
        print(path)


def working(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.hold("idle", 0, 600)
    s.play("working_intro")
    s.play("typing", loops=10)
    s.play("working_outro")
    s.hold("idle", 0, 500)
    return s


def multi(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.play("typing", loops=6)
    s.play("typing", loops=16, speed=1 / 0.48)   # five sessions at once
    return s


def waiting(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.play("idle")
    s.play("wave", loops=2, bubble="waiting")
    s.hold("idle", 0, 700, bubble="waiting")
    s.walk_to(HOME - 66)
    s.play("turn_left_to_right")
    s.walk_to(HOME + 8)
    s.play("turn_right_to_left")
    s.walk_to(HOME)
    s.play("idle")
    return s


def attention(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.play("typing", loops=2)
    s.play("attention_scene", bubble="attention")
    s.play("attention_guard")
    s.hold("attention_guard", 0, 900)
    return s


def sleeping(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.hold("idle", 0, 600)
    s.play("lie_down")
    s.play("sleep", loops=4)
    s.play("wake_up")
    s.hold("idle", 0, 600)
    return s


def done(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.play("typing", loops=3)
    s.play("working_outro")
    s.play("done")
    s.hold("idle", 0, 600)
    return s


def error(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.play("typing", loops=3)
    s.play("working_outro")
    s.play("error", bubble="error")
    s.hold("idle", 0, 700)
    return s


def newyear(clips, pal, lang):
    s = Scene(clips, pal, lang, snow=True)
    s.play("working_intro")
    s.play("typing", loops=6)
    s.play("working_outro")
    s.play("idle")
    s.play("hat_fall")
    s.play("idle")
    s.walk_to(HOME - 50)
    s.play("turn_left_to_right")
    s.walk_to(HOME)
    s.play("turn_right_to_left")
    s.play("lie_down")
    s.play("sleep", loops=3)
    return s


def compacting(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.hold("idle", 0, 500)
    s.play("compacting", loops=3)
    s.hold("idle", 0, 500)
    return s


def small(clips, pal, lang):
    """The compact pet on a small (32 px) taskbar: types, waves, walks."""
    s = Scene(clips, pal, lang, bar=32)
    s.x = W_CELLS - clips["idle"]["w"] - 54
    s.hold("idle", 0, 400)
    s.play("working_intro")
    s.play("typing", loops=6)
    s.play("working_outro")
    s.play("wave", loops=2, bubble="waiting")
    s.walk_to(s.x - 50, bubble="waiting")
    s.play("turn_left_to_right")
    s.walk_to(W_CELLS - clips["idle"]["w"] - 54)
    s.play("turn_right_to_left")
    s.play("idle")
    return s


def knocked(clips, pal, lang):
    """A new app's icon appears where the pet types and knocks it away."""
    s = Scene(clips, pal, lang, width=250)
    pitch = 36
    s.x = 10 + 3 * pitch + 2
    s.icons = [(10 + i * pitch + pitch // 2, 24) for i in range(3)]
    s.play("typing", loops=4)
    c = clips["knocked"]
    new_x = 10 + 3 * pitch + pitch // 2
    for i in range(len(c["frames"])):
        s.icons = [(10 + k * pitch + pitch // 2, 24) for k in range(3)] + [(new_x, min(24, 10 + 8 * i))]
        s.frames.append(("knocked", i, s.x + c["dx"][i], False, c["ms"][i], None, list(s.icons)))
    s.x += c["dx"][-1]
    s.play("working_intro")
    s.play("typing", loops=5)
    return s


def side(clips, pal, lang):
    """The needs-permission scene on a vertical taskbar (compact pet): the second pet comes out of
    the icons nearest to the pet, hops down them, lands on its head and goes back."""
    return SideScene(clips, pal, lang)


class SideScene:
    """A left taskbar: icons from the top, the pet at the bottom of its zone, the tray below.
    Mirrors windows/clawdy/src/scenes.rs (visit) at 100 %."""
    BAR_W, DESK_W, PITCH, GLYPH = 48, 180, 44, 24

    def __init__(self, clips, pal, lang):
        self.c, self.pal, self.t = clips, pal, TEXT[lang]
        self.font = ImageFont.truetype(FONT, 12 * S)
        fh = len(clips["idle"]["frames"][0])
        self.fw, self.fh = clips["idle"]["w"], fh
        self.tops = [14 + i * self.PITCH for i in range(5)]
        self.zone_bot = self.tops[-1] + self.GLYPH + 26 + 2 * fh
        self.h = self.zone_bot + 14
        self.home = self.zone_bot - fh
        self.x = (self.BAR_W - self.fw) // 2

    def rows(self, pose):
        return self.c[pose[0]]["frames"][pose[1]]

    def top(self, pose):
        return next(y for y, r in enumerate(self.rows(pose)) if r.strip("."))

    def bottom(self, pose):
        return max(y for y, r in enumerate(self.rows(pose)) if r.strip("."))

    def beats(self):
        IDLE, CROUCH, SQUASH = ("idle", 0), ("compacting", 1), ("compacting", 3)
        fh, home = self.fh, self.home
        on_icon = lambda c: c - self.GLYPH // 2 - self.bottom(IDLE) - 1
        on_head = lambda low, up: home + self.top(low) - self.bottom(up) - 1
        lower = lambda n: ("typing", n % 3)
        centres = [t + self.GLYPH // 2 for t in self.tops]
        path = sorted(centres, key=lambda c: abs(c - home))[:3][::-1]
        arc = fh // 2

        def hop(a, b):
            seq = [(CROUCH, a, 90)]
            for i in range(1, 7):
                t = i / 6
                seq.append((IDLE, round(a + (b - a) * t - arc * t * (1 - t)), 45))
            return seq + [(CROUCH, b, 90), (IDLE, b, 60)]

        out, n = [], 0
        for _ in range(6):
            out.append((lower(n), None, False, 83, None)); n += 1
        c0 = path[0]
        for k in range(1, 6):
            out.append((lower(n), (IDLE, c0 - fh * k // 5, c0), False, 70, None)); n += 1
        y = on_icon(c0)
        out.append((lower(n), (IDLE, y, None), False, 120, None)); n += 1
        for c in path[1:]:
            for pose, pos, ms in hop(y, on_icon(c)):
                out.append((lower(n), (pose, pos, None), False, ms, None)); n += 1
            y = on_icon(c)
        for pose, pos, ms in hop(y, on_head(lower(0), IDLE))[:-2]:
            out.append((lower(n), (pose, pos, None), False, ms, None)); n += 1
        ask = "attention"
        out.append((SQUASH, (CROUCH, on_head(SQUASH, CROUCH), None), True, 160, ask))
        out.append((CROUCH, (IDLE, on_head(CROUCH, IDLE), None), True, 90, ask))
        for i, ms in enumerate(self.c["error"]["ms"]):
            out.append((("error", i), (IDLE, on_head(("error", i), IDLE), None), True, ms, ask))
        y = on_head(IDLE, IDLE)
        out.append((IDLE, (IDLE, y, None), True, 900, ask))
        for c in path[::-1]:
            for pose, pos, ms in hop(y, on_icon(c)):
                out.append((IDLE, (pose, pos, None), False, ms, None))
            y = on_icon(c)
        for k in range(4, -1, -1):
            out.append((IDLE, (IDLE, c0 - fh * k // 5, c0), False, 70, None))
        out.append((IDLE, None, False, 800, None))
        return out

    def blit(self, img, rows, x, y, mirror, cut=None, shade=None):
        px = img.load()
        w = len(rows[0])
        for cy, row in enumerate(rows):
            if cut is not None and y + cy >= cut:
                break
            for cx in range(w):
                ch = row[w - 1 - cx] if mirror else row[cx]
                if shade and (w - 1 - cx if mirror else cx, cy) in shade:
                    ch = {"o": "O", "h": "c", "w": "z"}.get(ch, ch)
                col = self.pal.get(ch)
                if col:
                    X, Y = (x + cx) * S, (y + cy) * S
                    for dy in range(S):
                        for dx in range(S):
                            px[X + dx, Y + dy] = col

    def render(self, path):
        images, durations = [], []
        for pet, guest, shadow, ms, bubble in self.beats():
            img = Image.new("RGB", ((self.BAR_W + self.DESK_W) * S, self.h * S), DESK)
            d = ImageDraw.Draw(img)
            d.rectangle((0, 0, self.BAR_W * S - 1, img.height), fill=BAR_BG)
            for t in self.tops:
                d.rounded_rectangle((12 * S, t * S, 36 * S, (t + self.GLYPH) * S), 3 * S, fill=ICON)
            d.text((24 * S, (self.zone_bot + 7) * S), "^", font=self.font, fill=(200, 200, 200), anchor="mm")
            shade = None
            if shadow and guest:
                g = self.rows(guest[0])
                last = self.bottom(guest[0])
                feet = [x for x, ch in enumerate(g[last]) if ch != "."]
                head = self.top(pet)
                low = self.rows(pet)
                # the pet is drawn mirrored (facing the desktop); the guest is not
                cols = range(self.fw - 1 - max(feet) - 1, self.fw - 1 - min(feet) + 2)
                shade = {(x, head + dy) for x in cols for dy in (0, 1) if 0 <= x < self.fw and low[head + dy][x] != "."}
            self.blit(img, self.rows(pet), self.x, self.home, True, shade=shade)
            if guest:
                self.blit(img, self.rows(guest[0]), self.x, guest[1], False, cut=guest[2])
            if bubble:
                text = self.t[bubble]
                l, t, r, b = d.textbbox((0, 0), text, font=self.font)
                pw, ph, tail, rad = 10 * S, 6 * S, 5 * S, 6 * S
                w, h = (r - l) + 2 * pw, 12 * S + 2 * ph
                ax, ay = (self.BAR_W + 2) * S, (self.home + 10) * S
                bx, by = ax + tail, ay - h // 2
                d.rounded_rectangle((bx, by, bx + w, by + h), rad, fill=BUBBLE_BG)
                d.polygon([(bx + 1, ay - tail), (bx + 1, ay + tail), (ax, ay)], fill=BUBBLE_BG)
                d.text((bx + w // 2, by + h // 2), text, font=self.font, fill=BUBBLE_FG, anchor="mm")
            images.append(img)
            durations.append(ms)
        save_gif(images, durations, path)
        print(path)


def hero(clips, pal, lang):
    s = Scene(clips, pal, lang)
    s.hold("idle", 0, 500)
    s.play("working_intro")
    s.play("typing", loops=6)
    s.play("working_outro")
    s.play("wave", loops=2, bubble="waiting_many")
    s.walk_to(HOME - 60)
    s.play("turn_left_to_right")
    s.walk_to(HOME)
    s.play("turn_right_to_left")
    s.play("idle")
    return s


def main():
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "docs" / "media"
    out.mkdir(parents=True, exist_ok=True)
    random.seed(7)
    default = load("clawdy.json")
    festive = load("clawdy-newyear.json")
    compact = load("clawdy-compact.json")
    for lang in ("en", "uk"):
        suffix = "" if lang == "en" else "-uk"
        for name, make in (("hero", hero), ("waiting", waiting), ("attention", attention), ("error", error)):
            make(*default, lang).render(out / f"{name}{suffix}.gif")
        side(*compact, lang).render(out / f"side{suffix}.gif")
        small(*compact, lang).render(out / f"small{suffix}.gif")
    for name, make in (("working", working), ("multi", multi), ("sleeping", sleeping), ("done", done)):
        make(*default, "en").render(out / f"{name}.gif")
    knocked(*default, "en").render(out / "knocked.gif")
    compacting(*default, "en").render(out / "compacting.gif")
    newyear(*festive, "en").render(out / "newyear.gif")


if __name__ == "__main__":
    main()
