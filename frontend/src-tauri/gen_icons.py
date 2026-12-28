"""Generate app icons matching the brand mark (purple gradient 'Q').

Replaces the Tauri icon set under src-tauri/icons with a rounded-square
purple gradient (#3654F4 -> #6C7CFF) containing a white 'Q', like the
sidebar brand-mark.

Uses Pillow's native ICO/ICNS writers so the files are valid for Tauri.
"""
import math
import os
from PIL import Image, ImageDraw

ICONS_DIR = "icons"
SIZES = [32, 64, 128, 256, 512]
ACCENT = (0x36, 0x54, 0xF4)
ACCENT2 = (0x6C, 0x7C, 0xFF)


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def gradient(cx, cy, max_r):
    def f(x, y):
        d = math.hypot(x - cx, y - cy) / max_r
        return lerp(ACCENT, ACCENT2, min(1.0, d))
    return f


def make_icon(size):
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    r = max(1, int(size * 0.22))
    draw.rounded_rectangle([0, 0, size - 1, size - 1], radius=r, fill=ACCENT)
    grad = Image.new("RGBA", (size, size))
    gp = grad.load()
    gfn = gradient(size / 2, size / 2, size * 0.75)
    for y in range(size):
        for x in range(size):
            gp[x, y] = gfn(x, y) + (255,)
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, size - 1, size - 1], radius=r, fill=255
    )
    img.paste(grad, (0, 0), mask)

    draw = ImageDraw.Draw(img)
    cx, cy = size / 2, size / 2
    ring_w = max(2, int(size * 0.07))
    ring_r = size * 0.24
    draw.ellipse(
        [cx - ring_r, cy - ring_r * 1.05, cx + ring_r, cy + ring_r * 1.05],
        outline=(255, 255, 255, 255),
        width=int(ring_w),
    )
    tail_w = max(2, int(size * 0.07))
    tail_len = size * 0.20
    draw.line(
        [cx + ring_r * 0.72, cy + ring_r * 0.72,
         cx + ring_r * 0.72 + tail_len, cy + ring_r * 0.72 + tail_len],
        fill=(255, 255, 255, 255),
        width=int(tail_w),
    )
    return img


def main():
    os.makedirs(ICONS_DIR, exist_ok=True)
    imgs = {s: make_icon(s) for s in SIZES}

    # PNGs referenced by tauri.conf.json
    imgs[32].save(f"{ICONS_DIR}/32x32.png", "PNG")
    imgs[64].save(f"{ICONS_DIR}/64x64.png", "PNG")
    imgs[128].save(f"{ICONS_DIR}/128x128.png", "PNG")
    imgs[128].save(f"{ICONS_DIR}/128x128@2x.png", "PNG")
    imgs[512].save(f"{ICONS_DIR}/icon.png", "PNG")

    # Windows .ico (Pillow writes a valid BMP-in-ICO; derive all sizes
    # from the 256px master so every resolution is embedded).
    ico_sizes = [(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
    imgs[256].save(f"{ICONS_DIR}/icon.ico", "ICO", sizes=ico_sizes)

    # macOS .icns (Pillow derives sub-icons from a 512 image)
    imgs[512].save(f"{ICONS_DIR}/icon.icns", "ICNS")

    print("icons generated")


if __name__ == "__main__":
    main()
