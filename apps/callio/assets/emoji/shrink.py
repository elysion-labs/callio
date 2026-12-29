"""Scales generated drawings down for the app. They keep the transparency they came with.

Usage: python assets/emoji/shrink.py FOLDER_OF_PNGS
"""

import sys
from pathlib import Path

from PIL import Image

HERE = Path(__file__).parent
# Three pixels for each point that the app shows them at.
LARGE = {
    "blast": 420,
    "bubble": 300,
    "cat-paw": 252,
    "corgi": 252,
    "corgi-back": 252,
    "impact": 320,
    "lightning": 380,
    "sheep": 252,
    "sheep-large": 480,
    "sheep-party": 640,
}
SPLAT, EMOJI = 252, 192

for source in sorted(Path(sys.argv[1]).glob("*.png")):
    name = source.stem
    marks = name.endswith("-splat") or name in ("scorch", "paw-print")
    side = LARGE.get(name, SPLAT if marks else EMOJI)
    drawing = Image.open(source).convert("RGBA").resize((side, side), Image.LANCZOS)
    drawing.save(HERE / f"{name}.webp", quality=90, alpha_quality=100, method=6)
