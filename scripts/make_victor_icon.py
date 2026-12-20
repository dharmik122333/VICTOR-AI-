"""Generate Victor AI's crisp geometric V/ icon (.ico) for Windows executables and tray."""

from __future__ import annotations

from pathlib import Path
from PIL import Image, ImageDraw


def draw_icon(size: int) -> Image.Image:
    """Render an anti-aliased #0c0d10 + #ff5722 V/ badge at `size`x`size`."""
    scale = 4
    s = size * scale
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    margin = max(2, s // 16)
    radius = max(4, s // 5)
    # Dark obsidian card with warm orange border accent
    d.rounded_rectangle(
        [margin, margin, s - margin - 1, s - margin - 1],
        radius=radius,
        fill=(12, 13, 16, 255),
        outline=(255, 87, 34, 255),
        width=max(2, s // 18),
    )

    # Geometric 'V' in bright ivory (#efede6)
    stroke = max(3, s // 10)
    lx, rx, cy = int(s * 0.25), int(s * 0.56), int(s * 0.72)
    ty = int(s * 0.27)
    mx = int((lx + rx) * 0.5)
    d.line([(lx, ty), (mx, cy), (rx, ty)], fill=(239, 237, 230, 255), width=stroke, joint="curve")

    # Sharp orange diagonal slash '/'
    sx0, sy0 = int(s * 0.62), int(s * 0.73)
    sx1, sy1 = int(s * 0.78), int(s * 0.26)
    d.line([(sx0, sy0), (sx1, sy1)], fill=(255, 87, 34, 255), width=stroke)

    return img.resize((size, size), Image.Resampling.LANCZOS)


def main() -> None:
    root = Path(__file__).resolve().parent.parent
    out = root / "clients" / "windows" / "assets" / "victor.ico"
    out.parent.mkdir(parents=True, exist_ok=True)
    sizes = [256, 48, 32, 16]
    base = draw_icon(sizes[0])
    extras = [draw_icon(sz) for sz in sizes[1:]]
    base.save(out, format="ICO", append_images=extras)
    print(f"Wrote {out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
