"""Generate Victor AI's transparent logo assets (.png, .ico, 64x64 BGRA) from the emblem."""

from __future__ import annotations

from collections import deque
from pathlib import Path
from PIL import Image


def is_checkerboard_bg(r: int, g: int, b: int) -> bool:
    """True for neutral grey/white checkerboard squares baked into JPEG exports."""
    hi = max(r, g, b)
    lo = min(r, g, b)
    return lo >= 170 and (hi - lo) <= 28


def cutout_emblem(src: Image.Image) -> Image.Image:
    """Flood-fill remove outer checkerboard + inner A-hole checkerboard, then square-crop."""
    rgba = src.convert("RGBA")
    w, h = rgba.size
    px = rgba.load()

    visited = [[False] * w for _ in range(h)]
    q: deque[tuple[int, int]] = deque()

    def push_if_bg(x: int, y: int) -> None:
        if 0 <= x < w and 0 <= y < h and not visited[y][x]:
            r, g, b, _ = px[x, y]
            if is_checkerboard_bg(r, g, b):
                visited[y][x] = True
                q.append((x, y))

    for x in range(w):
        push_if_bg(x, 0)
        push_if_bg(x, h - 1)
    for y in range(h):
        push_if_bg(0, y)
        push_if_bg(w - 1, y)

    while q:
        cx, cy = q.popleft()
        px[cx, cy] = (0, 0, 0, 0)
        for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
            push_if_bg(nx, ny)

    # Soften 1px halo fringe where opaque border meets transparency.
    for y in range(1, h - 1):
        for x in range(1, w - 1):
            r, g, b, a = px[x, y]
            if a == 0:
                continue
            hi, lo = max(r, g, b), min(r, g, b)
            if lo >= 135 and (hi - lo) <= 25:
                neighbors_clear = sum(
                    1 for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)) if px[nx, ny][3] == 0
                )
                if neighbors_clear >= 1:
                    px[x, y] = (r, g, b, 0)

    bbox = rgba.getbbox()
    if not bbox:
        return rgba
    cropped = rgba.crop(bbox)
    cw, ch = cropped.size
    side = int(max(cw, ch) * 1.10)
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(cropped, ((side - cw) // 2, (side - ch) // 2), cropped)
    return canvas


def write_premultiplied_bgra(img: Image.Image, size: int, dst: Path) -> None:
    """Save `size`x`size` premultiplied BGRA bytes for zero-dependency Win32 UpdateLayeredWindow."""
    resized = img.resize((size, size), Image.Resampling.LANCZOS)
    raw = bytearray(size * size * 4)
    px = resized.load()
    idx = 0
    for y in range(size):
        for x in range(size):
            r, g, b, a = px[x, y]
            raw[idx] = (b * a + 127) // 255
            raw[idx + 1] = (g * a + 127) // 255
            raw[idx + 2] = (r * a + 127) // 255
            raw[idx + 3] = a
            idx += 4
    dst.write_bytes(bytes(raw))


def main(source_override: str | None = None) -> None:
    root = Path(__file__).resolve().parent.parent
    assets = root / "clients" / "windows" / "assets"
    assets.mkdir(parents=True, exist_ok=True)
    src_path = Path(source_override) if source_override else (assets / "victor_logo.png")
    emblem = cutout_emblem(Image.open(src_path)) if src_path.suffix.lower() != ".png" else Image.open(src_path).convert("RGBA")

    png_out = assets / "victor_logo.png"
    emblem.resize((256, 256), Image.Resampling.LANCZOS).save(png_out, format="PNG")

    ico_out = assets / "victor.ico"
    sizes = [256, 48, 32, 16]
    base = emblem.resize((sizes[0], sizes[0]), Image.Resampling.LANCZOS)
    extras = [emblem.resize((sz, sz), Image.Resampling.LANCZOS) for sz in sizes[1:]]
    base.save(ico_out, format="ICO", append_images=extras)

    bgra64 = assets / "victor_logo_64.bgra"
    bgra16 = assets / "victor_logo_16.bgra"
    write_premultiplied_bgra(emblem, 64, bgra64)
    write_premultiplied_bgra(emblem, 16, bgra16)
    print(f"Wrote {png_out}, {ico_out}, {bgra64}, {bgra16}")


if __name__ == "__main__":
    import sys

    main(sys.argv[1] if len(sys.argv) > 1 else None)
