#!/usr/bin/env python3
"""Reproduce D03's embedded, top-down premultiplied BGRA assets offline.

Run from any directory: python -X utf8 -B tools/p1_assets.py
The three PNGs, contact sheet and source manifest go to target/p1-assets.
Pillow is needed only by this development tool; the Rust product embeds BGRA.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile

from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "crates/dock-preview/assets"
PREVIEWS = ROOT / "target/p1-assets"
SOURCES = (
    ("lume", 256, "desktop/lume/native-rebuild/packaging/lume.ico"),
    ("edge", 128, "src/native/studio/art/edge.bgra"),
    (
        "music",
        256,
        "desktop/lume/native-rebuild/ui/assets/icons/lume-rounded-v1/music-default-256.png",
    ),
)


def atomic_write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
            temporary = Path(output.name)
            output.write(data)
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def encode_bgra(image: Image.Image) -> bytes:
    rgba = image.convert("RGBA").tobytes()
    result = bytearray(len(rgba))
    for offset in range(0, len(rgba), 4):
        r, g, b, a = rgba[offset : offset + 4]
        result[offset : offset + 4] = bytes(
            ((b * a + 127) // 255, (g * a + 127) // 255, (r * a + 127) // 255, a)
        )
    return bytes(result)


def decode_bgra(data: bytes, size: int) -> Image.Image:
    """Unpremultiply only for human-readable PNG previews."""
    rgba = bytearray(len(data))
    for offset in range(0, len(data), 4):
        b, g, r, a = data[offset : offset + 4]
        rgba[offset : offset + 4] = bytes(
            (*((min(255, (c * 255 + a // 2) // a) if a else 0) for c in (r, g, b)), a)
        )
    return Image.frombytes("RGBA", (size, size), bytes(rgba))


def validate(data: bytes, size: int, name: str) -> dict[str, int]:
    if len(data) != size * size * 4:
        raise ValueError(f"{name}: expected {size * size * 4} bytes, got {len(data)}")
    transparent = partial = opaque = 0
    for offset in range(0, len(data), 4):
        b, g, r, a = data[offset : offset + 4]
        if max(b, g, r) > a:
            raise ValueError(f"{name}: non-premultiplied pixel at {offset // 4}")
        transparent += a == 0
        partial += 0 < a < 255
        opaque += a == 255
    if not (transparent and partial and opaque):
        raise ValueError(f"{name}: expected transparent, antialiased and opaque pixels")
    return {"transparent_pixels": transparent, "partial_pixels": partial, "opaque_pixels": opaque}


def generate() -> list[tuple[str, int, bytes, dict[str, object]]]:
    assets = []
    for name, size, source_relative in SOURCES:
        source = ROOT / source_relative
        if source.suffix == ".bgra":
            data = source.read_bytes()
        else:
            with Image.open(source) as image:
                if source.suffix == ".ico":
                    if (size, size) not in image.ico.sizes():
                        raise ValueError(f"{source_relative}: missing {size}px ICO frame")
                    image = image.ico.getimage((size, size))
                if image.size != (size, size):
                    raise ValueError(f"{source_relative}: unexpected dimensions {image.size}")
                data = encode_bgra(image)
        statistics = validate(data, size, name)
        assets.append(
            (
                name,
                size,
                data,
                {
                    "name": name,
                    "width": size,
                    "height": size,
                    "format": "top-down premultiplied BGRA32, no header",
                    "source": source_relative,
                    "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
                    "bytes": len(data),
                    "sha256": hashlib.sha256(data).hexdigest(),
                    **statistics,
                },
            )
        )
    return assets


def write_previews(assets: list[tuple[str, int, bytes, dict[str, object]]], directory: Path) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    sheet = Image.new("RGB", (3 * 288, 316), "#20252e")
    draw = ImageDraw.Draw(sheet)
    for index, (name, size, data, _) in enumerate(assets):
        image = decode_bgra(data, size)
        image.save(directory / f"{name}.png")
        left = index * 288 + 16
        for y in range(256):
            for x in range(256):
                sheet.putpixel((left + x, 16 + y), (74, 80, 92) if (x // 16 + y // 16) % 2 else (44, 50, 62))
        sheet.paste(image, (left + (256 - size) // 2, 16 + (256 - size) // 2), image)
        draw.text((left, 286), f"{name} / {size} x {size} / premult BGRA", fill="white")
    sheet.save(directory / "contact-sheet.png")
    atomic_write(
        directory / "sources.json",
        (json.dumps([entry[3] for entry in assets], indent=2, ensure_ascii=False) + "\n").encode("utf-8"),
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify-only", action="store_true", help="compare all embedded assets to their sources without writing")
    parser.add_argument("--output-dir", type=Path, default=ASSETS)
    parser.add_argument("--preview-dir", type=Path, default=PREVIEWS)
    args = parser.parse_args()
    try:
        assets = generate()
        for name, size, data, _ in assets:
            output = args.output_dir / f"{name}.bgra"
            if args.verify_only:
                actual = output.read_bytes()
                validate(actual, size, name)
                if actual != data:
                    raise ValueError(f"{output}: bytes differ from the declared source")
            else:
                atomic_write(output, data)
            print(f"{name}: {size}x{size}, {len(data)} bytes, premult/alpha/source OK")
        if not args.verify_only:
            write_previews(assets, args.preview_dir)
            print(f"Offscreen previews: {args.preview_dir.resolve()}")
        return 0
    except (OSError, ValueError) as error:
        parser.exit(1, f"error: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
