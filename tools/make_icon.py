"""Regenerates assets/icon.png and assets/icon.ico (requires Pillow)."""
import math
from pathlib import Path
from PIL import Image, ImageDraw

S = 1024
img = Image.new("RGBA", (S, S))
d = ImageDraw.Draw(img)

def hexagon(r):
    return [(S / 2 + r * math.sin(math.radians(60 * i)),
             S / 2 - r * math.cos(math.radians(60 * i))) for i in range(6)]

d.polygon(hexagon(500), fill="#E8A02C")
d.polygon(hexagon(410), fill="#1F242D")
for y, x2, color in ((400, 700, "#E8A02C"), (512, 700, "#F4F1EA"), (624, 570, "#F4F1EA")):
    d.rounded_rectangle((324, y - 28, x2, y + 28), 28, fill=color)

out = Path(__file__).resolve().parent.parent / "assets"
big = img
img = img.resize((256, 256), Image.LANCZOS)
img.save(out / "icon.png")
img.save(out / "icon.ico", sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])

# Website, and Android's adaptive icon (whose outer third may be cropped away).
root = out.parent
for size in (192, 512):
    big.resize((size, size), Image.LANCZOS).save(root / "web" / f"icon-{size}.png")

def padded(size, scale, background):
    canvas = Image.new("RGBA", (size, size), background)
    inner = round(size * scale)
    canvas.alpha_composite(big.resize((inner, inner), Image.LANCZOS), ((size - inner) // 2,) * 2)
    return canvas

padded(512, 0.7, "#F4F1EA").save(root / "web" / "icon-maskable.png")
res = root / "android/app/src/main/res/drawable-nodpi"
res.mkdir(parents=True, exist_ok=True)
padded(432, 0.58, (0, 0, 0, 0)).save(res / "icon_foreground.png")
