# Draws the pictures of a release: what is new, as phones show it, beside the character.
# python docs/assets/source/features.py SCREENSHOTS docs/assets/releases/0.1.0
# SCREENSHOTS holds 1080x2400 pictures of a phone. Needs Pillow and the fonts of Windows.
import os
import sys

from PIL import Image, ImageDraw, ImageFont

shots, out = sys.argv[1:3]
here = os.path.dirname(os.path.abspath(__file__))
W, H, S = 1600, 720, 2
FONTS = "C:/Windows/Fonts/"
BIG = ImageFont.truetype(FONTS + "msyhbd.ttc", 76 * S)
SMALL = ImageFont.truetype(FONTS + "msyh.ttc", 32 * S)
me = Image.open(f"{here}/mascot.png").convert("RGBA")
me = me.crop(me.getbbox())


def corners(im, radius):
    mask = Image.new("L", im.size)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, im.width - 1, im.height - 1], radius, fill=255)
    im = im.convert("RGBA")
    im.putalpha(mask)
    return im


def card(im, name, crop, x, y, width):
    """A part of a screenshot as a card of its own."""
    part = Image.open(f"{shots}/{name}.png").convert("RGB").crop(crop)
    width *= S
    part = part.resize((width, round(part.height * width / part.width)), Image.LANCZOS)
    part = corners(part, 36 * S)
    edge = ImageDraw.Draw(part)
    edge.rounded_rectangle([0, 0, part.width - 1, part.height - 1], 36 * S, outline=(52, 54, 58), width=2 * S)
    im.paste(part, (x * S, y * S), part)


def emoji(im, name, x, y, size, turn=0):
    drawing = Image.open(f"{here}/../../../apps/callio/assets/emoji/{name}.webp").convert("RGBA")
    drawing = drawing.resize((size * S, size * S), Image.LANCZOS).rotate(turn, Image.BICUBIC)
    im.paste(drawing, (x * S, y * S), drawing)


def picture(name, title, lines, cards, tilt=0, flip=False, thrown=()):
    im = Image.new("RGB", (W * S, H * S))
    for each in cards:
        card(im, *each)
    who = me.transpose(Image.FLIP_LEFT_RIGHT) if flip else me
    who = who.rotate(tilt, Image.BICUBIC, expand=True)
    height = 430 * S
    who = who.resize((round(who.width * height / who.height), height), Image.LANCZOS)
    im.paste(who, (70 * S, (H - 385) * S), who)
    for each in thrown:
        emoji(im, *each)
    draw = ImageDraw.Draw(im)
    draw.text((90 * S, 64 * S), title, font=BIG, fill=(255, 255, 255))
    for at, line in enumerate(lines):
        draw.text((92 * S, (180 + 50 * at) * S), line, font=SMALL, fill=(165, 172, 168))
    corners(im.resize((W, H), Image.LANCZOS), 32).save(f"{out}/{name}.webp", quality=90, method=6)


os.makedirs(out, exist_ok=True)
picture("房间", "谁在说话，一眼看到", ["延迟和丢包也直接显示"],
        [("p_room", (0, 80, 1080, 1290), 840, 56, 690)])
picture("声音", "三种降噪，随你选", ["回声消除、自动调节音量、防爆音"],
        [("p_sound", (0, 1100, 1080, 2010), 840, 72, 690)], flip=True)
picture("一起玩", "番茄笑脸，说扔就扔", ["28 种表情，15 种互动表情，16 种音效"],
        [("p_emoji", (0, 1364, 1080, 2320), 840, 56, 690)], tilt=-8,
        thrown=[("tomato", 520, 330, 120, 20), ("tomato-drop", 660, 300, 40), ("tomato-drop", 700, 345, 26, 40),
                ("joy", 600, 530, 90, -12), ("heart", 470, 560, 64, 14)])
