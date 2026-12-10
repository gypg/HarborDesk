"""Generate synthetic PNG/JPEG/AVI fixtures in a new, caller-selected temp dir."""

from __future__ import annotations

import argparse
import struct
from pathlib import Path

from PIL import Image


def chunk(tag: bytes, data: bytes) -> bytes:
    assert len(tag) == 4
    padding = b"\0" if len(data) & 1 else b""
    return tag + struct.pack("<I", len(data)) + data + padding


def riff_list(kind: bytes, *children: bytes) -> bytes:
    return chunk(b"LIST", kind + b"".join(children))


def write_avi(path: Path) -> None:
    width, height, fps = 16, 8, 2
    colors = [(235, 24, 30), (22, 48, 232), (20, 220, 55)]
    row_bytes = ((width * 3 + 3) // 4) * 4
    frames = []
    for red, green, blue in colors:
        row = bytes((blue, green, red)) * width + b"\0" * (row_bytes - width * 3)
        # BI_RGB rows are stored bottom-up; solid frames make both orientations
        # the same while the integration test verifies decoded channel order.
        pixels = row * height
        frames.append(chunk(b"00db", pixels))

    max_frame = row_bytes * height
    avih = struct.pack(
        "<14I",
        1_000_000 // fps,  # microseconds per frame
        max_frame * fps,
        0,
        0,
        len(frames),
        0,
        1,
        max_frame,
        width,
        height,
        0,
        0,
        0,
        0,
    )
    strh = struct.pack(
        "<4s4sIHHIIIIIIIIhhhh",
        b"vids",
        b"DIB ",
        0,
        0,
        0,
        0,
        1,
        fps,
        0,
        len(frames),
        max_frame,
        0xFFFFFFFF,
        0,
        0,
        0,
        width,
        height,
    )
    strf = struct.pack(
        "<IiiHHIIiiII",
        40,
        width,
        height,
        1,
        24,
        0,  # BI_RGB, uncompressed
        max_frame,
        0,
        0,
        0,
        0,
    )
    headers = riff_list(
        b"hdrl",
        chunk(b"avih", avih),
        riff_list(b"strl", chunk(b"strh", strh), chunk(b"strf", strf)),
    )
    movie = riff_list(b"movi", *frames)
    body = b"AVI " + headers + movie
    path.write_bytes(b"RIFF" + struct.pack("<I", len(body)) + body)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    output = parser.parse_args().directory.resolve()
    output.mkdir(parents=True, exist_ok=False)

    png = Image.new("RGB", (64, 32))
    pixels = png.load()
    for y in range(32):
        for x in range(64):
            pixels[x, y] = (238, 22, 28) if x < 32 else (20, 40, 232)
    png.save(output / "quadrants.png", format="PNG")

    jpeg = Image.new("RGB", (80, 40))
    pixels = jpeg.load()
    for y in range(40):
        for x in range(80):
            pixels[x, y] = (234, 28, 32) if x < 40 else (24, 44, 228)
    exif = Image.Exif()
    exif[274] = 6  # Rotate 90 degrees clockwise to display upright.
    jpeg.save(
        output / "oriented.jpg",
        format="JPEG",
        quality=96,
        subsampling=0,
        exif=exif,
    )

    write_avi(output / "color-bars.avi")
    for path in sorted(output.iterdir()):
        print(f"{path.name}: {path.stat().st_size} bytes")


if __name__ == "__main__":
    main()
