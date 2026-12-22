"""Writes the text of the pictures that links to the website show (docs/media/social-preview.png,
social-preview-uk.png). The drawing below the text is kept from social-preview.png as it is.

Usage: python tools/social_preview.py      (needs Pillow; Segoe UI, so on Windows)
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

MEDIA = Path(__file__).resolve().parent.parent / "docs" / "media"
TEXT = {
    "social-preview.png": ("A tiny pixel pet on your Windows 11 taskbar or next to",
                           "your Mac's Dock that shows what Claude is doing"),
    "social-preview-uk.png": ("Маленький піксельний маскот на панелі задач Windows 11",
                              "або біля Dock на Mac: показує, що робить Claude"),
}
TOP = 440  # the text's part of the picture; the pet's head starts under it


def main():
    base = Image.open(MEDIA / "social-preview.png").convert("RGB")
    desk = base.getpixel((5, 5))
    for name, lines in TEXT.items():
        img = base.copy()
        d = ImageDraw.Draw(img)
        d.rectangle((0, 0, img.width, TOP), fill=desk)
        d.text((90, 95), "Clawdy", font=ImageFont.truetype("C:/Windows/Fonts/seguisb.ttf", 96), fill=(242, 242, 242))
        for i, line in enumerate(lines):
            d.text((94, 218 + 47 * i), line, font=ImageFont.truetype("C:/Windows/Fonts/segoeui.ttf", 38),
                   fill=(200, 200, 200))
        img.save(MEDIA / name, optimize=True)


if __name__ == "__main__":
    main()
