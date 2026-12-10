#!/usr/bin/env python3
"""Generate the HarborDesk studio wallpaper and Dock art.

The artwork is procedural. It does not read wallpapers, application icons,
desktop state, or network resources. Every random choice comes from SEED.

Output contract
---------------
wall.bgr       960 x 360, top-down BGR24, no header
edge.bgra      128 x 128, top-down premultiplied BGRA32, no header
chrome.bgra    128 x 128, top-down premultiplied BGRA32, no header
firefox.bgra   128 x 128, top-down premultiplied BGRA32, no header
wifi.bgra      128 x 128, top-down premultiplied BGRA32, no header
bluetooth.bgra 128 x 128, top-down premultiplied BGRA32, no header
weather.bgra   128 x 128, top-down premultiplied BGRA32, no header
center.bgra    128 x 128, top-down premultiplied BGRA32, no header

The icon border outside ten pixels is fully transparent. Premultiplied
channels are clamped so that B, G and R never exceed A.
"""

from __future__ import annotations

import argparse
import hashlib
import math
import os
import random
import sys
import tempfile
from pathlib import Path
from typing import Iterable, Sequence

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont, ImageOps


ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUT = ROOT / "src" / "native" / "studio" / "art"
DEFAULT_PREVIEW = ROOT / "target" / "studio-art-preview" / "contact-sheet.png"

WALL_W, WALL_H = 960, 360
ICON_SIZE = 128
ICON_BORDER = 10
WATER_Y = 258
SEED = 0x51C0A7E
WALL_SS = 2
ICON_SS = 4

ICON_NAMES = (
    "edge",
    "chrome",
    "firefox",
    "wifi",
    "bluetooth",
    "weather",
    "center",
)

RGBA = tuple[int, int, int, int]
RGB = tuple[int, int, int]


def clamp8(value: float) -> int:
    return max(0, min(255, int(round(value))))


def mix(a: RGB | RGBA, b: RGB | RGBA, t: float) -> tuple[int, ...]:
    return tuple(clamp8(x + (y - x) * t) for x, y in zip(a, b))


def color_at(stops: Sequence[tuple[float, RGB]], t: float) -> RGB:
    t = max(0.0, min(1.0, t))
    if t <= stops[0][0]:
        return stops[0][1]
    for (p0, c0), (p1, c1) in zip(stops, stops[1:]):
        if t <= p1:
            span = max(1e-9, p1 - p0)
            return mix(c0, c1, (t - p0) / span)  # type: ignore[return-value]
    return stops[-1][1]


def vertical_gradient(
    size: tuple[int, int], stops: Sequence[tuple[float, RGB]]
) -> Image.Image:
    w, h = size
    strip = Image.new("RGB", (1, h))
    px = strip.load()
    for y in range(h):
        px[0, y] = color_at(stops, y / max(1, h - 1))
    return strip.resize((w, h), Image.Resampling.BILINEAR)


def horizontal_gradient(
    size: tuple[int, int], stops: Sequence[tuple[float, RGB]]
) -> Image.Image:
    w, h = size
    strip = Image.new("RGB", (w, 1))
    px = strip.load()
    for x in range(w):
        px[x, 0] = color_at(stops, x / max(1, w - 1))
    return strip.resize((w, h), Image.Resampling.BILINEAR)


def radial_mask(
    size: tuple[int, int],
    center: tuple[float, float],
    radii: tuple[float, float],
    power: float = 2.0,
) -> Image.Image:
    """White at the centre, black outside, with a smooth elliptical falloff."""
    cx, cy = center
    rx, ry = max(1.0, radii[0]), max(1.0, radii[1])
    w, h = size
    small = Image.radial_gradient("L").resize(
        (max(2, int(rx * 2)), max(2, int(ry * 2))),
        Image.Resampling.BICUBIC,
    )
    small = ImageOps.invert(small)
    if power != 1.0:
        small = small.point(lambda v: clamp8(255.0 * (v / 255.0) ** power))
    mask = Image.new("L", (w, h), 0)
    mask.paste(small, (int(round(cx - rx)), int(round(cy - ry))))
    return mask


def radial_mask_smooth(
    size: tuple[int, int],
    center: tuple[float, float],
    radii: tuple[float, float],
    power: float = 2.0,
) -> Image.Image:
    """Radial falloff that reaches exact zero at the ellipse boundary.

    PIL's radial_gradient has a nonzero value on the edge of its square, so
    using it directly leaves a rectangular step where the glow ends. This
    remaps the gradient so the inscribed circle is zero, then resizes it to
    the requested ellipse. The exponent flattens the slope at the outer edge,
    which is what makes the light read as air rather than a pasted card.
    """
    cx, cy = center
    rx, ry = max(1.0, radii[0]), max(1.0, radii[1])
    unit = Image.new("L", (256, 256))
    data = []
    for y in range(256):
        dy = (y + 0.5 - 128.0) / 128.0
        for x in range(256):
            dx = (x + 0.5 - 128.0) / 128.0
            d2 = dx * dx + dy * dy
            if d2 >= 1.0:
                data.append(0)
            else:
                data.append(clamp8(255.0 * ((1.0 - d2) ** power)))
    unit.putdata(data)
    small = unit.resize(
        (max(2, int(round(rx * 2))), max(2, int(round(ry * 2)))),
        Image.Resampling.BICUBIC,
    )
    mask = Image.new("L", size, 0)
    mask.paste(small, (int(round(cx - rx)), int(round(cy - ry))))
    return mask


def scaled_mask(mask: Image.Image, opacity: float, blur: float = 0.0) -> Image.Image:
    value = max(0, min(255, int(round(255 * opacity))))
    out = mask
    if blur > 0:
        out = out.filter(ImageFilter.GaussianBlur(blur))
    if value != 255:
        out = out.point(lambda v: (v * value + 127) // 255)
    return out


def composite_color(
    canvas: Image.Image,
    mask: Image.Image,
    color: RGB,
    opacity: float = 1.0,
    blur: float = 0.0,
) -> Image.Image:
    alpha = scaled_mask(mask, opacity, blur)
    layer = Image.new("RGBA", canvas.size, (*color, 0))
    layer.putalpha(alpha)
    return Image.alpha_composite(canvas, layer)


def composite_gradient(
    canvas: Image.Image,
    mask: Image.Image,
    stops: Sequence[tuple[float, RGB]],
    opacity: float = 1.0,
    blur: float = 0.0,
) -> Image.Image:
    alpha = scaled_mask(mask, opacity, blur)
    gradient = vertical_gradient(canvas.size, stops).convert("RGBA")
    gradient.putalpha(alpha)
    return Image.alpha_composite(canvas, gradient)


def add_glow(
    canvas: Image.Image,
    center: tuple[float, float],
    radii: tuple[float, float],
    color: RGB,
    opacity: float,
    power: float = 2.0,
) -> Image.Image:
    mask = radial_mask_smooth(canvas.size, center, radii, power)
    return composite_color(canvas, mask, color, opacity)


def band_mask(size: tuple[int, int], top: float, bottom: float, feather: float) -> Image.Image:
    """Soft horizontal band with linear shoulders."""
    w, h = size
    strip = Image.new("L", (1, h), 0)
    px = strip.load()
    feather = max(1.0, feather)
    for y in range(h):
        if y < top - feather or y > bottom + feather:
            value = 0.0
        elif y < top:
            value = (y - (top - feather)) / feather
        elif y <= bottom:
            value = 1.0
        else:
            value = 1.0 - (y - bottom) / feather
        px[0, y] = clamp8(value * 255)
    return strip.resize((w, h), Image.Resampling.BILINEAR)


def noise_image(size: tuple[int, int], rng: random.Random, cells: tuple[int, int]) -> Image.Image:
    cw, ch = cells
    small = Image.new("L", (cw, ch))
    small.putdata([rng.randrange(32, 225) for _ in range(cw * ch)])
    return small.resize(size, Image.Resampling.BICUBIC)


def fog_bank(
    canvas: Image.Image,
    rng: random.Random,
    top: float,
    bottom: float,
    color: RGB,
    opacity: float,
    feather: float,
    coarse: tuple[int, int] = (112, 18),
    blur: float = 12.0,
) -> Image.Image:
    size = canvas.size
    profile = band_mask(size, top, bottom, feather)
    n1 = noise_image(size, rng, coarse)
    n2 = noise_image(size, rng, (max(2, coarse[0] // 2), max(2, coarse[1] + 4)))
    # Mist should be large and soft. A high-frequency noise field multiplied
    # by a hard band leaves faint rectangular plate edges after downsampling;
    # this blend stays below a 25% contrast swing and is blurred generously.
    texture = Image.blend(n1, n2, 0.5).point(lambda v: 178 + (v * 77) // 255)
    texture = texture.filter(ImageFilter.GaussianBlur(max(2.0, blur * 0.55)))
    mask = ImageChops.multiply(profile, texture)
    return composite_color(canvas, mask, color, opacity, blur)


def write_bytes_atomic(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=path.name + ".", suffix=".tmp", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except FileNotFoundError:
            pass
        raise


def rgb_to_bgr_bytes(image: Image.Image) -> bytes:
    r, g, b = image.convert("RGB").split()
    return Image.merge("RGB", (b, g, r)).tobytes()


def bgr_bytes_to_rgb(data: bytes) -> Image.Image:
    return Image.frombytes("RGB", (WALL_W, WALL_H), data, "raw", "BGR")


def premultiplied_to_bytes(image: Image.Image) -> bytes:
    r, g, b, a = image.convert("RGBA").split()
    # RGBA channel order receives (blue, green, red, alpha); tobytes is then
    # physically B, G, R, A - the required BGRA memory layout.
    return Image.merge("RGBA", (b, g, r, a)).tobytes()


def bgra_bytes_to_premultiplied(data: bytes) -> Image.Image:
    return Image.frombytes("RGBA", (ICON_SIZE, ICON_SIZE), data, "raw", "BGRA")


def premultiply_and_downsample(canvas: Image.Image) -> Image.Image:
    """Premultiply at 4x, resample, then repair resampling overshoot."""
    r, g, b, a = canvas.split()
    pre = Image.merge(
        "RGBA",
        (
            ImageChops.multiply(r, a),
            ImageChops.multiply(g, a),
            ImageChops.multiply(b, a),
            a,
        ),
    )
    small = pre.resize((ICON_SIZE, ICON_SIZE), Image.Resampling.LANCZOS)
    px = small.load()
    for y in range(ICON_SIZE):
        for x in range(ICON_SIZE):
            rr, gg, bb, aa = px[x, y]
            if aa == 0:
                px[x, y] = (0, 0, 0, 0)
            else:
                px[x, y] = (min(rr, aa), min(gg, aa), min(bb, aa), aa)
    # A ten-pixel clean border is part of the visual language and the file
    # contract; clearing it after resampling avoids soft glow touching a tile
    # edge on dark Dock backgrounds.
    for y in range(ICON_SIZE):
        for x in range(ICON_SIZE):
            if x < ICON_BORDER or y < ICON_BORDER or x >= ICON_SIZE - ICON_BORDER or y >= ICON_SIZE - ICON_BORDER:
                px[x, y] = (0, 0, 0, 0)
    return small


def unpremultiply(image: Image.Image) -> Image.Image:
    out = image.copy().convert("RGBA")
    px = out.load()
    for y in range(out.height):
        for x in range(out.width):
            r, g, b, a = px[x, y]
            if a == 0:
                px[x, y] = (0, 0, 0, 0)
            else:
                px[x, y] = (
                    min(255, (r * 255 + a // 2) // a),
                    min(255, (g * 255 + a // 2) // a),
                    min(255, (b * 255 + a // 2) // a),
                    a,
                )
    return out


def canonical_points(points: Iterable[tuple[float, float]]) -> list[tuple[float, float]]:
    return [(float(x), float(y)) for x, y in points]


def cubic(p0: tuple[float, float], p1: tuple[float, float], p2: tuple[float, float],
          p3: tuple[float, float], samples: int = 24) -> list[tuple[float, float]]:
    out: list[tuple[float, float]] = []
    for i in range(samples + 1):
        t = i / samples
        u = 1.0 - t
        x = u * u * u * p0[0] + 3 * u * u * t * p1[0] + 3 * u * t * t * p2[0] + t * t * t * p3[0]
        y = u * u * u * p0[1] + 3 * u * u * t * p1[1] + 3 * u * t * t * p2[1] + t * t * t * p3[1]
        out.append((x, y))
    return out


def quad(p0: tuple[float, float], p1: tuple[float, float], p2: tuple[float, float],
         samples: int = 16) -> list[tuple[float, float]]:
    out: list[tuple[float, float]] = []
    for i in range(samples + 1):
        t = i / samples
        u = 1.0 - t
        out.append((u * u * p0[0] + 2 * u * t * p1[0] + t * t * p2[0],
                    u * u * p0[1] + 2 * u * t * p1[1] + t * t * p2[1]))
    return out


def rounded_polygon(points: Sequence[tuple[float, float]], radius: float,
                    samples: int = 8) -> list[tuple[float, float]]:
    pts = canonical_points(points)
    out: list[tuple[float, float]] = []
    count = len(pts)
    for i, current in enumerate(pts):
        prev = pts[(i - 1) % count]
        nxt = pts[(i + 1) % count]
        v1 = (prev[0] - current[0], prev[1] - current[1])
        v2 = (nxt[0] - current[0], nxt[1] - current[1])
        l1 = math.hypot(*v1) or 1.0
        l2 = math.hypot(*v2) or 1.0
        r = min(radius, l1 * 0.45, l2 * 0.45)
        a = (current[0] + v1[0] / l1 * r, current[1] + v1[1] / l1 * r)
        b = (current[0] + v2[0] / l2 * r, current[1] + v2[1] / l2 * r)
        out.extend(quad(a, current, b, samples))
    return out


def path_mask(size: tuple[int, int], path: Sequence[tuple[float, float]]) -> Image.Image:
    mask = Image.new("L", size, 0)
    ImageDraw.Draw(mask).polygon(path, fill=255)
    return mask


def stroke_mask(
    size: tuple[int, int],
    path: Sequence[tuple[float, float]],
    width: float,
    round_caps: bool = True,
) -> Image.Image:
    mask = Image.new("L", size, 0)
    draw = ImageDraw.Draw(mask)
    if len(path) > 1:
        draw.line(path, fill=255, width=max(1, int(round(width))), joint="curve")
    if round_caps:
        radius = width / 2.0
        for point in (path[0], path[-1]):
            draw.ellipse(
                [point[0] - radius, point[1] - radius, point[0] + radius, point[1] + radius],
                fill=255,
            )
    return mask


def fill_mask_gradient(
    canvas: Image.Image,
    mask: Image.Image,
    stops: Sequence[tuple[float, RGB]],
    opacity: float = 1.0,
) -> Image.Image:
    return composite_gradient(canvas, mask, stops, opacity)


def soften_mask(mask: Image.Image, radius: float) -> Image.Image:
    return mask.filter(ImageFilter.GaussianBlur(radius))


def drop_shadow(
    canvas: Image.Image,
    mask: Image.Image,
    offset: tuple[int, int],
    blur: float,
    opacity: float,
) -> Image.Image:
    shadow = Image.new("L", mask.size, 0)
    shadow.paste(mask, offset)
    shadow = shadow.filter(ImageFilter.GaussianBlur(blur))
    return composite_color(canvas, shadow, (0, 9, 12), opacity)


# ---------------------------------------------------------------------------
# Wallpaper
# ---------------------------------------------------------------------------


def make_ridge_points(
    width: int,
    scale: int,
    base: float,
    peaks: Sequence[tuple[float, float, float]],
    rng: random.Random,
) -> list[tuple[float, float]]:
    """Build a ridge from Gaussian shoulders plus two low-amplitude octaves."""
    step = max(2, 2 * scale)
    phase_a = rng.uniform(0.0, math.tau)
    phase_b = rng.uniform(0.0, math.tau)
    points: list[tuple[float, float]] = []
    for x in range(-step, width + step * 2, step):
        lift = 0.0
        for cx_f, height, spread_f in peaks:
            cx = cx_f * width
            spread = max(1.0, spread_f * width)
            d = (x - cx) / spread
            value = height * math.exp(-0.5 * d * d)
            if value > lift:
                lift = value
        detail = (
            1.7 * math.sin(x / (39.0 * scale) + phase_a)
            + 0.9 * math.sin(x / (13.5 * scale) + phase_b)
        )
        y = (base - lift) * scale + detail * scale
        points.append((float(x), float(y)))
    return points


def profile_y(points: Sequence[tuple[float, float]], x: float) -> float:
    if x <= points[0][0]:
        return points[0][1]
    for (x0, y0), (x1, y1) in zip(points, points[1:]):
        if x <= x1:
            t = (x - x0) / max(1e-9, x1 - x0)
            return y0 + (y1 - y0) * t
    return points[-1][1]


def ridge_mask(
    size: tuple[int, int],
    points: Sequence[tuple[float, float]],
    bottom: float,
) -> Image.Image:
    w, h = size
    polygon = list(points) + [(w + 40, bottom), (w + 40, h), (-40, h), (-40, bottom)]
    return path_mask(size, polygon)


def add_ridge_forest(
    canvas: Image.Image,
    points: Sequence[tuple[float, float]],
    color: tuple[int, int, int, int],
    rng: random.Random,
    scale: int,
    spacing: float,
    h_min: float,
    h_max: float,
    jitter: float,
) -> Image.Image:
    size = canvas.size
    overlay = Image.new("RGBA", size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    x = -rng.uniform(0, spacing)
    while x < size[0] + spacing:
        if rng.random() < 0.78:
            y = profile_y(points, x) + rng.uniform(0.0, 1.2) * scale
            height = rng.uniform(h_min, h_max) * scale
            width = height * rng.uniform(0.27, 0.42)
            lean = rng.uniform(-0.25, 0.25) * width
            top = (x + lean, y - height)
            base_y = y + rng.uniform(0.4, 2.2) * scale
            # Two overlapping triangles give the tiny trees a fir silhouette
            # while keeping the far ridge from looking like a saw blade.
            draw.polygon(
                [
                    top,
                    (x + width * 0.66, y - height * 0.20),
                    (x, base_y),
                    (x - width * 0.66, y - height * 0.20),
                ],
                fill=color,
            )
            draw.polygon(
                [
                    (x + lean * 0.4, y - height * 0.72),
                    (x + width * 0.52, y + height * 0.14),
                    (x - width * 0.52, y + height * 0.14),
                ],
                fill=color,
            )
        x += spacing * rng.uniform(0.55, 1.2)
    overlay = overlay.filter(ImageFilter.GaussianBlur(max(0.2, 0.24 * scale)))
    return Image.alpha_composite(canvas, overlay)


def add_ridge_rim(
    canvas: Image.Image,
    points: Sequence[tuple[float, float]],
    color: RGB,
    opacity: float,
    scale: int,
) -> Image.Image:
    overlay = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    rgba = (*color, clamp8(opacity * 255))
    draw.line(points, fill=rgba, width=max(1, int(round(0.65 * scale))), joint="curve")
    overlay = overlay.filter(ImageFilter.GaussianBlur(0.7 * scale))
    crisp = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    ImageDraw.Draw(crisp).line(
        points, fill=(*color, clamp8(opacity * 150)), width=max(1, scale // 2), joint="curve"
    )
    return Image.alpha_composite(Image.alpha_composite(canvas, overlay), crisp)


def add_mountain_layer(
    canvas: Image.Image,
    rng: random.Random,
    scale: int,
    base: float,
    peaks: Sequence[tuple[float, float, float]],
    top_color: RGB,
    bottom_color: RGB,
    forest_color: tuple[int, int, int, int],
    forest_spacing: float,
    forest_h: tuple[float, float],
    rim_opacity: float,
) -> tuple[Image.Image, list[tuple[float, float]]]:
    w, h = canvas.size
    points = make_ridge_points(w, scale, base, peaks, rng)
    mask = ridge_mask((w, h), points, (WATER_Y + 1) * scale)
    canvas = composite_gradient(
        canvas,
        mask,
        [(0.0, top_color), (1.0, bottom_color)],
        1.0,
    )
    canvas = add_ridge_forest(
        canvas,
        points,
        forest_color,
        rng,
        scale,
        forest_spacing,
        forest_h[0],
        forest_h[1],
        0.7,
    )
    canvas = add_ridge_rim(canvas, points, mix(top_color, (220, 240, 225), 0.45), rim_opacity, scale)  # type: ignore[arg-type]
    return canvas, points


def conifer_mask(
    size: tuple[int, int],
    x: float,
    base: float,
    height: float,
    width: float,
    rng: random.Random,
) -> Image.Image:
    mask = Image.new("L", size, 0)
    draw = ImageDraw.Draw(mask)
    top = base - height
    trunk_top = top + height * 0.13
    trunk_bottom = base + height * 0.02
    trunk_w = max(1.5, width * 0.045)
    draw.polygon(
        [
            (x - trunk_w * 0.72, trunk_top),
            (x + trunk_w * 0.72, trunk_top),
            (x + trunk_w, trunk_bottom),
            (x - trunk_w, trunk_bottom),
        ],
        fill=255,
    )
    tiers = 10
    lean = rng.uniform(-0.022, 0.022) * height
    for i in range(tiers):
        f = i / (tiers - 1)
        y = top + height * (0.10 + 0.79 * f)
        half = width * (0.095 + 0.905 * (f ** 0.83))
        half *= rng.uniform(0.91, 1.09)
        droop = height * rng.uniform(0.030, 0.052)
        asym = rng.uniform(-0.12, 0.12)
        for side in (-1, 1):
            reach = half * (1.0 + asym * side)
            ctrl = (x + lean + side * reach * 0.48, y - height * 0.018)
            tip = (x + lean + side * reach, y + droop)
            under = (x + lean + side * reach * 0.52, y + droop * 0.72)
            points = [
                (x + lean, y - height * 0.038),
                ctrl,
                tip,
                under,
                (x + lean, y + height * 0.012),
            ]
            draw.polygon(points, fill=255)
            # A few fine needle tips stop the silhouette reading as a
            # perfect ornamental Christmas tree.
            for j in range(3):
                t = 0.43 + j * 0.19
                px = x + lean + side * reach * t
                py = y + droop * (0.3 + 0.32 * j)
                draw.line(
                    [(px, py), (px + side * reach * 0.09, py + droop * 0.55)],
                    fill=255,
                    width=max(1, int(round(width * 0.015))),
                )
    # Crown spire and a small central mass to close gaps between tiers.
    draw.polygon(
        [
            (x + lean, top),
            (x + width * 0.055, top + height * 0.31),
            (x - width * 0.055, top + height * 0.31),
        ],
        fill=255,
    )
    return mask


def paint_conifer(
    canvas: Image.Image,
    x: float,
    base: float,
    height: float,
    width: float,
    rng: random.Random,
    top_color: RGB,
    bottom_color: RGB,
    rim_opacity: float,
    light_side: int = 1,
) -> Image.Image:
    mask = conifer_mask(canvas.size, x, base, height, width, rng)
    shadow = Image.new("L", canvas.size, 0)
    shadow.paste(mask, (int(3 * ICON_SS), int(5 * ICON_SS)))
    shadow = shadow.filter(ImageFilter.GaussianBlur(8 * WALL_SS))
    canvas = composite_color(canvas, shadow, (0, 6, 7), 0.34)
    canvas = fill_mask_gradient(canvas, mask, [(0.0, top_color), (1.0, bottom_color)], 1.0)

    edge = mask.filter(ImageFilter.FIND_EDGES)
    side = horizontal_gradient(
        canvas.size,
        [(0.0, (24, 24, 24)), (0.5, (160, 160, 160)), (1.0, (255, 255, 255))]
        if light_side > 0
        else [(0.0, (255, 255, 255)), (0.5, (160, 160, 160)), (1.0, (24, 24, 24))],
    ).convert("L")
    edge = ImageChops.multiply(edge, side).filter(ImageFilter.GaussianBlur(0.8 * WALL_SS))
    canvas = composite_color(canvas, edge, (156, 222, 205), rim_opacity)
    return canvas


def simple_tree(
    canvas: Image.Image,
    x: float,
    base: float,
    height: float,
    width: float,
    color: tuple[int, int, int, int],
    rng: random.Random,
    scale: int,
) -> Image.Image:
    overlay = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    top = (x + rng.uniform(-width * 0.05, width * 0.05), base - height)
    draw.polygon(
        [
            top,
            (x + width * 0.62, base - height * 0.08),
            (x + width * 0.20, base - height * 0.24),
            (x, base),
            (x - width * 0.20, base - height * 0.24),
            (x - width * 0.62, base - height * 0.08),
        ],
        fill=color,
    )
    overlay = overlay.filter(ImageFilter.GaussianBlur(0.2 * scale))
    return Image.alpha_composite(canvas, overlay)


def ripple_displace(image: Image.Image, amplitude: float, period: float) -> Image.Image:
    w, h = image.size
    out = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    for y in range(h):
        shift = int(round(amplitude * math.sin((y / max(1.0, period)) * math.tau)))
        if shift == 0:
            out.paste(image.crop((0, y, w, y + 1)), (0, y))
        elif shift > 0:
            row = image.crop((0, y, w - shift, y + 1))
            out.paste(row, (shift, y))
        else:
            row = image.crop((-shift, y, w, y + 1))
            out.paste(row, (0, y))
    return out


def add_water(
    canvas: Image.Image,
    rng: random.Random,
    scale: int,
) -> Image.Image:
    size = canvas.size
    w, h = size
    horizon = WATER_Y * scale
    # Reflection is made before the water surface replaces the lower canvas,
    # then tinted and screened over the still lake.
    src_top = int((WATER_Y - 116) * scale)
    src = canvas.crop((0, src_top, w, horizon))
    reflection = src.transpose(Image.Transpose.FLIP_TOP_BOTTOM)
    reflection = reflection.filter(ImageFilter.GaussianBlur(1.35 * scale))
    reflection = ripple_displace(reflection, 1.1 * scale, 13.5 * scale)

    water = vertical_gradient(
        size,
        [
            (0.0, (8, 23, 30)),
            (0.60, (24, 58, 63)),
            (0.78, (20, 54, 60)),
            (1.0, (5, 17, 23)),
        ],
    ).convert("RGBA")
    water_mask = Image.new("L", size, 0)
    ImageDraw.Draw(water_mask).rectangle((0, horizon - 1, w, h), fill=255)
    water_mask = water_mask.filter(ImageFilter.GaussianBlur(1.4 * scale))
    canvas = Image.composite(water, canvas, water_mask)

    refl_mask = Image.new("L", (w, reflection.height), 0)
    rp = refl_mask.load()
    for y in range(reflection.height):
        t = 1.0 - y / max(1, reflection.height - 1)
        value = clamp8(255 * (t ** 1.8) * 0.56)
        for x in range(w):
            rp[x, y] = value
    reflection.putalpha(refl_mask)
    canvas.alpha_composite(reflection, (0, horizon))

    # Warm reflected sun and the broken glints around it.
    glow = radial_mask_smooth(
        size,
        (660 * scale, (WATER_Y + 46) * scale),
        (78 * scale, 62 * scale),
        2.1,
    )
    canvas = composite_color(canvas, glow, (245, 221, 172), 0.34)
    core = radial_mask_smooth(
        size,
        (662 * scale, (WATER_Y + 20) * scale),
        (35 * scale, 18 * scale),
        2.5,
    )
    canvas = composite_color(canvas, core, (255, 244, 208), 0.35)

    ripples = Image.new("RGBA", size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(ripples)
    y = horizon + 3 * scale
    while y < h:
        depth = (y - horizon) / max(1, h - horizon)
        line_alpha = int(13 + 24 * (1.0 - depth))
        count = 5 if depth < 0.55 else 3
        for _ in range(count):
            # Short, broken strokes read as ripples. Long horizontal lines
            # read as a rendering seam, especially after the 2x downscale.
            length = rng.uniform(9, 46) * scale * (0.7 + 0.4 * depth)
            x0 = rng.uniform(-40, w)
            tint = (178, 216, 203) if rng.random() < 0.63 else (30, 77, 81)
            draw.line(
                [
                    (x0, y),
                    (x0 + length * 0.5, y + rng.uniform(-1.2, 0.4) * scale),
                    (x0 + length, y + rng.uniform(-0.8, 0.8) * scale),
                ],
                fill=(*tint, line_alpha),
                width=max(1, int(round(0.7 * scale))),
                joint="curve",
            )
        if 255 < y / scale < 332 and rng.random() < 0.30:
            center = (660 + rng.uniform(-40, 40)) * scale
            glint_len = rng.uniform(8, 34) * scale
            draw.line(
                [(center - glint_len * 0.5, y), (center + glint_len * 0.5, y)],
                fill=(255, 235, 190, rng.randrange(32, 78)),
                width=max(1, int(round(0.8 * scale))),
            )
        y += rng.uniform(2.0, 4.6) * scale
    ripples = ripples.filter(ImageFilter.GaussianBlur(0.9 * scale))
    return Image.alpha_composite(canvas, ripples)


def add_banks_and_trees(
    canvas: Image.Image,
    rng: random.Random,
    scale: int,
) -> Image.Image:
    size = canvas.size
    w, h = size
    left_path = []
    left_path.extend(cubic((-40, 300 * scale), (18 * scale, 291 * scale),
                           (75 * scale, 297 * scale), (116 * scale, 317 * scale), 36))
    left_path.extend(cubic((116 * scale, 317 * scale), (143 * scale, 330 * scale),
                           (161 * scale, 346 * scale), (177 * scale, 370 * scale), 22))
    left_path += [(177 * scale, h + 20), (-40, h + 20)]
    right_path = []
    right_path.extend(cubic((w + 40, 296 * scale), (w - 52 * scale, 293 * scale),
                            (w - 98 * scale, 303 * scale), (w - 131 * scale, 326 * scale), 36))
    right_path.extend(cubic((w - 131 * scale, 326 * scale), (w - 151 * scale, 340 * scale),
                            (w - 162 * scale, 350 * scale), (w - 173 * scale, 370 * scale), 22))
    right_path += [(w - 173 * scale, h + 20), (w + 40, h + 20)]
    for points, light in ((left_path, 1), (right_path, -1)):
        mask = path_mask(size, points)
        canvas = composite_gradient(
            canvas,
            mask,
            [(0.0, (17, 56, 52)), (0.55, (7, 30, 29)), (1.0, (2, 12, 14))],
            1.0,
        )
        edge = mask.filter(ImageFilter.FIND_EDGES)
        edge = edge.filter(ImageFilter.GaussianBlur(0.9 * scale))
        canvas = composite_color(canvas, edge, (127, 193, 174), 0.32)

    # Midground firs on the lake edge and a few saplings on the banks.
    for x, base, height, width, alpha in [
        (188, 308, 58, 17, 170),
        (204, 309, 77, 21, 150),
        (228, 306, 44, 13, 140),
        (306, 303, 33, 11, 120),
        (760, 304, 36, 12, 120),
        (792, 308, 58, 18, 150),
        (812, 307, 42, 14, 140),
    ]:
        canvas = simple_tree(
            canvas,
            x * scale,
            base * scale,
            height * scale,
            width * scale,
            (9, 39, 39, alpha),
            rng,
            scale,
        )

    left_trees = [
        (-8, 372, 206, 86, 0.54),
        (34, 368, 178, 70, 0.46),
        (70, 360, 143, 54, 0.38),
        (102, 351, 112, 42, 0.30),
        (128, 339, 82, 31, 0.23),
    ]
    right_trees = [
        (w / scale + 8, 372, 198, 80, 0.50),
        (w / scale - 33, 366, 166, 64, 0.42),
        (w / scale - 66, 357, 128, 48, 0.34),
        (w / scale - 96, 344, 89, 34, 0.25),
    ]
    for px, base, height, width, rim in left_trees:
        canvas = paint_conifer(
            canvas,
            px * scale,
            base * scale,
            height * scale,
            width * scale,
            rng,
            mix((15, 53, 49), (6, 24, 24), 0.5),  # type: ignore[arg-type]
            (3, 15, 16),
            rim,
            1,
        )
    for px, base, height, width, rim in right_trees:
        canvas = paint_conifer(
            canvas,
            px * scale,
            base * scale,
            height * scale,
            width * scale,
            rng,
            mix((13, 48, 47), (5, 22, 23), 0.55),  # type: ignore[arg-type]
            (2, 13, 15),
            rim,
            -1,
        )

    # Grass blades along the two foreground banks.
    blades = Image.new("RGBA", size, (0, 0, 0, 0))
    bd = ImageDraw.Draw(blades)
    for side in (-1, 1):
        for _ in range(38):
            if side < 0:
                x = rng.uniform(0, 165) * scale
                y = rng.uniform(306, 359) * scale
            else:
                x = rng.uniform(800, 960) * scale
                y = rng.uniform(310, 359) * scale
            height = rng.uniform(4, 15) * scale
            bend = rng.uniform(-5, 5) * scale
            bd.line(
                [(x, y), (x + bend * 0.4, y - height * 0.55), (x + bend, y - height)],
                fill=(14, 55, 49, rng.randrange(70, 160)),
                width=max(1, scale // 2),
                joint="curve",
            )
    blades = blades.filter(ImageFilter.GaussianBlur(0.35 * scale))
    return Image.alpha_composite(canvas, blades)


def add_light_shafts(
    canvas: Image.Image,
    scale: int,
) -> Image.Image:
    size = canvas.size
    shafts = Image.new("RGBA", size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(shafts)
    origin = (658 * scale, 185 * scale)
    for x0, x1, alpha in [
        (430, 575, 9),
        (585, 700, 7),
        (710, 840, 5),
    ]:
        draw.polygon(
            [
                (origin[0] - 10 * scale, origin[1]),
                (origin[0] + 14 * scale, origin[1] + 20 * scale),
                (x1 * scale, size[1]),
                (x0 * scale, size[1]),
            ],
            fill=(236, 239, 200, alpha),
        )
    # A visible wedge of light reads as a polygon overlay. Blur far beyond
    # the edge detail so only a directional lift remains.
    shafts = shafts.filter(ImageFilter.GaussianBlur(34 * scale))
    return Image.alpha_composite(canvas, shafts)


def add_atmosphere(canvas: Image.Image, rng: random.Random, scale: int) -> Image.Image:
    size = canvas.size
    w, h = size
    # Floating motes near the sun, kept faint enough to read as pollen.
    motes = Image.new("RGBA", size, (0, 0, 0, 0))
    md = ImageDraw.Draw(motes)
    for _ in range(46):
        # Keep Gaussian samples in scene coordinates. Rounding a 650 px
        # coordinate through the 8-bit helper collapsed every mote onto one
        # vertical column.
        x = max(12.0, min(w / scale - 12.0, rng.gauss(650, 95))) * scale
        y = rng.uniform(44, 230) * scale
        radius = rng.uniform(0.35, 1.15) * scale
        md.ellipse(
            (x - radius, y - radius, x + radius, y + radius),
            fill=(255, 236, 185, rng.randrange(18, 72)),
        )
    motes = motes.filter(ImageFilter.GaussianBlur(0.6 * scale))
    canvas = Image.alpha_composite(canvas, motes)

    vignette = radial_mask_smooth(
        size,
        (w * 0.49, h * 0.47),
        (w * 0.72, h * 0.82),
        1.35,
    )
    vignette = ImageOps.invert(vignette)
    canvas = composite_color(canvas, vignette, (1, 9, 12), 0.33)

    # A barely-there cool wash across the upper air unifies the mountain
    # layers without turning the scene into a flat teal monochrome.
    wash = band_mask(size, 0, 185 * scale, 100 * scale)
    canvas = composite_gradient(
        canvas,
        wash,
        [(0.0, (29, 89, 100)), (1.0, (35, 88, 86))],
        0.055,
    )
    return canvas


def make_wallpaper() -> Image.Image:
    rng = random.Random(SEED ^ 0xA17E)
    scale = WALL_SS
    size = (WALL_W * scale, WALL_H * scale)
    sky = vertical_gradient(
        size,
        [
            (0.0, (5, 17, 25)),
            (0.20, (8, 31, 40)),
            (0.42, (17, 55, 61)),
            (0.57, (51, 96, 99)),
            (0.665, (120, 158, 151)),
            (0.708, (183, 204, 188)),
            (0.728, (112, 151, 146)),
            (0.80, (25, 67, 72)),
            (1.0, (5, 18, 23)),
        ],
    ).convert("RGBA")

    sky = add_glow(sky, (170 * scale, 30 * scale), (350 * scale, 190 * scale), (45, 112, 117), 0.18, 2.4)
    sky = add_glow(sky, (660 * scale, 198 * scale), (245 * scale, 155 * scale), (255, 231, 179), 0.50, 2.0)
    sky = add_glow(sky, (660 * scale, 203 * scale), (72 * scale, 43 * scale), (255, 246, 211), 0.42, 2.2)
    sky = add_glow(sky, (844 * scale, 35 * scale), (265 * scale, 170 * scale), (44, 99, 124), 0.14, 2.1)

    sky = fog_bank(sky, rng, 92 * scale, 143 * scale, (151, 188, 184), 0.075, 30 * scale, (42, 5), 8 * scale)
    sky = fog_bank(sky, rng, 162 * scale, 204 * scale, (178, 204, 191), 0.10, 24 * scale, (52, 7), 9 * scale)

    canvas = sky
    far_points: list[tuple[float, float]] = []
    canvas, far_points = add_mountain_layer(
        canvas,
        rng,
        scale,
        base=241,
        peaks=[
            (0.02, 46, 0.105),
            (0.12, 57, 0.070),
            (0.22, 38, 0.115),
            (0.34, 32, 0.160),
            (0.46, 49, 0.090),
            (0.57, 36, 0.130),
            (0.69, 64, 0.078),
            (0.80, 43, 0.105),
            (0.91, 55, 0.085),
        ],
        top_color=(122, 158, 158),
        bottom_color=(69, 111, 117),
        forest_color=(63, 104, 109, 160),
        forest_spacing=3.2,
        forest_h=(3.2, 11.5),
        rim_opacity=0.17,
    )
    canvas = fog_bank(
        canvas, rng, 196 * scale, 235 * scale, (196, 214, 200), 0.24, 18 * scale, (44, 7), 10 * scale
    )

    mid_points: list[tuple[float, float]] = []
    canvas, mid_points = add_mountain_layer(
        canvas,
        rng,
        scale,
        base=253,
        peaks=[
            (0.03, 30, 0.11),
            (0.15, 31, 0.110),
            (0.27, 45, 0.085),
            (0.39, 23, 0.140),
            (0.52, 31, 0.110),
            (0.64, 22, 0.135),
            (0.76, 43, 0.088),
            (0.88, 28, 0.120),
        ],
        top_color=(60, 107, 108),
        bottom_color=(30, 75, 81),
        forest_color=(24, 66, 72, 195),
        forest_spacing=2.35,
        forest_h=(3.7, 13.5),
        rim_opacity=0.20,
    )
    canvas = fog_bank(
        canvas, rng, 226 * scale, 260 * scale, (187, 209, 196), 0.27, 14 * scale, (46, 7), 9 * scale
    )

    near_points: list[tuple[float, float]] = []
    canvas, near_points = add_mountain_layer(
        canvas,
        rng,
        scale,
        base=265,
        peaks=[
            (0.00, 23, 0.11),
            (0.12, 17, 0.10),
            (0.24, 26, 0.080),
            (0.35, 15, 0.120),
            (0.64, 14, 0.130),
            (0.78, 27, 0.082),
            (0.90, 18, 0.100),
        ],
        top_color=(27, 68, 68),
        bottom_color=(11, 41, 46),
        forest_color=(8, 39, 43, 218),
        forest_spacing=1.75,
        forest_h=(4.0, 14.5),
        rim_opacity=0.24,
    )

    canvas = add_water(canvas, rng, scale)
    canvas = add_banks_and_trees(canvas, rng, scale)
    canvas = add_light_shafts(canvas, scale)

    # The lake-facing mist is placed after the foreground so roots fade into
    # the water rather than sitting on top of it like pasted silhouettes.
    canvas = fog_bank(
        canvas, rng, 232 * scale, 272 * scale, (206, 222, 205), 0.28, 17 * scale, (60, 8), 8 * scale
    )
    canvas = fog_bank(
        canvas, rng, 276 * scale, 316 * scale, (166, 198, 189), 0.12, 14 * scale, (48, 7), 12 * scale
    )
    canvas = add_atmosphere(canvas, rng, scale)

    final = canvas.convert("RGB").resize((WALL_W, WALL_H), Image.Resampling.LANCZOS)
    # Ordered dither protects the 8-bit sky from visible banding after the
    # smooth gradients are reduced to a 360 px strip.
    bayer = [[-1, 1, 0, 1], [1, 0, 1, 0], [0, 1, -1, 1], [1, 0, 1, 0]]
    px = final.load()
    for y in range(WALL_H):
        row = bayer[y & 3]
        for x in range(WALL_W):
            offset = row[x & 3]
            r, g, b = px[x, y]
            px[x, y] = (
                max(0, min(255, r + offset)),
                max(0, min(255, g + offset)),
                max(0, min(255, b + offset)),
            )
    return final


# ---------------------------------------------------------------------------
# Icons
# ---------------------------------------------------------------------------


def icon_canvas() -> Image.Image:
    return Image.new("RGBA", (ICON_SIZE * ICON_SS, ICON_SIZE * ICON_SS), (0, 0, 0, 0))


def p(v: float) -> float:
    return v * ICON_SS


def icon_safe_mask() -> Image.Image:
    mask = Image.new("L", (ICON_SIZE * ICON_SS, ICON_SIZE * ICON_SS), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [p(ICON_BORDER), p(ICON_BORDER), p(ICON_SIZE - ICON_BORDER), p(ICON_SIZE - ICON_BORDER)],
        radius=p(8),
        fill=255,
    )
    return mask


def icon_soft_glow(
    canvas: Image.Image,
    center: tuple[float, float],
    radii: tuple[float, float],
    color: RGB,
    opacity: float,
) -> Image.Image:
    # Keep the original icon glow mapping byte-for-byte. The wall's radial
    # mask has a different edge fix; applying it here would silently change
    # the already-approved Dock pixels.
    mask = radial_mask(
        canvas.size,
        (p(center[0]), p(center[1])),
        (p(radii[0]), p(radii[1])),
        2.0,
    )
    return composite_color(canvas, mask, color, opacity)


def icon_stroke(
    canvas: Image.Image,
    path: Sequence[tuple[float, float]],
    width: float,
    stops: Sequence[tuple[float, RGB]],
    opacity: float = 1.0,
    caps: bool = True,
) -> Image.Image:
    scaled = [(p(x), p(y)) for x, y in path]
    mask = stroke_mask(canvas.size, scaled, p(width), caps)
    return fill_mask_gradient(canvas, mask, stops, opacity)


def icon_fill(
    canvas: Image.Image,
    path: Sequence[tuple[float, float]],
    stops: Sequence[tuple[float, RGB]],
    opacity: float = 1.0,
) -> Image.Image:
    scaled = [(p(x), p(y)) for x, y in path]
    mask = path_mask(canvas.size, scaled)
    return fill_mask_gradient(canvas, mask, stops, opacity)


def icon_outline(
    canvas: Image.Image,
    path: Sequence[tuple[float, float]],
    width: float,
    color: RGB,
    opacity: float,
) -> Image.Image:
    scaled = [(p(x), p(y)) for x, y in path]
    mask = stroke_mask(canvas.size, scaled, p(width), True)
    shift = max(1, int(round(p(width))))
    edge = ImageChops.subtract(mask, ImageChops.offset(mask, shift, 0))
    edge = ImageChops.lighter(edge, ImageChops.subtract(mask, ImageChops.offset(mask, 0, shift)))
    return composite_color(canvas, edge, color, opacity)


def icon_finish(canvas: Image.Image) -> Image.Image:
    safe = icon_safe_mask()
    alpha = ImageChops.multiply(canvas.getchannel("A"), safe)
    canvas = canvas.copy()
    canvas.putalpha(alpha)
    return premultiply_and_downsample(canvas)


def draw_edge() -> Image.Image:
    c = icon_canvas()
    c = icon_soft_glow(c, (68, 63), (57, 55), (10, 73, 214), 0.40)
    c = icon_soft_glow(c, (43, 40), (37, 40), (52, 223, 235), 0.15)

    # Two cubic centerline segments form a broad, curling wave ribbon. A
    # variable width and rounded tips keep the silhouette organic at 32 px.
    center: list[tuple[float, float]] = []
    center.extend(cubic((18, 104), (18, 62), (39, 31), (70, 27), 70))
    center.extend(cubic((70, 27), (92, 24), (108, 37), (107, 51), 50))
    center.extend(cubic((107, 51), (106, 62), (94, 69), (82, 64), 38))

    left: list[tuple[float, float]] = []
    right: list[tuple[float, float]] = []
    total = len(center)
    for i, (x, y) in enumerate(center):
        t = i / max(1, total - 1)
        # Width: slim root, generous belly, fast taper into the curl.
        if t < 0.22:
            width = 10.0 + 8.0 * (t / 0.22)
        elif t < 0.66:
            width = 18.0 + 5.5 * math.sin((t - 0.22) / 0.44 * math.pi)
        elif t < 0.86:
            width = 18.0 - 9.5 * ((t - 0.66) / 0.20)
        else:
            width = max(2.2, 8.5 - 6.3 * ((t - 0.86) / 0.14))
        j = min(total - 1, i + 1)
        dx = center[j][0] - center[max(0, i - 1)][0]
        dy = center[j][1] - center[max(0, i - 1)][1]
        length = math.hypot(dx, dy) or 1.0
        nx, ny = -dy / length, dx / length
        left.append((x + nx * width * 0.5, y + ny * width * 0.5))
        right.append((x - nx * width * 0.5, y - ny * width * 0.5))
    ribbon = left + list(reversed(right))
    mask = path_mask(c.size, [(p(x), p(y)) for x, y in ribbon])

    c = drop_shadow(c, mask, (int(p(0)), int(p(5))), p(4), 0.30)
    c = fill_mask_gradient(
        c,
        mask,
        [
            (0.0, (43, 237, 244)),
            (0.40, (25, 174, 255)),
            (0.74, (16, 91, 247)),
            (1.0, (12, 53, 183)),
        ],
        1.0,
    )
    # Luminous lower inner edge and a cooler upper bevel.
    inner = stroke_mask(c.size, [(p(x), p(y)) for x, y in center[18:-14]], p(2.4), True)
    c = composite_color(c, inner, (155, 255, 247), 0.50)
    crest = stroke_mask(c.size, [(p(x), p(y)) for x, y in center[:22]], p(3.0), True)
    c = composite_color(c, crest, (204, 255, 248), 0.58)

    # Foam carries the eye through the curl.
    c = icon_stroke(
        c,
        cubic((24, 105), (43, 112), (68, 105), (91, 89)),
        4.2,
        [(0.0, (143, 255, 247)), (1.0, (41, 223, 255))],
        0.82,
    )
    for x, y, r, a in [(83, 49, 1.8, 0.7), (93, 42, 1.2, 0.5), (74, 38, 1.0, 0.45)]:
        dot = Image.new("L", c.size, 0)
        ImageDraw.Draw(dot).ellipse(
            [p(x - r), p(y - r), p(x + r), p(y + r)], fill=255
        )
        c = composite_color(c, dot, (221, 255, 252), a)
    return icon_finish(c)


def draw_chrome() -> Image.Image:
    c = icon_canvas()
    c = icon_soft_glow(c, (64, 64), (54, 54), (35, 115, 220), 0.18)
    c = icon_soft_glow(c, (52, 44), (40, 40), (255, 113, 86), 0.10)

    # Rounded triangular prism. The three facets use the familiar red / gold /
    # green browser triad but the geometry and glass treatment are original.
    outer = rounded_polygon([(64, 12), (116, 100), (12, 100)], 13.0, 9)
    outer_mask = path_mask(c.size, [(p(x), p(y)) for x, y in outer])
    c = drop_shadow(c, outer_mask, (0, int(p(6))), p(6), 0.34)

    # Dark glass base, then coloured kites inset by six pixels.
    c = fill_mask_gradient(
        c,
        outer_mask,
        [(0.0, (21, 43, 56)), (0.55, (14, 29, 42)), (1.0, (6, 17, 28))],
        1.0,
    )
    inset = rounded_polygon([(64, 18), (110, 95), (18, 95)], 10.0, 8)
    inset_mask = path_mask(c.size, [(p(x), p(y)) for x, y in inset])
    c = composite_color(c, inset_mask, (10, 26, 40), 0.56)

    center = (64, 69)
    facets = [
        (
            [center, (64, 18), (18, 95)],
            [(0.0, (255, 118, 104)), (0.5, (255, 69, 83)), (1.0, (198, 35, 82))],
        ),
        (
            [center, (64, 18), (110, 95)],
            [(0.0, (255, 228, 126)), (0.45, (255, 183, 54)), (1.0, (227, 126, 28))],
        ),
        (
            [center, (18, 95), (110, 95)],
            [(0.0, (67, 224, 176)), (0.55, (34, 187, 132)), (1.0, (12, 132, 105))],
        ),
    ]
    for points, stops in facets:
        # Facet path is clipped to the rounded prism by drawing through a mask
        # that already respects the outer silhouette.
        facet = path_mask(c.size, [(p(x), p(y)) for x, y in points])
        facet = ImageChops.multiply(facet, inset_mask)
        c = fill_mask_gradient(c, facet, stops, 1.0)
        edge = facet.filter(ImageFilter.FIND_EDGES).filter(ImageFilter.GaussianBlur(p(0.4)))
        c = composite_color(c, edge, (255, 249, 226), 0.18)

    # Thin light seams between the three faces.
    for end in [(64, 20), (18, 94), (110, 94)]:
        c = icon_stroke(
            c,
            [center, end],
            1.15,
            [(0.0, (255, 255, 255)), (1.0, (192, 244, 255))],
            0.33,
            caps=False,
        )
    # Bright prism rim.
    c = icon_outline(
        c,
        outer,
        2.3,
        (187, 246, 255),
        0.82,
    )
    c = icon_outline(c, inset, 1.0, (255, 255, 255), 0.20)

    # Slanted glass sheen, clipped by the outer silhouette.
    sheen = Image.new("RGBA", c.size, (0, 0, 0, 0))
    sd = ImageDraw.Draw(sheen)
    sd.polygon(
        [
            (p(31), p(60)),
            (p(58), p(25)),
            (p(70), p(25)),
            (p(43), p(60)),
        ],
        fill=(232, 255, 255, 52),
    )
    sheen.putalpha(ImageChops.multiply(sheen.getchannel("A"), outer_mask))
    sheen = sheen.filter(ImageFilter.GaussianBlur(p(2.0)))
    c = Image.alpha_composite(c, sheen)

    spark = Image.new("L", c.size, 0)
    ImageDraw.Draw(spark).ellipse(
        [p(70), p(28), p(77), p(35)], fill=255
    )
    spark = spark.filter(ImageFilter.GaussianBlur(p(0.5)))
    c = composite_color(c, spark, (255, 255, 247), 0.48)
    return icon_finish(c)


def draw_firefox() -> Image.Image:
    c = icon_canvas()
    c = icon_soft_glow(c, (66, 72), (55, 55), (236, 48, 35), 0.28)
    c = icon_soft_glow(c, (58, 48), (38, 45), (255, 169, 55), 0.16)

    outer = [
        (64, 10),
        (58, 27),
        (48, 36),
        (42, 47),
        (46, 72),
        (38, 87),
        (44, 101),
        (57, 111),
        (56, 93),
        (62, 78),
        (69, 94),
        (67, 111),
        (79, 108),
        (92, 98),
        (101, 84),
        (106, 67),
        (105, 50),
        (94, 35),
        (83, 21),
        (79, 37),
        (70, 47),
        (64, 30),
    ]
    outer_path = []
    for i in range(len(outer)):
        a = outer[i]
        b = outer[(i + 1) % len(outer)]
        outer_path.extend(cubic(
            (a[0], a[1]),
            (a[0] * 0.72 + b[0] * 0.28, a[1] * 0.72 + b[1] * 0.28),
            (a[0] * 0.28 + b[0] * 0.72, a[1] * 0.28 + b[1] * 0.72),
            (b[0], b[1]),
            5,
        ))
    outer_path += [(64, 10)]
    outer_mask = path_mask(c.size, [(p(x), p(y)) for x, y in outer_path])
    c = drop_shadow(c, outer_mask, (0, int(p(5))), p(5), 0.34)
    c = fill_mask_gradient(
        c,
        outer_mask,
        [
            (0.0, (255, 206, 94)),
            (0.20, (255, 117, 44)),
            (0.55, (255, 70, 46)),
            (0.82, (223, 35, 81)),
            (1.0, (121, 26, 116)),
        ],
        1.0,
    )

    # Lower ember tongue, then the gold inner flame and pale hot core.
    inner = [
        (64, 35),
        (57, 50),
        (52, 61),
        (56, 76),
        (64, 85),
        (72, 76),
        (79, 62),
        (75, 49),
    ]
    inner_path = []
    for i in range(len(inner)):
        a = inner[i]
        b = inner[(i + 1) % len(inner)]
        inner_path.extend(quad(a, ((a[0] + b[0]) / 2, min(a[1], b[1]) - 2.5), b, 7))
    inner_mask = path_mask(c.size, [(p(x), p(y)) for x, y in inner_path])
    c = fill_mask_gradient(
        c,
        inner_mask,
        [(0.0, (255, 250, 174)), (0.45, (255, 205, 59)), (1.0, (255, 111, 37))],
        1.0,
    )
    core = path_mask(
        c.size,
        [
            (p(64), p(52)),
            (p(59), p(66)),
            (p(62), p(78)),
            (p(67), p(85)),
            (p(71), p(72)),
            (p(70), p(59)),
        ],
    )
    c = composite_color(c, core.filter(ImageFilter.GaussianBlur(p(1.0))), (255, 255, 212), 0.72)

    # Violet-blue undercurl is the second signature colour in the palette.
    under = cubic((28, 91), (35, 114), (67, 120), (95, 102))
    c = icon_stroke(
        c,
        under,
        4.3,
        [(0.0, (87, 84, 255)), (0.55, (105, 53, 211)), (1.0, (220, 47, 135))],
        0.68,
    )
    c = icon_stroke(
        c,
        cubic((36, 99), (48, 109), (63, 110), (77, 103)),
        1.7,
        [(0.0, (145, 239, 255)), (1.0, (91, 91, 255))],
        0.50,
    )

    # High flame tongue and two embers.
    c = icon_stroke(
        c,
        cubic((72, 51), (84, 36), (87, 53), (89, 65)),
        2.1,
        [(0.0, (255, 235, 133)), (1.0, (255, 132, 45))],
        0.75,
    )
    for x, y, r, a in [(91, 32, 2.2, 0.62), (102, 47, 1.2, 0.45), (35, 61, 1.1, 0.35)]:
        m = Image.new("L", c.size, 0)
        ImageDraw.Draw(m).ellipse([p(x - r), p(y - r), p(x + r), p(y + r)], fill=255)
        c = composite_color(c, m.filter(ImageFilter.GaussianBlur(p(0.25))), (255, 229, 134), a)
    return icon_finish(c)


def draw_wifi() -> Image.Image:
    c = icon_canvas()
    c = icon_soft_glow(c, (64, 66), (51, 50), (0, 158, 255), 0.23)
    cx, cy = 64.0, 95.0
    for radius, width, alpha in [(24.0, 6.0, 0.94), (43.0, 7.0, 0.96), (62.0, 7.8, 0.92)]:
        start, end = 220.0, 320.0
        pts = []
        for i in range(36):
            a = math.radians(start + (end - start) * i / 35)
            pts.append((cx + radius * math.cos(a), cy + radius * math.sin(a)))
        c = icon_stroke(
            c,
            pts,
            width,
            [(0.0, (57, 239, 255)), (0.48, (27, 180, 255)), (1.0, (19, 99, 245))],
            alpha,
        )
        # A slim upper bevel gives the arcs a glassy, system-icon finish.
        c = icon_stroke(
            c,
            [(x, y + 1.0) for x, y in pts],
            1.25,
            [(0.0, (235, 255, 255)), (1.0, (113, 255, 242))],
            alpha * 0.38,
        )
    dot = Image.new("L", c.size, 0)
    ImageDraw.Draw(dot).ellipse([p(56.5), p(87.5), p(71.5), p(102.5)], fill=255)
    c = fill_mask_gradient(
        c,
        dot,
        [(0.0, (115, 255, 245)), (0.35, (39, 218, 255)), (1.0, (15, 94, 243))],
        1.0,
    )
    shine = Image.new("L", c.size, 0)
    ImageDraw.Draw(shine).ellipse([p(59), p(90), p(64), p(95)], fill=255)
    c = composite_color(c, shine.filter(ImageFilter.GaussianBlur(p(1.0))), (255, 255, 255), 0.50)
    return icon_finish(c)


def draw_bluetooth() -> Image.Image:
    c = icon_canvas()
    c = icon_soft_glow(c, (64, 65), (47, 56), (40, 102, 255), 0.30)
    path_top = [(48, 18), (94, 43), (48, 67)]
    path_bottom = [(48, 110), (94, 85), (48, 61)]
    spine = [(48, 19), (48, 109)]
    for pts, width in [(spine, 8.2), (path_top, 8.2), (path_bottom, 8.2)]:
        c = icon_stroke(
            c,
            pts,
            width,
            [(0.0, (103, 239, 255)), (0.44, (51, 142, 255)), (1.0, (90, 78, 255))],
            0.98,
        )
    # Inner light follows the same rune but is clipped by a narrow counterline.
    for pts in [spine, path_top, path_bottom]:
        c = icon_stroke(
            c,
            [(x - 1.1, y - 0.8) for x, y in pts],
            2.1,
            [(0.0, (232, 255, 255)), (1.0, (149, 211, 255))],
            0.46,
        )
    for x, y in [(48, 18), (94, 43), (48, 67), (94, 85), (48, 110)]:
        dot = Image.new("L", c.size, 0)
        ImageDraw.Draw(dot).ellipse([p(x - 2.1), p(y - 2.1), p(x + 2.1), p(y + 2.1)], fill=255)
        c = composite_color(c, dot, (206, 248, 255), 0.34)
    return icon_finish(c)


def draw_weather() -> Image.Image:
    c = icon_canvas()
    c = icon_soft_glow(c, (78, 57), (51, 47), (255, 184, 77), 0.25)
    sun = Image.new("L", c.size, 0)
    ImageDraw.Draw(sun).ellipse([p(68), p(20), p(102), p(54)], fill=255)
    c = fill_mask_gradient(
        c,
        sun,
        [(0.0, (255, 248, 190)), (0.48, (255, 209, 91)), (1.0, (255, 143, 48))],
        1.0,
    )
    rays = Image.new("RGBA", c.size, (0, 0, 0, 0))
    rd = ImageDraw.Draw(rays)
    for angle in range(0, 360, 45):
        a = math.radians(angle)
        r0, r1 = 25.0, 32.0
        x0, y0 = 85 + math.cos(a) * r0, 37 + math.sin(a) * r0
        x1, y1 = 85 + math.cos(a) * r1, 37 + math.sin(a) * r1
        rd.line([(p(x0), p(y0)), (p(x1), p(y1))], fill=(255, 213, 109, 158), width=int(p(2.3)))
    rays = rays.filter(ImageFilter.GaussianBlur(p(0.5)))
    c = Image.alpha_composite(c, rays)

    cloud_shadow = Image.new("L", c.size, 0)
    cs = ImageDraw.Draw(cloud_shadow)
    for box in [(22, 65, 70, 101), (38, 54, 88, 98), (62, 50, 100, 94), (82, 64, 110, 99)]:
        cs.ellipse([p(box[0]), p(box[1]), p(box[2]), p(box[3])], fill=255)
    cs.rounded_rectangle([p(26), p(73), p(106), p(99)], radius=p(13), fill=255)
    cloud_shadow = cloud_shadow.filter(ImageFilter.GaussianBlur(p(3.4)))
    shadow_shift = Image.new("L", c.size, 0)
    shadow_shift.paste(cloud_shadow, (int(p(1.5)), int(p(4.0))))
    c = composite_color(c, shadow_shift, (24, 73, 92), 0.30)

    cloud = Image.new("L", c.size, 0)
    cd = ImageDraw.Draw(cloud)
    for box in [(22, 65, 70, 101), (38, 54, 88, 98), (62, 50, 100, 94), (82, 64, 110, 99)]:
        cd.ellipse([p(box[0]), p(box[1]), p(box[2]), p(box[3])], fill=255)
    cd.rounded_rectangle([p(26), p(73), p(106), p(99)], radius=p(13), fill=255)
    c = fill_mask_gradient(
        c,
        cloud,
        [(0.0, (255, 255, 255)), (0.40, (235, 250, 250)), (0.78, (191, 223, 232)), (1.0, (150, 192, 209))],
        1.0,
    )
    cloud_edge = cloud.filter(ImageFilter.FIND_EDGES).filter(ImageFilter.GaussianBlur(p(0.35)))
    c = composite_color(c, cloud_edge, (255, 255, 248), 0.45)
    # Warm bounce on the sun-facing right shoulder of the cloud.
    warm = band_mask(c.size, p(58), p(93), p(10))
    warm = ImageChops.multiply(warm, cloud)
    warm = ImageChops.multiply(
        warm,
        horizontal_gradient(c.size, [(0.0, (0, 0, 0)), (0.65, (90, 90, 90)), (1.0, (255, 255, 255))]).convert("L"),
    )
    c = composite_color(c, warm, (255, 207, 122), 0.20)

    # Three rain drops keep the icon a weather glyph rather than a sunny-day
    # badge; their tips stop above the ten-pixel safety border.
    for x, y, h in [(49, 104, 10), (67, 107, 8), (85, 103, 11)]:
        drop = path_mask(
            c.size,
            [
                (p(x), p(y - h)),
                (p(x + 3.2), p(y - h * 0.25)),
                (p(x + 2.1), p(y + 2.2)),
                (p(x), p(y + 3.0)),
                (p(x - 2.1), p(y + 2.2)),
                (p(x - 3.2), p(y - h * 0.25)),
            ],
        )
        c = fill_mask_gradient(
            c,
            drop,
            [(0.0, (117, 250, 255)), (0.55, (36, 190, 255)), (1.0, (21, 104, 235))],
            0.92,
        )
    return icon_finish(c)


def draw_center() -> Image.Image:
    """Two wide slider tracks with oversized knobs.

    At 48 px the centre glyph has one job: read as a control centre without
    turning into four miniature instruments. So there are exactly two strong
    pale tracks on a dark glass plate, one knob left and one knob right.
    """
    c = icon_canvas()
    c = icon_soft_glow(c, (64, 62), (56, 54), (38, 206, 191), 0.20)

    panel = rounded_polygon([(15, 15), (113, 15), (113, 113), (15, 113)], 25.0, 12)
    mask = path_mask(c.size, [(p(x), p(y)) for x, y in panel])
    c = drop_shadow(c, mask, (0, int(p(7))), p(8), 0.42)
    c = fill_mask_gradient(
        c,
        mask,
        [(0.0, (31, 78, 90)), (0.38, (17, 49, 62)), (0.76, (8, 30, 41)), (1.0, (4, 19, 29))],
        0.96,
    )

    # A single broad sheen, not a grid, so the plate stays quiet behind the
    # two controls.
    inner = rounded_polygon([(20, 20), (108, 20), (108, 108), (20, 108)], 21.0, 9)
    inner_mask = path_mask(c.size, [(p(x), p(y)) for x, y in inner])
    # Low-contrast vertical lift on the left half. A diagonal polygon here
    # leaves a visible straight edge across the plate at 48 px.
    sheen_mask = ImageChops.multiply(
        horizontal_gradient(
            c.size,
            [(0.0, (255, 255, 255)), (0.42, (150, 150, 150)), (0.75, (0, 0, 0))],
        ).convert("L"),
        mask,
    )
    c = composite_color(c, sheen_mask.filter(ImageFilter.GaussianBlur(p(5.0))), (198, 255, 244), 0.15)
    c = icon_outline(c, panel, 3.0, (204, 255, 240), 0.92)
    c = icon_outline(c, inner, 0.9, (218, 255, 247), 0.12)

    def slider(cy: float, knob_x: float) -> None:
        nonlocal c
        left, right = 23.0, 105.0
        half = 9.8
        track = rounded_polygon(
            [(left, cy - half), (right, cy - half), (right, cy + half), (left, cy + half)],
            half,
            8,
        )
        track_mask = path_mask(c.size, [(p(x), p(y)) for x, y in track])

        # Dark seat and a mint drop shadow make the light rail pop on teal.
        seat = Image.new("L", c.size, 0)
        seat.paste(track_mask, (0, int(p(2.2))))
        c = composite_color(c, seat.filter(ImageFilter.GaussianBlur(p(2.6))), (0, 12, 15), 0.46)
        c = composite_color(c, track_mask.filter(ImageFilter.GaussianBlur(p(4.0))), (89, 255, 226), 0.16)

        # The rail itself is a large white-to-mint bar. Keep it at full opacity
        # in the middle; the softened ends avoid a cut-off rectangle look.
        c = fill_mask_gradient(
            c,
            track_mask,
            [(0.0, (232, 255, 244)), (0.44, (205, 248, 231)), (1.0, (150, 228, 202))],
            1.0,
        )
        # Thin top light along the rail.
        rail_glint = Image.new("L", c.size, 0)
        ImageDraw.Draw(rail_glint).rounded_rectangle(
            [p(left + 3), p(cy - half + 1.2), p(right - 3), p(cy - half + 3.5)],
            radius=p(1.2),
            fill=255,
        )
        rail_glint = ImageChops.multiply(rail_glint, track_mask)
        c = composite_color(c, rail_glint, (255, 255, 255), 0.74)

        # Oversized knob: mint halo, dark separation ring, white glass cap.
        radius = 12.6
        halo = Image.new("L", c.size, 0)
        ImageDraw.Draw(halo).ellipse(
            [p(knob_x - 18), p(cy - 18), p(knob_x + 18), p(cy + 18)], fill=255
        )
        c = composite_color(c, halo.filter(ImageFilter.GaussianBlur(p(5.2))), (137, 255, 226), 0.36)

        ring = Image.new("L", c.size, 0)
        ImageDraw.Draw(ring).ellipse(
            [p(knob_x - radius - 1.5), p(cy - radius - 1.5),
             p(knob_x + radius + 1.5), p(cy + radius + 1.5)],
            fill=255,
        )
        c = composite_color(c, ring.filter(ImageFilter.GaussianBlur(p(1.2))), (4, 30, 36), 0.88)

        cap = Image.new("L", c.size, 0)
        ImageDraw.Draw(cap).ellipse(
            [p(knob_x - radius), p(cy - radius), p(knob_x + radius), p(cy + radius)],
            fill=255,
        )
        c = fill_mask_gradient(
            c,
            cap,
            [(0.0, (255, 255, 255)), (0.44, (252, 255, 254)), (0.80, (230, 255, 246)), (1.0, (166, 244, 219))],
            1.0,
        )
        gloss = Image.new("L", c.size, 0)
        ImageDraw.Draw(gloss).ellipse(
            [p(knob_x - 7.6), p(cy - 8.6), p(knob_x + 3.0), p(cy - 2.0)], fill=255
        )
        c = composite_color(c, gloss.filter(ImageFilter.GaussianBlur(p(1.4))), (255, 255, 255), 0.70)
        # A restrained mint crescent on the lower-right keeps the cap glassy.
        crescent = Image.new("L", c.size, 0)
        ImageDraw.Draw(crescent).arc(
            [p(knob_x - radius + 1), p(cy - radius + 1), p(knob_x + radius - 1), p(cy + radius - 1)],
            18,
            138,
            fill=255,
            width=int(p(1.5)),
        )
        c = composite_color(c, crescent.filter(ImageFilter.GaussianBlur(p(0.5))), (36, 183, 160), 0.30)

    slider(45.0, 44.0)
    slider(83.0, 84.0)
    return icon_finish(c)


# ---------------------------------------------------------------------------
# Verification / preview
# ---------------------------------------------------------------------------


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def alpha_bbox(image: Image.Image) -> tuple[int, int, int, int] | None:
    alpha = image.getchannel("A")
    return alpha.point(lambda v: 255 if v else 0).getbbox()


def verify_bytes(data: bytes, name: str) -> dict[str, object]:
    if name == "wall.bgr":
        if len(data) != WALL_W * WALL_H * 3:
            raise AssertionError(f"{name}: expected {WALL_W * WALL_H * 3} bytes, got {len(data)}")
        image = bgr_bytes_to_rgb(data)
        if image.size != (WALL_W, WALL_H):
            raise AssertionError(f"{name}: wrong dimensions {image.size}")
        return {
            "name": name,
            "bytes": len(data),
            "sha256": sha256(data),
            "size": image.size,
            "bbox": None,
        }

    icon_name = name[:-5] if name.endswith(".bgra") else name
    if icon_name not in ICON_NAMES:
        raise AssertionError(f"unknown icon {name}")
    expected = ICON_SIZE * ICON_SIZE * 4
    if len(data) != expected:
        raise AssertionError(f"{name}: expected {expected} bytes, got {len(data)}")
    image = bgra_bytes_to_premultiplied(data)
    if image.size != (ICON_SIZE, ICON_SIZE):
        raise AssertionError(f"{name}: wrong dimensions {image.size}")
    bbox = alpha_bbox(image)
    if bbox is None:
        raise AssertionError(f"{name}: no visible pixels")
    if bbox[0] < ICON_BORDER or bbox[1] < ICON_BORDER or bbox[2] > ICON_SIZE - ICON_BORDER or bbox[3] > ICON_SIZE - ICON_BORDER:
        raise AssertionError(f"{name}: artwork breaks the {ICON_BORDER}px transparent border: {bbox}")
    px = image.load()
    max_alpha = 0
    transparent_colored = 0
    premult_violations = 0
    alpha_sum = 0
    for y in range(ICON_SIZE):
        for x in range(ICON_SIZE):
            r, g, b, a = px[x, y]
            if a == 0:
                if r or g or b:
                    transparent_colored += 1
            elif r > a or g > a or b > a:
                premult_violations += 1
            max_alpha = max(max_alpha, a)
            alpha_sum += a
    if transparent_colored:
        raise AssertionError(f"{name}: {transparent_colored} transparent pixels carry RGB")
    if premult_violations:
        raise AssertionError(f"{name}: {premult_violations} pixels violate premultiplication")
    if max_alpha < 240:
        raise AssertionError(f"{name}: maximum alpha {max_alpha} is too low")
    coverage = alpha_sum / (255.0 * ICON_SIZE * ICON_SIZE)
    if coverage < 0.10:
        raise AssertionError(f"{name}: unexpectedly sparse alpha coverage {coverage:.3f}")
    if icon_name == "center":
        # Two wide rails must survive 48 px. Measure the two brightest
        # horizontal bands directly instead of relying on visual review.
        bands = []
        for y in range(ICON_BORDER, ICON_SIZE - ICON_BORDER):
            count = 0
            for x in range(ICON_BORDER, ICON_SIZE - ICON_BORDER):
                r, g, b, a = px[x, y]
                if a >= 200 and r >= 200 and g >= 225 and b >= 200:
                    count += 1
            bands.append((count, y))
        bands.sort(reverse=True)
        selected = []
        for count, y in bands:
            if count < 40:
                break
            if all(abs(y - known) > 8 for known in selected):
                selected.append(y)
        if len(selected) < 2:
            raise AssertionError(f"{name}: expected two wide bright rails, found bands at {selected}")
        # The actual Dock uses the 128 px asset at roughly 48-50 DIP. Check
        # that downsample directly, because the plate reads darker and the
        # rails thinner after Lanczos averaging.
        small = image.resize((48, 48), Image.Resampling.LANCZOS)
        sp = small.load()
        rows = []
        for y in range(8, 40):
            count = sum(
                1
                for x in range(8, 40)
                if sp[x, y][3] >= 180 and sp[x, y][0] >= 150 and sp[x, y][1] >= 190
            )
            rows.append((count, y))
        rows.sort(reverse=True)
        picks: list[int] = []
        for count, y in rows:
            if count < 14:
                break
            if all(abs(y - known) > 6 for known in picks):
                picks.append(y)
            if len(picks) == 2:
                break
        if len(picks) < 2:
            raise AssertionError(f"{name}: rails fail the 48 px readability check: {picks}")
    return {
        "name": name,
        "bytes": len(data),
        "sha256": sha256(data),
        "size": image.size,
        "bbox": bbox,
        "max_alpha": max_alpha,
        "coverage": coverage,
    }


def verify_directory(out_dir: Path) -> list[dict[str, object]]:
    reports = []
    for name in ("wall.bgr",) + tuple(f"{n}.bgra" for n in ICON_NAMES):
        path = out_dir / name
        if not path.exists():
            raise AssertionError(f"missing {path}")
        reports.append(verify_bytes(path.read_bytes(), name))
    return reports


def load_font(size: int, bold: bool = False) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = []
    if bold:
        candidates += [
            Path("C:/Windows/Fonts/seguisb.ttf"),
            Path("C:/Windows/Fonts/segoeuib.ttf"),
        ]
    candidates += [
        Path("C:/Windows/Fonts/segoeui.ttf"),
        Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        Path("/System/Library/Fonts/Supplemental/Arial.ttf"),
    ]
    for candidate in candidates:
        if candidate.exists():
            try:
                return ImageFont.truetype(str(candidate), size)
            except OSError:
                pass
    try:
        return ImageFont.load_default(size=size)
    except TypeError:
        return ImageFont.load_default()


def draw_checker(
    size: tuple[int, int],
    cell: int,
    dark: RGB,
    light: RGB,
) -> Image.Image:
    w, h = size
    image = Image.new("RGB", size, dark)
    draw = ImageDraw.Draw(image)
    for y in range(0, h, cell):
        for x in range(0, w, cell):
            if ((x // cell) + (y // cell)) & 1:
                draw.rectangle((x, y, min(w, x + cell) - 1, min(h, y + cell) - 1), fill=light)
    return image


def make_preview(out_dir: Path) -> Image.Image:
    wall_data = (out_dir / "wall.bgr").read_bytes()
    wall = bgr_bytes_to_rgb(wall_data)
    icons: dict[str, Image.Image] = {
        name: unpremultiply(bgra_bytes_to_premultiplied((out_dir / f"{name}.bgra").read_bytes()))
        for name in ICON_NAMES
    }

    width, height = 1600, 1060
    bg = vertical_gradient(
        (width, height),
        [(0.0, (5, 16, 23)), (0.46, (9, 29, 37)), (1.0, (4, 12, 18))],
    ).convert("RGBA")
    canvas = bg
    draw = ImageDraw.Draw(canvas)
    title_font = load_font(31, bold=True)
    small_font = load_font(17)
    label_font = load_font(17, bold=True)
    micro_font = load_font(14)

    draw.text((56, 34), "HarborDesk / Studio art field sheet", font=title_font, fill=(222, 250, 241, 255))
    draw.text(
        (56, 74),
        "Procedural teal mountain lake and seven Dock glyphs - original assets, fixed seed.",
        font=small_font,
        fill=(127, 169, 171, 255),
    )
    draw.text((1240, 35), "stable art set", font=small_font, fill=(102, 194, 180, 255))

    wall_x, wall_y = 320, 106
    draw.rounded_rectangle(
        (wall_x - 4, wall_y - 4, wall_x + WALL_W + 4, wall_y + WALL_H + 4),
        radius=10,
        outline=(48, 91, 96, 255),
        width=2,
    )
    canvas.alpha_composite(wall.convert("RGBA"), (wall_x, wall_y))
    draw.text(
        (wall_x, wall_y + WALL_H + 10),
        "wall.bgr  960x360  BGR24  no header",
        font=micro_font,
        fill=(113, 164, 163, 255),
    )

    icon_y = 544
    column_x = [92 + i * 204 for i in range(len(ICON_NAMES))]
    draw.text((92, 505), "Dock icons  /  128 px source", font=label_font, fill=(206, 241, 233, 255))
    draw.text(
        (432, 508),
        "checkerboard reveals the ten-pixel clear border; premultiplied, unpremultiplied here only for display",
        font=micro_font,
        fill=(103, 151, 155, 255),
    )
    checker = draw_checker((ICON_SIZE, ICON_SIZE), 8, (25, 43, 49), (32, 54, 59))
    for i, name in enumerate(ICON_NAMES):
        x = column_x[i]
        canvas.alpha_composite(checker.convert("RGBA"), (x, icon_y))
        canvas.alpha_composite(icons[name], (x, icon_y))
        draw.rectangle((x, icon_y, x + ICON_SIZE - 1, icon_y + ICON_SIZE - 1), outline=(62, 101, 104, 255))
        draw.text((x, icon_y + ICON_SIZE + 12), f"{name}.bgra", font=label_font, fill=(200, 238, 229, 255))
        report = verify_bytes((out_dir / f"{name}.bgra").read_bytes(), f"{name}.bgra")
        bbox = report["bbox"]
        assert bbox is not None
        draw.text(
            (x, icon_y + ICON_SIZE + 35),
            f"bbox {bbox[0]},{bbox[1]} - {bbox[2]-1},{bbox[3]-1}",
            font=micro_font,
            fill=(95, 143, 149, 255),
        )

    # 48 px light-surface strip: alpha edges and colour legibility under a
    # pale Dock material.
    strip_y = 792
    draw.text((92, 752), "48 px Dock scale  /  light surface", font=label_font, fill=(206, 241, 233, 255))
    light_card = Image.new("RGB", (1340, 100), (226, 239, 237))
    lc = ImageDraw.Draw(light_card)
    for i in range(0, 1340, 100):
        lc.rectangle((i, 0, i + 50, 100), fill=(215, 231, 230))
    canvas.alpha_composite(light_card.convert("RGBA"), (92, strip_y))
    for i, name in enumerate(ICON_NAMES):
        x = column_x[i] + (ICON_SIZE - 48) // 2
        # Resample in premultiplied space, then un-premultiply only for this
        # preview sheet. Doing it the other way round would lift the dark
        # plate's edge fringes.
        premult = bgra_bytes_to_premultiplied((out_dir / f"{name}.bgra").read_bytes())
        small = unpremultiply(premult.resize((48, 48), Image.Resampling.LANCZOS))
        canvas.alpha_composite(small, (92 + i * 204 + 40, strip_y + 14))
        draw.text((92 + i * 204 + 40, strip_y + 66), name, font=micro_font, fill=(38, 72, 76, 255))

    footer_y = 920
    draw.line((92, footer_y, 1508, footer_y), fill=(34, 68, 75, 255), width=1)
    draw.text(
        (92, footer_y + 18),
        "PASS  -  exact byte lengths  -  bbox inside 10 px border  -  no RGB on A=0  -  B,G,R <= A  -  max alpha 255",
        font=small_font,
        fill=(142, 211, 196, 255),
    )
    draw.text(
        (92, footer_y + 49),
        "Source: tools/generate_studio_art.py  -  Pillow 12.3.0  -  Python 3.11.9  -  seed 0x051C0A7E  -  no external image or network input",
        font=micro_font,
        fill=(86, 130, 137, 255),
    )
    draw.text(
        (92, footer_y + 74),
        "Icon memory contract: bytes are B,G,R,A (BGRA32), top-down, channels already multiplied by alpha; A=0,0,0 when transparent.",
        font=micro_font,
        fill=(86, 130, 137, 255),
    )
    return canvas.convert("RGB")


def print_report(reports: Sequence[dict[str, object]]) -> None:
    print("HarborDesk studio art generation")
    for report in reports:
        name = str(report["name"])
        size = report["size"]
        bbox = report["bbox"]
        line = f"  {name:<15} {size[0]}x{size[1]}  {report['bytes']:>7} bytes  sha256 {report['sha256']}"
        if bbox:
            line += f"  bbox={bbox}  maxA={report['max_alpha']}  coverage={report['coverage']:.3f}"
        print(line)
    print("  PASS: dimensions, headers absent, alpha border, transparent colour, premultiplication")


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate HarborDesk studio art")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--preview", type=Path, default=DEFAULT_PREVIEW)
    parser.add_argument("--verify-only", action="store_true")
    args = parser.parse_args(argv)

    if not args.verify_only:
        wall = make_wallpaper()
        wall_data = rgb_to_bgr_bytes(wall)
        write_bytes_atomic(args.out / "wall.bgr", wall_data)

        painters = {
            "edge": draw_edge,
            "chrome": draw_chrome,
            "firefox": draw_firefox,
            "wifi": draw_wifi,
            "bluetooth": draw_bluetooth,
            "weather": draw_weather,
            "center": draw_center,
        }
        for name in ICON_NAMES:
            icon = painters[name]()
            write_bytes_atomic(args.out / f"{name}.bgra", premultiplied_to_bytes(icon))

        reports = verify_directory(args.out)
        preview = make_preview(args.out)
        args.preview.parent.mkdir(parents=True, exist_ok=True)
        preview.save(args.preview, "PNG", optimize=True)
        print_report(reports)
        print(f"  preview         {args.preview}  {preview.width}x{preview.height}")
    else:
        reports = verify_directory(args.out)
        print_report(reports)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except AssertionError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
