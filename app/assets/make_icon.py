"""Draws assets/lull.ico (and lull.png for the README). Run: python make_icon.py"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

S = 1024  # draw large, then downsample
here = Path(__file__).parent

def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))

# Dusk gradient, top to bottom.
top, bottom = (28, 30, 74), (74, 120, 190)
grad = Image.new("RGB", (S, S))
gd = ImageDraw.Draw(grad)
for y in range(S):
    gd.line([(0, y), (S, y)], fill=lerp(top, bottom, y / (S - 1)))

# Rounded-square mask.
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([40, 40, S - 40, S - 40], radius=220, fill=255)

art = grad.copy()
d = ImageDraw.Draw(art)

# Crescent moon: a disc minus an offset disc, with a soft glow.
moon = Image.new("L", (S, S), 0)
md = ImageDraw.Draw(moon)
cx, cy, r = 600, 400, 230
md.ellipse([cx - r, cy - r, cx + r, cy + r], fill=255)
md.ellipse([cx - r + 130, cy - r - 70, cx + r + 130, cy + r - 70], fill=0)
glow = moon.filter(ImageFilter.GaussianBlur(40))
art.paste((150, 170, 235), (0, 0), glow.point(lambda v: v * 0.6))
art.paste((246, 236, 205), (0, 0), moon)

# Two calm water lines.
for y, w, a in [(760, 30, 230), (850, 22, 150)]:
    line = Image.new("L", (S, S), 0)
    ImageDraw.Draw(line).rounded_rectangle([210, y - w // 2, S - 210, y + w // 2], radius=w // 2, fill=a)
    art.paste((235, 240, 255), (0, 0), line)

icon = Image.new("RGBA", (S, S), (0, 0, 0, 0))
icon.paste(art, (0, 0), mask)

big = icon.resize((256, 256), Image.LANCZOS)
big.save(here / "lull.png")
big.save(here / "lull.ico", sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (128, 128), (256, 256)])
print("ok")
