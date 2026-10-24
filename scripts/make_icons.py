"""Renders the Subliminal app icon at every size the installers need.

Usage: python3 scripts/make_icons.py  (writes into assets/icons/)
"""
from pathlib import Path
from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "assets" / "icons"
S = 1024  # master size


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def master():
    top, bottom = (124, 92, 252), (34, 193, 195)
    grad = Image.new("RGB", (S, S))
    px = grad.load()
    for y in range(S):
        for x in range(S):
            t = (x * 0.35 + y * 0.65) / S
            px[x, y] = lerp(top, bottom, min(1.0, t))
    mask = Image.new("L", (S, S), 0)
    m = int(S * 0.08)
    ImageDraw.Draw(mask).rounded_rectangle((m, m, S - m, S - m), radius=int(S * 0.2), fill=255)
    icon = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    icon.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(icon)
    white = (255, 255, 255, 240)
    faint = (255, 255, 255, 150)
    x0 = int(S * 0.24)
    h = int(S * 0.065)
    rows = [(0.30, 0.52, white), (0.42, 0.40, faint), (0.54, 0.30, faint), (0.66, 0.46, white)]
    for y, w, color in rows:
        yy = int(S * y)
        d.rounded_rectangle((x0, yy, x0 + int(S * w), yy + h), radius=h // 2, fill=color)
    # The caret.
    cx = x0 + int(S * 0.36)
    d.rounded_rectangle((cx, int(S * 0.515), cx + int(S * 0.04), int(S * 0.62)), radius=int(S * 0.02), fill=white)
    return icon


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    img = master()
    sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    for s in sizes:
        img.resize((s, s), Image.LANCZOS).save(OUT / f"subliminal-{s}.png")
    img.resize((256, 256), Image.LANCZOS).save(OUT / "subliminal.png")
    img.save(OUT / "subliminal.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
    img.save(OUT / "subliminal.icns")
    print("icons written to", OUT)


if __name__ == "__main__":
    main()
