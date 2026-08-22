#!/usr/bin/env python3
"""Generate niimblue-rs app icons from the master SVG.

Run from anywhere:  python3 assets/icons/generate.py

Design: blue background + white label sticker (text bars + QR code).
macOS gets a square full-bleed image (the OS masks the corners itself);
Windows/Linux get rounded corners baked into the PNG/ICO.

Outputs:
  icon.svg                    master source (square, no baked corners)
  macos/icon.icns             macOS icon via iconutil
  macos/icon_1024.png         1024x1024 square master render
  windows/icon.ico            ICO with 16,24,32,48,64,128,256 (rounded)
  windows/icon_256.png        convenience 256px PNG (rounded)
  linux/icon-{16..512}.png    rounded PNGs
"""

import random
import shutil
import subprocess
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent  # assets/icons
TMP = ROOT / "_tmp"

# --- label layout (viewBox 1024x1024) ---
MOD = 12          # QR module size in px
GRID = 20         # 20x20 modules -> 240x240 QR box
QR_X, QR_Y = 412, 512
QR_COLOR = "#16356E"
EXCLUSIONS = [  # finder patterns + 1-module separator at TL/TR/BL
    (range(0, 8), range(0, 8)),
    (range(0, 8), range(12, 20)),
    (range(12, 20), range(0, 8)),
]


def qr_modules(rng: random.Random) -> str:
    d = []
    for r in range(GRID):
        for c in range(GRID):
            if any(r in rr and c in cc for rr, cc in EXCLUSIONS):
                continue
            if rng.random() < 0.52:
                x, y = QR_X + c * MOD, QR_Y + r * MOD
                d.append(f"M{x} {y}h{MOD}v{MOD}h-{MOD}z")
    return "".join(d)


def finder(x: int, y: int) -> str:
    d = 7 * MOD
    part = (
        f'<rect x="{x}" y="{y}" width="{d}" height="{d}" fill="{QR_COLOR}"/>'
        f'<rect x="{x + MOD}" y="{y + MOD}" width="{d - 2 * MOD}" height="{d - 2 * MOD}" fill="#FFFFFF"/>'
        f'<rect x="{x + 2 * MOD}" y="{y + 2 * MOD}" width="{d - 4 * MOD}" height="{d - 4 * MOD}" fill="{QR_COLOR}"/>'
    )
    return part


def build_svg() -> str:
    rng = random.Random(42)
    finders = "".join(
        finder(QR_X + (13 * MOD if c else 0), QR_Y + (13 * MOD if r else 0))
        for r, c in [(0, 0), (0, 13), (13, 0)]
    )
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#3382F6"/>
      <stop offset="1" stop-color="#0C55DE"/>
    </linearGradient>
  </defs>
  <rect width="1024" height="1024" fill="url(#bg)"/>
  <g transform="rotate(-8 512 512)">
    <rect x="292" y="202" width="440" height="620" rx="56" fill="#FFFFFF"/>
    <rect x="372" y="296" width="204" height="42" rx="21" fill="#C9DEFC"/>
    <rect x="372" y="368" width="264" height="42" rx="21" fill="#C9DEFC"/>
    <rect x="372" y="440" width="150" height="42" rx="21" fill="#C9DEFC"/>
    {finders}
    <path fill="{QR_COLOR}" d="{qr_modules(rng)}"/>
  </g>
</svg>
"""


def render(source: str, size: int = 1024) -> Image.Image:
    svg = TMP / "icon.svg"
    svg.write_text(source)
    out = TMP / f"render-{size}.png"
    subprocess.run(
        ["rsvg-convert", "-w", str(size), "-h", str(size), str(svg), "-o", str(out)],
        check=True,
    )
    return Image.open(out).convert("RGBA")


def rounded(img: Image.Image, radius_ratio: float) -> Image.Image:
    """Bake rounded corners (~17.6% radius, modern app-icon style)."""
    w, h = img.size
    mask = Image.new("L", (w, h), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, w - 1, h - 1], radius=int(min(w, h) * radius_ratio), fill=255)
    out = img.copy()
    out.putalpha(mask)
    return out


def main() -> None:
    TMP.mkdir(exist_ok=True)
    svg = build_svg()
    (ROOT / "icon.svg").write_text(svg)

    master = render(svg)

    # --- macOS: square full-bleed ---
    mac = ROOT / "macos"
    mac.mkdir(exist_ok=True)
    master.save(mac / "icon_1024.png")
    iconset = TMP / "icon.iconset"
    if iconset.exists():
        shutil.rmtree(iconset)
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        master.resize((size, size), Image.Resampling.LANCZOS).save(iconset / f"icon_{size}x{size}.png")
        master.resize((size * 2, size * 2), Image.Resampling.LANCZOS).save(iconset / f"icon_{size}x{size}@2x.png")
    subprocess.run(
        ["iconutil", "-c", "icns", str(iconset), "-o", str(mac / "icon.icns")],
        check=True,
    )

    # --- non-macOS: rounded corners baked in ---
    round_master = rounded(master, 0.176)
    linux = ROOT / "linux"
    linux.mkdir(exist_ok=True)
    win_ico = []
    for size in (16, 24, 32, 48, 64, 96, 128, 256, 512):
        png = round_master.resize((size, size), Image.Resampling.LANCZOS)
        png.save(linux / f"icon-{size}.png")
        if size <= 256:
            p = TMP / f"win-{size}.png"
            png.save(p)
            win_ico.append(str(p))
    windows = ROOT / "windows"
    windows.mkdir(exist_ok=True)
    subprocess.run(["magick", *win_ico, str(windows / "icon.ico")], check=True)
    round_master.resize((256, 256), Image.Resampling.LANCZOS).save(windows / "icon_256.png")

    shutil.rmtree(TMP)
    print("icon generation done")


if __name__ == "__main__":
    main()
