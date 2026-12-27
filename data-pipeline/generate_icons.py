"""Generate multi-resolution BornoFlow icons for Windows, Linux IBus, and System Tray.

If `assets/icons/bornoflow.png` does not exist yet, creates a clean 512x512 rounded-square
placeholder (deep teal gradient + crisp white Bengali `ব`). If it ALREADY exists (e.g. a
custom user-provided logo), preserves it untouched and derives all platform assets from it:
- `assets/icons/bornoflow.ico` (16, 24, 32, 48, 64, 128, 256)
- `assets/icons/bornoflow_256.png`
- `assets/icons/bornoflow_64.png`
- `assets/icons/tray_bn.ico` (brand icon + bright teal/green status dot, 16–64)
- `assets/icons/tray_en.ico` (muted brand icon + neutral slate status dot, 16–64)
"""

from __future__ import annotations

import io
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageEnhance, ImageFont

REPO_ROOT = Path(__file__).resolve().parent.parent
ICONS_DIR = REPO_ROOT / "assets" / "icons"
MASTER_PNG = ICONS_DIR / "bornoflow.png"

ICO_SIZES = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
TRAY_SIZES = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64)]


def _find_bengali_font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = [
        Path(r"C:\Windows\Fonts\Nirmala.ttc"),
        Path(r"C:\Windows\Fonts\NirmalaB.ttf"),
        Path(r"C:\Windows\Fonts\NirmalaS.ttf"),
        Path("/usr/share/fonts/truetype/noto/NotoSansBengali-Bold.ttf"),
        Path("/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf"),
        Path("/usr/share/fonts/truetype/lohit-bengali/Lohit-Bengali.ttf"),
        Path("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
    ]
    for path in candidates:
        if path.exists():
            try:
                return ImageFont.truetype(str(path), size=size)
            except OSError:
                continue
    return ImageFont.load_default()


def generate_placeholder_master(dest: Path) -> None:
    """Create a crisp 512x512 deep-teal rounded-square placeholder with Bengali `ব`."""
    hi = 1024  # 2x supersampling for clean anti-aliased curves
    margin = 48
    radius = 216

    # Diagonal teal gradient (#0B3B45 -> #0F767E -> #14B8A6).
    grad = Image.new("RGBA", (hi, hi), (0, 0, 0, 0))
    px = grad.load()
    assert px is not None
    c0 = (11, 59, 69)
    c1 = (15, 118, 126)
    c2 = (20, 184, 166)
    for y in range(hi):
        ty = y / (hi - 1)
        for x in range(hi):
            tx = x / (hi - 1)
            t = 0.55 * tx + 0.45 * (1.0 - ty)
            if t < 0.5:
                u = t * 2.0
                r = int(c0[0] + (c1[0] - c0[0]) * u)
                g = int(c0[1] + (c1[1] - c0[1]) * u)
                b = int(c0[2] + (c1[2] - c0[2]) * u)
            else:
                u = (t - 0.5) * 2.0
                r = int(c1[0] + (c2[0] - c1[0]) * u)
                g = int(c1[1] + (c2[1] - c1[1]) * u)
                b = int(c1[2] + (c2[2] - c1[2]) * u)
            px[x, y] = (r, g, b, 255)

    mask = Image.new("L", (hi, hi), 0)
    mdraw = ImageDraw.Draw(mask)
    mdraw.rounded_rectangle(
        [margin, margin, hi - margin, hi - margin],
        radius=radius,
        fill=255,
    )
    canvas = Image.new("RGBA", (hi, hi), (0, 0, 0, 0))
    canvas.paste(grad, (0, 0), mask)

    # Subtle inner border highlight.
    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle(
        [margin + 10, margin + 10, hi - margin - 10, hi - margin - 10],
        radius=radius - 8,
        outline=(255, 255, 255, 48),
        width=8,
    )

    # Centered crisp white Bengali `ব`.
    font = _find_bengali_font(size=540)
    glyph_layer = Image.new("RGBA", (hi, hi), (0, 0, 0, 0))
    gdraw = ImageDraw.Draw(glyph_layer)
    bbox = gdraw.textbbox((0, 0), "ব", font=font)
    gw, gh = bbox[2] - bbox[0], bbox[3] - bbox[1]
    gx = (hi - gw) // 2 - bbox[0]
    gy = (hi - gh) // 2 - bbox[1] - 12
    gdraw.text((gx, gy), "ব", font=font, fill=(255, 255, 255, 255))
    canvas.alpha_composite(glyph_layer)

    out = canvas.resize((512, 512), Image.Resampling.LANCZOS)
    dest.parent.mkdir(parents=True, exist_ok=True)
    out.save(dest, format="PNG")
    print(f"[created] placeholder master icon: {dest}")


def to_square_rgba(img: Image.Image) -> Image.Image:
    rgba = img.convert("RGBA")
    w, h = rgba.size
    if w == h:
        return rgba
    side = max(w, h)
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(rgba, ((side - w) // 2, (side - h) // 2), rgba)
    return canvas


def make_tray_variant(base_square: Image.Image, *, active_bn: bool) -> Image.Image:
    """Create a 256x256 tray icon variant with a crisp status dot in bottom-right."""
    size = 512
    img = base_square.resize((size, size), Image.Resampling.LANCZOS)
    if not active_bn:
        # Slightly mute saturation & brightness so EN mode reads neutrally at a glance.
        rgb = ImageEnhance.Color(img.convert("RGB")).enhance(0.22)
        rgb = ImageEnhance.Brightness(rgb).enhance(0.88)
        r, g, b = rgb.split()
        a = img.split()[3]
        img = Image.merge("RGBA", (r, g, b, a))

    overlay = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    cx = int(size * 0.77)
    cy = int(size * 0.77)
    outer_r = int(size * 0.21)
    inner_r = int(size * 0.145)
    # High-contrast ring separates the badge cleanly on both light and dark taskbars.
    draw.ellipse(
        [cx - outer_r, cy - outer_r, cx + outer_r, cy + outer_r],
        fill=(15, 23, 42, 245) if active_bn else (30, 41, 59, 235),
    )
    dot_color = (16, 210, 145, 255) if active_bn else (148, 163, 184, 255)
    draw.ellipse(
        [cx - inner_r, cy - inner_r, cx + inner_r, cy + inner_r],
        fill=dot_color,
    )
    img.alpha_composite(overlay)
    return img.resize((256, 256), Image.Resampling.LANCZOS)


def main() -> int:
    ICONS_DIR.mkdir(parents=True, exist_ok=True)
    if not MASTER_PNG.exists():
        generate_placeholder_master(MASTER_PNG)
    else:
        print(f"[keep] using existing master icon: {MASTER_PNG}")

    master = to_square_rgba(Image.open(MASTER_PNG))
    print(f"[info] master dimensions: {master.size[0]}x{master.size[1]} RGBA")

    # Main multi-resolution Windows ICO (exe + Explorer + Taskbar + Setup installer).
    ico_path = ICONS_DIR / "bornoflow.ico"
    ico_src = master.resize((256, 256), Image.Resampling.LANCZOS)
    ico_src.save(ico_path, format="ICO", sizes=ICO_SIZES)

    # Linux IBus / desktop theme PNGs.
    png_256 = ICONS_DIR / "bornoflow_256.png"
    png_64 = ICONS_DIR / "bornoflow_64.png"
    master.resize((256, 256), Image.Resampling.LANCZOS).save(png_256, format="PNG")
    master.resize((64, 64), Image.Resampling.LANCZOS).save(png_64, format="PNG")

    # Tray variants (embedded in bornoflow-windows.exe as resources 2 and 3).
    tray_bn_path = ICONS_DIR / "tray_bn.ico"
    tray_en_path = ICONS_DIR / "tray_en.ico"
    make_tray_variant(master, active_bn=True).save(tray_bn_path, format="ICO", sizes=TRAY_SIZES)
    make_tray_variant(master, active_bn=False).save(tray_en_path, format="ICO", sizes=TRAY_SIZES)

    print("\nGenerated icon assets:")
    for path in (MASTER_PNG, ico_path, png_256, png_64, tray_bn_path, tray_en_path):
        print(f"  {path.name:18s} {path.stat().st_size:8,d} bytes")
    return 0


if __name__ == "__main__":
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    raise SystemExit(main())
