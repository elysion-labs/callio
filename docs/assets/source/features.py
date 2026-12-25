# Draws the pictures of a release: the character with what is new, as phones show it.
# python docs/assets/source/features.py SCREENSHOTS docs/assets/releases/0.1.0
# SCREENSHOTS holds 1080x2400 pictures of a phone. Needs Pillow and the fonts of Windows.
import os
import sys

from PIL import Image, ImageDraw, ImageFont

shots, out = sys.argv[1:3]
here = os.path.dirname(os.path.abspath(__file__))
# Drawn at twice the size.
W, H, S = 1600, 720, 2
FONTS = "C:/Windows/Fonts/"
BIG = ImageFont.truetype(FONTS + "msyhbd.ttc", 84 * S)
SMALL = ImageFont.truetype(FONTS + "msyh.ttc", 32 * S)
im = Image.new("RGB", (W * S, H * S))


def corners(part, radius):
    mask = Image.new("L", part.size)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, part.width - 1, part.height - 1], radius, fill=255)
    part = part.convert("RGBA")
    part.putalpha(mask)
    return part


def card(name, crop, x, y, width, radius=36, edge=True, pad=0):
    """A part of a screenshot as a card of its own, with `pad` pixels more above and below."""
    shot = Image.open(f"{shots}/{name}.png").convert("RGB").crop(crop)
    part = Image.new("RGB", (shot.width, shot.height + 2 * pad), shot.getpixel((shot.width // 2, 0)))
    part.paste(shot, (0, pad))
    part = part.resize((width * S, round(part.height * width * S / part.width)), Image.LANCZOS)
    part = corners(part, radius * S)
    if edge:
        around = [0, 0, part.width - 1, part.height - 1]
        ImageDraw.Draw(part).rounded_rectangle(around, radius * S, outline=(62, 65, 70), width=2 * S)
    im.paste(part, (x * S, y * S), part)


def draw(file, x, y, width, turn=0):
    art = Image.open(file).convert("RGBA")
    art = art.resize((width * S, round(art.height * width * S / art.width)), Image.LANCZOS)
    art = art.rotate(turn, Image.BICUBIC, expand=True)
    im.paste(art, (x * S, y * S), art)


def character(pose, x, y, width):
    draw(f"{here}/mascot-{pose}.webp", x, y, width)


def emoji(name, x, y, width, turn=0):
    draw(f"{here}/../../../apps/callio/assets/emoji/{name}.webp", x, y, width, turn)


def words(x, y, title, line):
    pen = ImageDraw.Draw(im)
    pen.multiline_text((x * S, y * S), title, font=BIG, fill=(255, 255, 255), spacing=8 * S)
    below = y + 118 * (title.count("\n") + 1) + 22
    pen.multiline_text(((x + 4) * S, below * S), line, font=SMALL, fill=(165, 172, 168), spacing=14 * S)


def save(name):
    corners(im.resize((W, H), Image.LANCZOS), 32).save(f"{out}/{name}.webp", quality=90, method=6)
    im.paste((0, 0, 0), (0, 0, im.width, im.height))


os.makedirs(out, exist_ok=True)

# She looks around the edge of the room.
card("p_room", (0, 80, 1080, 1290), 70, 76, 580)
character("room", 562, 130, 560)
words(1190, 200, "谁在说话\n一眼看到", "延迟和丢包\n也直接显示")
save("房间")

character("sound", 850, 14, 640)
card("p_sound", (0, 1738, 1080, 2010), 740, 462, 780, pad=22)
words(90, 190, "吵闹留在外面\n只听见朋友", "三种降噪、回声消除\n自动调节音量、防爆音")
save("声音")

words(90, 56, "看准了，扔！", "28 种表情，15 种互动表情，16 种音效")
character("play", 50, 262, 760)
card("p_room", (553, 228, 1041, 716), 1040, 126, 468, 0, edge=False)
emoji("tomato-splat", 1162, 176, 224)
emoji("tomato", 840, 250, 104, 24)
emoji("tomato-drop", 800, 330, 26)
emoji("tomato-drop", 772, 352, 16, 40)
emoji("tomato-drop", 1120, 160, 30, 20)
emoji("tomato-drop", 1400, 170, 26, 70)
emoji("tomato-drop", 1412, 330, 36, 120)
save("一起玩")
