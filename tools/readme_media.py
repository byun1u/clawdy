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
        clips[cname] = {"frames": frames, "ms": c["ms"], "anchor": c.get("anchor", 0), "w": c["w"]}
    return clips, pal


class Scene:
    def __init__(self, clips, pal, lang="en", snow=False):
        self.clips, self.pal, self.t = clips, pal, TEXT[lang]
        self.frames, self.x, self.snow = [], HOME, snow
        self.flakes = [[random.uniform(0, W_CELLS), random.uniform(0, SKY + BAR), random.uniform(4, 8)] for _ in range(10)]
        self.font = ImageFont.truetype(FONT, 13 * S)
        self.clock = ImageFont.truetype(CLOCK_FONT, 12 * S)

    # -- building ----------------------------------------------------------------------------
    def play(self, clip, loops=1, bubble=None, mirror=False, speed=1.0):
        c = self.clips[clip]
        for _ in range(loops):
            for i in range(len(c["frames"])):
                self.frames.append((clip, i, self.x, mirror, int(c["ms"][i] / speed), bubble))

    def hold(self, clip, frame, ms, bubble=None, mirror=False):
        self.frames.append((clip, frame, self.x, mirror, ms, bubble))

    def walk_to(self, x, bubble=None):
        d = -1 if x < self.x else 1
        n = len(self.clips["walk"]["frames"])
        i = 0
        while (self.x - x) * d < 0:
            self.x += d * 2
            self.frames.append(("walk", i % n, self.x, d > 0, self.clips["walk"]["ms"][i % n], bubble))
            i += 1

    # -- drawing -----------------------------------------------------------------------------
    def base(self):
        img = Image.new("RGB", (W_CELLS * S, (SKY + BAR) * S), DESK)
        d = ImageDraw.Draw(img)
        top = SKY * S
        d.rectangle((0, top, img.width, img.height), fill=BAR_BG)
        d.line((0, top, img.width, top), fill=BAR_EDGE, width=1)
        # the tray on the right: chevron and clock
        cx = (W_CELLS - 22) * S
        d.text((cx - 14 * S, top + 24 * S), "^", font=self.clock, fill=(200, 200, 200), anchor="mm")
        d.text((cx + 6 * S, top + 17 * S), "12:00", font=self.clock, fill=(230, 230, 230), anchor="mm")
        d.text((cx + 6 * S, top + 31 * S), "16.12", font=self.clock, fill=(230, 230, 230), anchor="mm")
        return img

    def sprite(self, img, clip, i, x, mirror):
        c = self.clips[clip]
        rows = c["frames"][i]
        w = c["w"]
        anchor = (w - 52 - c["anchor"]) if mirror else c["anchor"]
        y0 = SKY + (BAR - 38) // 2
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
        tip_x = (x + 26) * S
        bx = max(4, min(img.width - w - 4, tip_x - w // 2))
        by = SKY * S - 2 * S - tail - h
        d.rounded_rectangle((bx, by, bx + w, by + h), rad, fill=BUBBLE_BG)
        d.polygon([(tip_x - tail, by + h - 1), (tip_x + tail, by + h - 1), (tip_x, by + h + tail)], fill=BUBBLE_BG)
        d.text((bx + w // 2, by + h // 2), text, font=self.font, fill=BUBBLE_FG, anchor="mm")

    def render(self, path):
        images, durations = [], []
        for clip, i, x, mirror, ms, bubble in self.frames:
            img = self.base()
            self.sprite(img, clip, i, x, mirror)
            if self.snow:
                px = img.load()
                for f in self.flakes:
                    f[1] += f[2] * ms / 1000
                    if random.random() < 0.05:
                        f[0] += random.choice((-1, 1))
                    if f[1] >= SKY + BAR - 1:
                        f[:] = [random.uniform(0, W_CELLS), 0, random.uniform(4, 8)]
                    X, Y = int(f[0]) * S, int(f[1]) * S
                    if 0 <= X < img.width - S and 0 <= Y < img.height - S and px[X, Y] in (DESK, BAR_BG):
                        for dy in range(S):
                            for dx in range(S):
                                px[X + dx, Y + dy] = (242, 242, 242)
            if bubble:
                self.bubble(img, self.t[bubble], x)
            images.append(img)
            durations.append(max(20, ms))
        images[0].save(path, save_all=True, append_images=images[1:], duration=durations, loop=0, optimize=True)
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
    s.play("idle", loops=2)
    s.play("hat_fall")
    s.play("idle")
    s.walk_to(HOME - 50)
    s.play("turn_left_to_right")
    s.walk_to(HOME)
    s.play("turn_right_to_left")
    s.play("lie_down")
    s.play("sleep", loops=3)
    return s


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
    for lang in ("en", "uk"):
        suffix = "" if lang == "en" else "-uk"
        for name, make in (("hero", hero), ("waiting", waiting), ("attention", attention), ("error", error)):
            make(*default, lang).render(out / f"{name}{suffix}.gif")
    for name, make in (("working", working), ("multi", multi), ("sleeping", sleeping), ("done", done)):
        make(*default, "en").render(out / f"{name}.gif")
    newyear(*festive, "en").render(out / "newyear.gif")


if __name__ == "__main__":
    main()
