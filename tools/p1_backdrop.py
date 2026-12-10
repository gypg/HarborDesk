"""Draw a deterministic, fictional coast for optics comparison; writes only the preview asset."""

from math import cos, exp, sin
from pathlib import Path
from random import Random

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
W, H = 1290, 390


def coast():
    rng = Random(99337)
    im = Image.new("RGB", (W, H))
    px = im.load()
    sun = (303, 103)
    horizon = 191
    for y in range(H):
        for x in range(W):
            evening = exp(-(((x - sun[0]) / 510) ** 2))
            v = y / horizon
            if y < horizon:
                top = (78 + 78 * evening, 131 + 15 * evening, 162 - 11 * evening)
                low = (170 + 83 * evening, 199 + 8 * evening, 195 - 32 * evening)
                k = v**0.86
                halo = 18 * exp(-(((x - sun[0]) / 123) ** 2) - ((y - sun[1]) / 65) ** 2)
                rgb = [
                    (1 - k) * a + k * b + halo * c
                    for a, b, c in zip(top, low, (1, 0.85, 0.32))
                ]
            else:
                t = (y - horizon) / (H - horizon)
                glint = exp(-(((x - sun[0] + 12 * sin(y / 11)) / (57 + 240 * t)) ** 2))
                rgb = [
                    (1 - t) * a + t * b + glint * c * (1 - 0.5 * t)
                    for a, b, c in zip((106, 161, 164), (29, 85, 104), (50, 23, 7))
                ]
            n = rng.uniform(-1.3, 1.3)
            px[x, y] = tuple(min(255, max(0, round(c + n))) for c in rgb)
    d = ImageDraw.Draw(im, "RGBA")
    sx, sy = sun
    d.ellipse((sx - 30, sy - 30, sx + 30, sy + 30), fill=(255, 239, 201, 245))
    # Three silhouettes, crossing at different levels; water occupies the lower half of the lens.
    for j, (base, amp, phase, col) in enumerate(
        [
            (147, 18, 0.8, (124, 152, 159)),
            (164, 28, -1.1, (93, 135, 146)),
            (184, 31, 0.6, (65, 114, 130)),
        ]
    ):
        pts = []
        for x in range(-2, W + 3, 2):
            t = x / W
            a = amp * (0.35 + 0.65 * t)
            y = (
                base
                + a * sin(t * 10 + j * 1.4 + phase)
                + a * 0.39 * cos(t * 22 - j)
                + a * 0.16 * sin(t * 47 + j)
                + a * 0.047 * sin(t * 160 + j)
            )
            pts.append((x, y))
        d.polygon(
            [
                (-2, horizon + 2),
                *[(x, min(y, horizon)) for x, y in pts],
                (W + 2, horizon + 2),
            ],
            fill=(*col, 255),
        )
    for _ in range(2900):
        y = rng.randrange(horizon + 3, H)
        x = rng.randrange(-30, W)
        t = (y - horizon) / (H - horizon)
        span = rng.uniform(2, 15) * (1 + t * 2)
        warm = abs(x - sx) < (40 + 210 * t) * rng.uniform(0.3, 1.2)
        color = (
            (255, 221, 158, rng.randrange(18, 112))
            if warm
            else (191, 225, 218, rng.randrange(6, 46))
        )
        d.line(
            (x, y, x + span, y),
            fill=color,
            width=1 if t < 0.75 else rng.choice([1, 1, 2]),
        )
    # Near headland and a navigation beacon, entirely on the right of the Dock.
    head = [
        (990, 212),
        (1020, 207),
        (1038, 198),
        (1074, 196),
        (1096, 188),
        (1126, 180),
        (1150, 184),
        (1170, 175),
        (1200, 171),
        (1240, 153),
        (1290, 150),
        (1290, 217),
        (1234, 213),
        (1185, 212),
        (1120, 215),
        (1060, 216),
    ]
    d.polygon(head, fill=(43, 88, 99, 255))
    d.polygon(
        [(1146, 181), (1149, 162), (1154, 162), (1158, 182)], fill=(224, 213, 176, 255)
    )
    d.rectangle((1149, 158, 1154, 162), fill=(57, 79, 84, 255))
    d.polygon([(1147, 158), (1152, 154), (1157, 158)], fill=(127, 79, 65, 255))
    for x, y in [(150, 66), (168, 61), (890, 83)]:
        d.line(
            [(x - 4, y - 1), (x, y + 1), (x + 4, y - 2)],
            fill=(78, 106, 122, 160),
            width=1,
        )
    return im


if __name__ == "__main__":
    f = ROOT / "crates/dock-preview/assets/harbor.bgr"
    im = coast()
    data = im.tobytes("raw", "BGR")
    tmp = f.with_suffix(".tmp")
    tmp.write_bytes(data)
    tmp.replace(f)
