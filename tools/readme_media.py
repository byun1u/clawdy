"""Renders the animated GIFs for the README from the sprite atlases (the same frames the app
draws), on a dark Windows 11 taskbar and (mac-*.gif, for the website) beside a macOS Dock and in
its menu bar, with the app's speech bubbles. Only the pet is made of pixels: the system around it is
drawn smooth (`Fine`).

Usage: python tools/readme_media.py [out_dir]      (default docs/media; needs Pillow)
Bubbles use Segoe UI Semibold (Windows). Screenshots of the list and the menu are taken from
the running app separately (list-*.png, menu-*.png).
"""

import json
import math
import random
import re
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
S = 6                      # screen pixels per sprite cell (shown at half that size or a little more)
FINE = 3                   # the smooth parts are drawn this many times bigger, then scaled down
W_CELLS = 170              # scene width in cells
SKY = 34                   # cells of desktop above the taskbar (room for the bubble)
BAR = 48                   # taskbar height in cells (Windows 11 default)
HOME = W_CELLS - 52 - 46   # the pet's home x (right of the icons, left of the tray)
DESK = (24, 28, 36)
BAR_BG = (32, 32, 32)
BAR_EDGE = (52, 52, 52)
BUBBLE_BG = (43, 43, 43)
BUBBLE_FG = (242, 242, 242)
MAIL, WEB, CHAT, TERMINAL, FILES = range(5)  # the apps in the pictures: signs of our own, no real app's icon
FONT = "C:/Windows/Fonts/seguisb.ttf"
CLOCK_FONT = "C:/Windows/Fonts/segoeui.ttf"
MAC_CLOCK_FONT = "C:/Windows/Fonts/arial.ttf"  # the nearest on Windows to the Mac's own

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


def one_palette(images, pet):
    """One palette for the whole clip: the pet's colours and the commonest others as they are, the
    rare shades of the smooth edges go to the nearest of them."""
    count = {}
    for img in images:
        for n, colour in img.getcolors(img.width * img.height):
            count[colour] = count.get(colour, 0) + n
    pet = [c for c in dict.fromkeys(pet.values()) if c in count]
    best = (pet + sorted(count.keys() - set(pet), key=count.get, reverse=True))[:255]
    pal = Image.new("P", (1, 1))
    pal.putpalette([v for c in best for v in c] + list(best[0]) * (256 - len(best)))
    return pal


def save_gif(images, durations, path, pet):
    """GIF delays are in 1/100 s and browsers slow down anything under 20 ms: round each frame to
    10 ms carrying the remainder over, so the whole clip keeps the app's pace (83 ms frames become
    80, 80, 90, ... instead of all 80)."""
    out, carry = [], 0.0
    for ms in durations:
        want = ms + carry
        cs = max(2, round(want / 10))
        carry = want - cs * 10
        out.append(cs * 10)
    pal = one_palette(images, pet)
    images = [img.quantize(palette=pal, dither=Image.Dither.NONE) for img in images]
    images[0].save(path, save_all=True, append_images=images[1:], duration=out, loop=0, optimize=True)
    print(path, sum(durations), "ms", flush=True)


class Fine:
    """Draws like ImageDraw, in the same coordinates, with smooth edges."""

    def __init__(self, size, ground=None):
        self.size = size
        big = (size[0] * FINE, size[1] * FINE)
        self.img = Image.new("RGB", big, ground) if ground else Image.new("RGBA", big)
        self.d = ImageDraw.Draw(self.img)

    @staticmethod
    def up(xy):
        return [tuple(v * FINE for v in p) if isinstance(p, tuple) else p * FINE for p in xy]

    def rectangle(self, xy, fill):
        self.d.rectangle(self.up(xy), fill=fill)

    def ellipse(self, xy, fill=None, outline=None, width=0):
        self.d.ellipse(self.up(xy), fill=fill, outline=outline, width=round(width * FINE))

    def rounded_rectangle(self, xy, radius, fill=None, outline=None, width=0):
        self.d.rounded_rectangle(self.up(xy), radius * FINE, fill=fill, outline=outline, width=round(width * FINE))

    def polygon(self, xy, fill):
        self.d.polygon(self.up(xy), fill=fill)

    def line(self, xy, fill, width):
        self.d.line(self.up(xy), fill=fill, width=round(width * FINE), joint="curve")

    def arc(self, xy, start, end, fill, width):
        self.d.arc(self.up(xy), start, end, fill=fill, width=round(width * FINE))

    def text(self, xy, text, font, fill, anchor="mm"):
        self.d.text(self.up(xy), text, font=ImageFont.truetype(font[0], font[1] * FINE), fill=fill, anchor=anchor)

    def shaded(self, xy, top, bottom, radius=None, points=None, steps=28):
        """A shape that goes from one colour at its top to another at its bottom: a rounded
        rectangle, or the polygon `points`; without both an ellipse. Few steps: a GIF has few colours."""
        x0, y0, x1, y1 = (round(v) for v in self.up(xy))
        w, h = x1 - x0, y1 - y0
        if w < 2 or h < 2:
            return
        mask = Image.new("L", (w, h))
        m = ImageDraw.Draw(mask)
        if points:
            m.polygon([(px * FINE - x0, py * FINE - y0) for px, py in points], fill=255)
        elif radius is None:
            m.ellipse((0, 0, w - 1, h - 1), fill=255)
        else:
            m.rounded_rectangle((0, 0, w - 1, h - 1), radius * FINE, fill=255)
        fill = Image.new("RGB", (w, h))
        f = ImageDraw.Draw(fill)
        for k in range(steps):
            part = k / (steps - 1)
            f.rectangle((0, h * k // steps, w, h * (k + 1) // steps),
                        fill=tuple(round(a + (b - a) * part) for a, b in zip(top, bottom)))
        self.img.paste(fill, (x0, y0), mask)

    def done(self):
        return self.img.resize(self.size, Image.Resampling.BOX)


def text_width(text, font):
    left, _, right, _ = ImageFont.truetype(*font).getbbox(text)
    return right - left


def stamp(img, rows, pal, x, y):
    """The pet: every cell a sharp square. Rows of palette letters, x and y in cells."""
    cells = Image.new("RGBA", (len(rows[0]), len(rows)))
    cells.putdata([(*pal[ch], 255) if pal.get(ch) else (0, 0, 0, 0) for row in rows for ch in row])
    big = cells.resize((cells.width * S, cells.height * S), Image.Resampling.NEAREST)
    img.paste(big, (x * S, y * S), big)


def grid(x, y, size):
    """Icon coordinates: -12 to 12 both ways around the middle, given in cells."""
    u = size * S / 24
    return u, lambda *v: tuple((x if k % 2 == 0 else y) * S + c * u for k, c in enumerate(v))


def windows_icon(d, x, y, size, app):
    """As on a Windows 11 taskbar: every icon a coloured shape of its own, soft shades, no tile."""
    u, at = grid(x, y, size)
    white = (255, 255, 255)
    if app == MAIL:
        d.shaded(at(-11, -8, 11, 9), (56, 160, 240), (16, 92, 200), 2.5 * u)
        d.shaded(at(-11, -8, 11, 3), (150, 216, 255), (84, 180, 246),
                 points=[at(-10.6, -7.4), at(-9, -8), at(9, -8), at(10.6, -7.4), at(1, 2.6), at(-1, 2.6)])
    elif app == WEB:
        d.shaded(at(-11, -11, 11, 11), (64, 208, 214), (24, 92, 204))
        for box in ((-11, -11, 11, 11), (-5, -11, 5, 11)):
            d.ellipse(at(*box), outline=(214, 244, 255), width=1.1 * u)
        d.line([at(-10.5, 0), at(10.5, 0)], fill=(214, 244, 255), width=1.1 * u)
    elif app == CHAT:
        d.shaded(at(-3, -10, 11, 2), (190, 164, 252), (150, 118, 236), 3 * u)
        d.shaded(at(-11, -5, 7, 7), (132, 104, 240), (88, 62, 206), 3 * u)
        d.polygon([at(-7, 6), at(-1, 6), at(-7, 11)], fill=(88, 62, 206))
        for k in (-6, -2, 2):
            d.ellipse(at(k - 1.2, -0.2, k + 1.2, 2.2), fill=white)
    elif app == TERMINAL:
        d.shaded(at(-11, -9, 11, 10), (74, 78, 90), (44, 46, 56), 2.5 * u)
        d.shaded(at(-11, -9, 11, -4), (206, 210, 218), (176, 180, 190), 2.5 * u)
        d.rectangle(at(-11, -6, 11, -4), fill=(176, 180, 190))
        d.line([at(-7, -1), at(-3.4, 2.3), at(-7, 5.6)], fill=white, width=1.8 * u)
        d.line([at(-0.8, 5.8), at(6, 5.8)], fill=white, width=1.8 * u)
    else:
        d.shaded(at(-11, -9, 1, 2), (232, 158, 36), (214, 138, 24), 2 * u)
        d.shaded(at(-11, -6.5, 11, 4), (240, 172, 44), (222, 148, 28), 2 * u)
        d.shaded(at(-11, -4, 11, 9.5), (255, 220, 112), (248, 188, 58), 2.2 * u)


def mac_icon(d, x, y, size, app):
    """As in a macOS Dock: one rounded square for all, a shade from light to dark, a white sign."""
    u, at = grid(x, y, size)
    white = (255, 255, 255)
    # the Mac's rounded square is a superellipse, not a circle's quarter in every corner
    form, k = [], 2 / 5
    for step in range(120):
        c, s = math.cos(step * math.tau / 120), math.sin(step * math.tau / 120)
        form.append(at(math.copysign(abs(c) ** k, c) * 11.6, math.copysign(abs(s) ** k, s) * 11.6))
    top, bottom = {MAIL: ((98, 196, 255), (22, 110, 238)), WEB: ((92, 226, 214), (14, 138, 164)),
                   CHAT: ((172, 140, 255), (98, 70, 222)), TERMINAL: ((92, 96, 108), (30, 32, 40)),
                   FILES: ((255, 190, 100), (240, 106, 50))}[app]
    d.polygon([(px, py + 0.8 * u) for px, py in form], fill=(48, 56, 90))  # its shadow
    d.shaded(at(-11.6, -11.6, 11.6, 11.6), top, bottom, points=form)
    if app == MAIL:
        d.rounded_rectangle(at(-7.4, -5.2, 7.4, 5.2), 1.7 * u, fill=white)
        d.line([at(-6.6, -4.2), at(0, 1.2), at(6.6, -4.2)], fill=(52, 142, 244), width=1.2 * u)
    elif app == WEB:
        d.ellipse(at(-7.6, -7.6, 7.6, 7.6), outline=white, width=1.3 * u)
        d.polygon([at(4.6, -4.6), at(1.5, 1.5), at(-1.5, -1.5)], fill=white)
        d.polygon([at(-4.6, 4.6), at(1.5, 1.5), at(-1.5, -1.5)], fill=(190, 240, 236))
    elif app == CHAT:
        d.ellipse(at(-7.6, -7, 7.6, 5), fill=white)
        d.polygon([at(-5, 2), at(-0.5, 4.6), at(-6, 7.4)], fill=white)
        for k in (-3.6, 0, 3.6):
            d.ellipse(at(k - 1.1, -2.1, k + 1.1, 0.1), fill=(124, 94, 236))
    elif app == TERMINAL:
        d.line([at(-7, -5.6), at(-2.4, -1.4), at(-7, 2.8)], fill=white, width=1.8 * u)
        d.line([at(-0.6, 3.4), at(6.4, 3.4)], fill=white, width=1.8 * u)
    else:
        d.rounded_rectangle(at(-7.4, -6, 0, 0), 1.4 * u, fill=(255, 226, 196))
        d.rounded_rectangle(at(-7.4, -4, 7.4, 6), 1.6 * u, fill=white)


def chevron(d, x, y):
    """The tray's arrow; x, y: its middle, in cells."""
    d.line([((x - 3.5) * S, (y + 1.7) * S), (x * S, (y - 1.7) * S), ((x + 3.5) * S, (y + 1.7) * S)],
           fill=(210, 210, 210), width=1.2 * S)


def wallpaper(size, far, near):
    """A calm evening for the Mac scenes; far, near: the two hills, in parts of the picture."""
    d = Fine(size, MacScene.FIELD)
    w, h = size
    d.ellipse((w * far[0], h * far[1], w * far[2], h * far[3]), fill=MacScene.HILL)
    d.ellipse((w * near[0], h * near[1], w * near[2], h * near[3]), fill=MacScene.NEAR)
    return d


class Scene:
    def __init__(self, clips, pal, lang="en", snow=False, width=W_CELLS, bar=BAR):
        self.clips, self.pal, self.t = clips, pal, TEXT[lang]
        self.width, self.bar = width, bar
        self.home = HOME
        self.frames, self.x, self.snow = [], HOME, snow
        self.icons = []  # taskbar icons: (x in cells, size in cells), drawn left of the pet
        self.flakes = [[random.uniform(0, W_CELLS), random.uniform(0, SKY + bar), random.uniform(4, 8)] for _ in range(10)]
        self.font = (FONT, 13 * S)
        self.clock = (CLOCK_FONT, 12 * S)
        self.kept = {}  # drawn once: the system by its icons, the bubbles by their text and place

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

    def reach(self, x):
        """The nearest place to x the pet can walk to: not over the icons."""
        return max(x, 28)

    def walk_to(self, x, bubble=None):
        x = self.reach(x)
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
        w, h, top = self.width * S, (SKY + self.bar) * S, SKY * S
        d = Fine((w, h), DESK)
        d.rectangle((0, top, w, h), fill=BAR_BG)
        d.rectangle((0, top, w, top + S // 3 - 1 / FINE), fill=BAR_EDGE)
        mid = SKY + self.bar // 2
        for i, (x, size) in enumerate(icons):
            windows_icon(d, x, mid, size, i)
        if not icons:
            size = 24 if self.bar >= 40 else 18
            windows_icon(d, 14, mid, size, FILES)
            icons = [(14, size)]
        for i, (x, size) in enumerate(icons):  # a line under the ones that run, blue under the one in front
            half, colour = (5, (76, 194, 255)) if i == 0 else (2.5, (150, 150, 150))
            if size >= 18:
                low = SKY + self.bar - 1
                d.rounded_rectangle(((x - half) * S, (low - 2) * S, (x + half) * S, low * S), S, fill=colour)
        # the tray on the right: chevron and clock
        cx = self.width - 22
        chevron(d, cx - 17, mid)
        lines = ((-7, "12:00"), (7, "16.12")) if self.bar >= 40 else ((0, "12:00"),)  # a small one: the time only
        for dy, text in lines:
            d.text(((cx + 6) * S, (mid + dy) * S), text, font=self.clock, fill=(230, 230, 230))
        return d.done()

    def sprite(self, img, clip, i, x, mirror):
        c = self.clips[clip]
        rows = [row[::-1] for row in c["frames"][i]] if mirror else c["frames"][i]
        fw, fh = self.clips["idle"]["w"], len(self.clips["idle"]["frames"][0])
        anchor = (c["w"] - fw - c["anchor"]) if mirror else c["anchor"]
        stamp(img, rows, self.pal, x - anchor, self.pet_top(fh))

    def snows_on(self, colour, ground):
        """A flake shows on the plain ground, never on the pet."""
        return colour in (DESK, BAR_BG)

    def pet_top(self, fh):
        # centred on the taskbar, or standing on the bottom edge of a lower one
        return SKY + ((self.bar - fh) // 2 if self.bar >= fh else self.bar - fh)

    drop = 2  # the bubble ends this many cells lower than two above the bar: clear of the top edge

    def bubble(self, size, text, x):
        """The bubble on an empty layer: above the pet."""
        d = Fine(size)
        tail, h = 6 * S, 27 * S
        w = text_width(text, self.font) + 24 * S
        tip_x = (x + self.clips["idle"]["w"] // 2) * S
        bx = max(S, min(size[0] - w - S, tip_x - w // 2))
        by = (SKY - 2 + self.drop) * S - tail - h
        d.rounded_rectangle((bx, by, bx + w, by + h), 7 * S, fill=BUBBLE_BG)
        d.polygon([(tip_x - tail, by + h - 1), (tip_x + tail, by + h - 1), (tip_x, by + h + tail)], fill=BUBBLE_BG)
        d.text((bx + w // 2, by + h // 2), text, font=self.font, fill=BUBBLE_FG)
        return d.done()

    def keep(self, key, draw):
        if key not in self.kept:
            self.kept[key] = draw()
        return self.kept[key]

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
            base = self.keep(tuple(icons), lambda: self.base(icons))
            img = base.copy()
            ground = base.load() if self.snow else None  # snow falls behind the pet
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
                    if 0 <= X < img.width - S and 0 <= Y < img.height - S and self.snows_on(px[X, Y], ground[X, Y]):
                        for dy in range(S):
                            for dx in range(S):
                                px[X + dx, Y + dy] = (242, 242, 242)
            if bubble:
                layer = self.keep((bubble, x), lambda: self.bubble(img.size, self.t[bubble], x))
                img.paste(layer, (0, 0), layer)
            images.append(img)
            durations.append(ms)
        save_gif(images, durations, path, self.pal)


def working(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.hold("idle", 0, 600)
    s.play("working_intro")
    s.play("typing", loops=10)
    s.play("working_outro")
    s.hold("idle", 0, 500)
    return s


def multi(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.play("typing", loops=6)
    s.play("typing", loops=16, speed=1 / 0.48)   # five sessions at once
    return s


def waiting(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.play("idle")
    s.play("wave", loops=2, bubble="waiting")
    s.hold("idle", 0, 700, bubble="waiting")
    s.walk_to(s.home - 66)
    s.play("turn_left_to_right")
    s.walk_to(s.home + 8)
    s.play("turn_right_to_left")
    s.walk_to(s.home)
    s.play("idle")
    return s


def attention(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.play("typing", loops=2)
    s.play("attention_scene", bubble="attention")
    s.play("attention_guard")
    s.hold("attention_guard", 0, 900)
    return s


def sleeping(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.hold("idle", 0, 600)
    s.play("lie_down")
    s.play("sleep", loops=4)
    s.play("wake_up")
    s.hold("idle", 0, 600)
    return s


def done(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.play("typing", loops=3)
    s.play("working_outro")
    s.play("done")
    s.hold("idle", 0, 600)
    return s


def error(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.play("typing", loops=3)
    s.play("working_outro")
    s.play("error", bubble="error")
    s.hold("idle", 0, 700)
    return s


def newyear(clips, pal, lang):
    s = SCENE(clips, pal, lang, snow=True)
    s.play("working_intro")
    s.play("typing", loops=6)
    s.play("working_outro")
    s.play("idle")
    s.play("hat_fall")
    s.play("idle")
    s.walk_to(s.home - 50)
    s.play("turn_left_to_right")
    s.walk_to(s.home)
    s.play("turn_right_to_left")
    s.play("lie_down")
    s.play("sleep", loops=3)
    return s


def compacting(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.hold("idle", 0, 500)
    s.play("compacting", loops=3)
    s.hold("idle", 0, 500)
    return s


def small(clips, pal, lang):
    """The compact pet on a small (32 px) taskbar: types, waves, walks."""
    s = SCENE(clips, pal, lang, bar=32)
    s.x = s.home = s.reach(W_CELLS - clips["idle"]["w"] - 54)
    s.hold("idle", 0, 400)
    s.play("working_intro")
    s.play("typing", loops=6)
    s.play("working_outro")
    s.play("wave", loops=2, bubble="waiting")
    s.walk_to(s.x - 50, bubble="waiting")
    s.play("turn_left_to_right")
    s.walk_to(s.home)
    s.play("turn_right_to_left")
    s.play("idle")
    return s


def knocked(clips, pal, lang):
    """A new app's icon appears where the pet types and knocks it away."""
    s = SCENE(clips, pal, lang, width=250)
    pitch = 36
    s.x = s.reach(10 + 3 * pitch + 2)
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
    return SIDE(clips, pal, lang)


class MacScene(Scene):
    """The same scripts beside a macOS Dock (bar=48), or in the menu bar (bar=32: the compact pet).
    One cell is one point, as on a Retina display. Only the end of the Dock is in view."""
    FIELD, HILL, NEAR = (38, 52, 92), (62, 66, 122), (30, 40, 74)
    PLATE, PLATE_EDGE = (74, 84, 122), (112, 122, 158)
    TILE, PITCH, DOCK_TOP, DOCK_H, MENU_H = 30, 37, 38, 41, 30

    def __init__(self, clips, pal, lang="en", snow=False, width=W_CELLS, bar=BAR):
        super().__init__(clips, pal, lang, snow, width, bar)
        self.clock = (MAC_CLOCK_FONT, round(11.5 * S))
        self.in_menu_bar = bar < 40
        self.knock = width > W_CELLS
        fw = clips["idle"]["w"]
        self.dock_end = 52 if not self.knock else 6 + 3 * self.PITCH + 4
        if self.in_menu_bar:
            self.low, self.high = 6, width - 90 - fw
        else:
            self.low, self.high = self.dock_end + 4, width - fw - 2
        self.home = self.x = self.high
        self.drop = 4  # the pet stands lower than on a taskbar, and its bubble with it

    def reach(self, x):
        return max(self.low, min(self.high, x))

    def pet_top(self, fh):
        if self.in_menu_bar:
            return (self.MENU_H - fh) // 2
        return self.DOCK_TOP + (self.DOCK_H + self.TILE) // 2 - fh  # its feet on the icons' line

    def base(self, icons=()):
        d = wallpaper((self.width * S, (SKY + self.bar) * S), (0.25, 0.42, 1.35, 2.1), (-0.5, 0.62, 0.75, 2.4))
        if self.in_menu_bar:
            self.menu_bar(d)
        else:
            tiles = [(x, size) for x, size in icons]
            grow = 0
            if not tiles:
                tiles = [(self.dock_end - 7 - self.TILE // 2 - k * self.PITCH, self.TILE) for k in (1, 0)]
            elif len(tiles) > 3:
                grow = self.PITCH * tiles[-1][1] // 24
            # the Dock stays in the middle of the display: it grows to both sides
            tiles = [(x - grow // 2, size) for x, size in tiles]
            end = self.dock_end + grow // 2
            d.rounded_rectangle((-30 * S, self.DOCK_TOP * S, end * S, (self.DOCK_TOP + self.DOCK_H) * S), 11 * S,
                                fill=self.PLATE, outline=self.PLATE_EDGE, width=S / 2)
            cy = self.DOCK_TOP + self.DOCK_H / 2
            for i, (x, size) in enumerate(tiles):
                mac_icon(d, x, cy, min(size * self.TILE / 24 if icons else size, self.TILE), i if icons else (TERMINAL, FILES)[i])
                d.ellipse(((x - 1) * S, (cy + 17) * S, (x + 1) * S, (cy + 19) * S), fill=(214, 220, 236))
        return d.done()

    def snows_on(self, colour, ground):
        return colour == ground

    def menu_bar(self, d):
        """The right end of the menu bar: Wi-Fi, the battery and the clock."""
        d.rectangle((0, 0, self.width * S, self.MENU_H * S - 1), fill=(46, 60, 102))
        white, mid, x = (240, 240, 244), self.MENU_H * S // 2, (self.width - 78) * S
        for k in (3, 6, 9):
            d.arc((x - k * S, mid + 5 * S - k * S, x + k * S, mid + 5 * S + k * S), 225, 315, fill=white, width=2 * S)
        x += 17 * S
        d.rounded_rectangle((x, mid - 5 * S, x + 20 * S, mid + 5 * S), 3 * S, outline=white, width=S)
        d.rounded_rectangle((x + 2 * S, mid - 3 * S, x + 14 * S, mid + 3 * S), S, fill=white)
        d.rectangle((x + 21 * S, mid - 2 * S, x + 22 * S, mid + 2 * S), fill=white)
        d.text(((self.width - 6) * S, mid), "12:00", font=self.clock, fill=white, anchor="rm")

    def bubble(self, size, text, x):
        if not self.in_menu_bar:
            return super().bubble(size, text, x)
        d = Fine(size)
        tail, h = 6 * S, 27 * S
        w = text_width(text, self.font) + 24 * S
        tip = (x + self.clips["idle"]["w"] // 2) * S
        bx, top = max(S, min(size[0] - w - S, tip - w // 2)), (self.MENU_H + 1) * S
        d.rounded_rectangle((bx, top + tail, bx + w, top + tail + h), 7 * S, fill=BUBBLE_BG)
        d.polygon([(tip - tail, top + tail + 1), (tip + tail, top + tail + 1), (tip, top)], fill=BUBBLE_BG)
        d.text((bx + w // 2, top + tail + h // 2), text, font=self.font, fill=BUBBLE_FG)
        return d.done()


class SideScene:
    """A left taskbar: icons from the top, the pet at the bottom of its zone, the tray below.
    Mirrors core/src/scenes.rs (visit) at 100 %."""
    BAR_W, DESK_W, PITCH, GLYPH = 48, 180, 44, 24

    def __init__(self, clips, pal, lang):
        self.c, self.pal, self.t = clips, pal, TEXT[lang]
        self.font = (FONT, 12 * S)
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

    def blit(self, img, rows, x, y, mirror, cut=None, shade=()):
        dark = {"o": "O", "h": "c", "w": "z"}
        rows = ["".join(dark.get(ch, ch) if (cx, cy) in shade else ch for cx, ch in enumerate(row))
                for cy, row in enumerate(rows)]
        if cut is not None:  # the part below this line is behind the icon
            rows = rows[:max(0, cut - y)]
        if rows:
            stamp(img, [row[::-1] for row in rows] if mirror else rows, self.pal, x, y)

    def base(self):
        d = Fine(((self.BAR_W + self.DESK_W) * S, self.h * S), DESK)
        d.rectangle((0, 0, self.BAR_W * S - 1, self.h * S), fill=BAR_BG)
        for i, t in enumerate(self.tops):
            windows_icon(d, 24, t + self.GLYPH / 2, self.GLYPH, i)
            half, colour = (5, (76, 194, 255)) if i == 0 else (2.5, (150, 150, 150))
            y = t + self.GLYPH / 2
            d.rounded_rectangle((2 * S, (y - half) * S, 4 * S, (y + half) * S), S, fill=colour)
        chevron(d, 24, self.zone_bot + 7)
        return d.done()

    def render(self, path):
        images, durations = [], []
        base, layers = self.base(), {}
        for pet, guest, shadow, ms, bubble in self.beats():
            img = base.copy()
            shade = ()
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
                if bubble not in layers:
                    layers[bubble] = self.bubble(img.size, self.t[bubble])
                img.paste(layers[bubble], (0, 0), layers[bubble])
            images.append(img)
            durations.append(ms)
        save_gif(images, durations, path, self.pal)

    def bubble(self, size, text):
        d = Fine(size)
        tail = 5 * S
        w, h = text_width(text, self.font) + 20 * S, 24 * S
        ax, ay = (self.BAR_W + 2) * S, (self.home + 10) * S
        bx, by = ax + tail, ay - h // 2
        d.rounded_rectangle((bx, by, bx + w, by + h), 6 * S, fill=BUBBLE_BG)
        d.polygon([(bx + 1, ay - tail), (bx + 1, ay + tail), (ax, ay)], fill=BUBBLE_BG)
        d.text((bx + w // 2, by + h // 2), text, font=self.font, fill=BUBBLE_FG)
        return d.done()


class MacSideScene(SideScene):
    """The same on a Dock at the left: it floats, and the pet stands below it."""

    def base(self):
        M = MacScene
        d = wallpaper(((self.BAR_W + self.DESK_W) * S, self.h * S), (0.1, 0.45, 1.9, 1.6), (-0.7, 0.7, 0.8, 1.7))
        end = self.tops[-1] + self.GLYPH + 9
        d.rounded_rectangle((4 * S, -30 * S, 44 * S, end * S), 11 * S, fill=M.PLATE, outline=M.PLATE_EDGE, width=S / 2)
        for i, t in enumerate(self.tops):
            mac_icon(d, 24, t + self.GLYPH / 2, 27, i)
            d.ellipse((6 * S, (t + 11) * S, 8 * S, (t + 13) * S), fill=(214, 220, 236))
        return d.done()


def hero(clips, pal, lang):
    s = SCENE(clips, pal, lang)
    s.hold("idle", 0, 500)
    s.play("working_intro")
    s.play("typing", loops=6)
    s.play("working_outro")
    s.play("wave", loops=2, bubble="waiting_many")
    s.walk_to(s.home - 60)
    s.play("turn_left_to_right")
    s.walk_to(s.home)
    s.play("turn_right_to_left")
    s.play("idle")
    return s


SCENE, SIDE = Scene, SideScene  # what the scripts are played on: a taskbar, or a Mac (draw)
SPOKEN = {"hero": hero, "waiting": waiting, "attention": attention, "error": error, "side": side, "small": small}
SILENT = {"working": working, "multi": multi, "sleeping": sleeping, "done": done, "knocked": knocked,
          "compacting": compacting, "newyear": newyear}


def draw(job):
    global SCENE, SIDE
    name, lang, mac, out = job
    SCENE, SIDE = (MacScene, MacSideScene) if mac else (Scene, SideScene)
    random.seed(7)
    atlas = {"side": "clawdy-compact.json", "small": "clawdy-compact.json", "newyear": "clawdy-newyear.json"}
    make = SPOKEN.get(name) or SILENT[name]
    suffix = "-uk" if lang == "uk" else ""
    make(*load(atlas.get(name, "clawdy.json")), lang).render(Path(out) / f"{'mac-' if mac else ''}{name}{suffix}.gif")


def main():
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "docs" / "media"
    out.mkdir(parents=True, exist_ok=True)
    jobs = [(name, lang, mac, str(out)) for mac in (False, True)
            for name, lang in [(n, "en") for n in SILENT] + [(n, x) for n in SPOKEN for x in ("en", "uk")]
            if not (mac and name == "compacting")]  # only the READMEs show it
    with ProcessPoolExecutor(max_workers=4) as pool:
        list(pool.map(draw, jobs))


if __name__ == "__main__":
    main()
