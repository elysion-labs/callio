# Draws the download buttons, which look like the keys of the app.
# python docs/assets/source/buttons.py docs/assets
# Needs Pillow and the fonts of Windows.
import sys

from PIL import Image, ImageDraw, ImageFont

out = sys.argv[1]
W, H, S = 520, 128, 4
FONTS = "C:/Windows/Fonts/"
BIG = ImageFont.truetype(FONTS + "msyhbd.ttc", 36 * S)
SMALL = ImageFont.truetype(FONTS + "msyh.ttc", 22 * S)
MINT = (110, 231, 171)


def box(pen, x, y, w, h, radius, **style):
    pen.rounded_rectangle([x * S, y * S, (x + w) * S - 1, (y + h) * S - 1], radius * S, **style)


def windows(pen, x, y):
    for column in (0, 1):
        for row in (0, 1):
            box(pen, x + column * 25, y + row * 25, 23, 23, 2, fill=MINT)


def android(pen, x, y):
    for a, b in (((8, 2), (15, 14)), ((40, 2), (33, 14))):
        pen.line([(x + a[0]) * S, (y + a[1]) * S, (x + b[0]) * S, (y + b[1]) * S], fill=MINT, width=3 * S)
    pen.pieslice([x * S, (y + 10) * S, (x + 48) * S, (y + 62) * S], 180, 360, fill=MINT)
    for eye in (14, 34):
        pen.ellipse([(x + eye - 3) * S, (y + 23) * S, (x + eye + 3) * S, (y + 29) * S], fill=(27, 28, 30))


def button(name, sign, title, line):
    im = Image.new("RGBA", (W * S, H * S))
    pen = ImageDraw.Draw(im)
    box(pen, 0, 0, W, H, 32, fill=(11, 11, 12, 255))
    box(pen, 4, 4, W - 8, H - 8, 28, fill=(74, 76, 80, 255))
    box(pen, 4, 7, W - 8, H - 11, 28, fill=(27, 28, 30, 255))
    sign(pen, 44, (H - 48) // 2)
    pen.text((122 * S, 24 * S), title, font=BIG, fill=(250, 250, 250))
    pen.text((123 * S, 75 * S), line, font=SMALL, fill=(161, 161, 161))
    im.resize((W, H), Image.LANCZOS).save(f"{out}/{name}.webp", quality=92, method=6)


button("download-windows", windows, "下载 Windows 版", "Windows 10 或更新，64 位")
button("download-android", android, "下载 Android 版", "Android 8 或更新")
