"""Draws assets/sundown.ico, and sundown.png for the README. Run: python make_icon.py

The colors come from docs/images/banner.jpg.
"""
from pathlib import Path
from PIL import Image, ImageDraw

here = Path(__file__).parent
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]

SKY = (64, 81, 107)
BAND = (201, 113, 99)
SUN = (252, 231, 168)
GLINT = (232, 162, 110)
SEA = (40, 49, 66)


def draw(size):
    """One size, with its edges on whole pixels so that small icons stay sharp."""
    k = 8  # draw large, then downsample
    n = size * k
    px = lambda part: round(size * part) * k

    art = Image.new("RGB", (n, n), SKY)
    d = ImageDraw.Draw(art)
    horizon = px(0.59)
    d.rectangle([0, px(0.42), n, horizon], fill=BAND)
    r = px(0.31)
    d.ellipse([n // 2 - r, horizon - r, n // 2 + r, horizon + r], fill=SUN)
    d.rectangle([0, horizon, n, n], fill=SEA)

    # The reflection: two bars, or one where two would blur together.
    bars = [(0.66, 0.25, GLINT), (0.78, 0.155, BAND)] if size >= 24 else [(0.70, 0.25, GLINT)]
    height = max(k, px(0.06))
    for top, half, color in bars:
        y, w = px(top), px(half)
        d.rounded_rectangle([n // 2 - w, y, n // 2 + w - 1, y + height - 1], radius=height // 2, fill=color)

    mask = Image.new("L", (n, n), 0)
    edge = px(0.03)
    ImageDraw.Draw(mask).rounded_rectangle([edge, edge, n - edge - 1, n - edge - 1], radius=int(n * 0.22), fill=255)
    art.putalpha(mask)
    return art.resize((size, size), Image.LANCZOS)


icons = [draw(size) for size in SIZES]
icons[-1].save(here / "sundown.png")
icons[-1].save(here / "sundown.ico", sizes=[(s, s) for s in SIZES], append_images=icons[:-1])
