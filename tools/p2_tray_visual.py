"""Verify native-control pixels as well as the in-process item/keyboard assertions."""

from pathlib import Path

import numpy as np
from PIL import Image


def inspect(src: Path, out: Path, dpis=(96, 144)):
    states = ("initial", "list", "filter", "stale", "empty", "unavailable")
    observed = {p.name for p in src.glob("*.bmp")}
    base = {f"tray-{s}-{d}.bmp" for d in dpis for s in states}
    bookmarks = {f"tray-favorites-{s}-{d}.bmp" for d in dpis for s in ("saved", "missing", "contrast")}
    # Before .18 only the base set existed; newer captures must contain the entire second set.
    assert observed == base or observed == base | bookmarks
    out.mkdir(parents=True, exist_ok=True)
    results = {}
    for d in dpis:
        imgs = {s: Image.open(src / f"tray-{s}-{d}.bmp").convert("RGB") for s in states}
        w, h = imgs["list"].size
        assert (
            len({im.size for im in imgs.values()}) == 1
            and w >= int(490 * d / 96)
            and h >= int(390 * d / 96)
        )

        def roi(state, box, imgs=imgs, d=d):
            return np.asarray(
                imgs[state].crop(tuple(round(i * d / 96) for i in box)), dtype=np.int16
            )

        def changed(a, b, box):
            return int((np.max(np.abs(roi(a, box) - roi(b, box)), axis=2) > 30).sum())

        query = changed("filter", "list", (69, 115, 195, 140))
        assert query > 30, (d, "filter edit did not paint its text", query)
        row_ink = []
        for i in range(4):
            pixels = roi("list", (68, 151 + 34 * i, 210, 185 + 34 * i))
            bg = pixels[0, -1, :]
            row_ink.append(int((np.max(np.abs(pixels - bg), axis=2) > 65).sum()))
        assert min(row_ink) > 35, (d, "missing row labels", row_ink)
        for state in ("initial", "empty", "unavailable"):
            assert changed(state, "list", (30, 157, 465, 295)) > 350
        assert changed("empty", "unavailable", (35, 160, 465, 294)) > 100
        y = round(h * 96 / d) - 86
        assert changed("stale", "list", (21, y, 465, y + 34)) > 70
        for s, im in imgs.items():
            im.save(out / f"tray-{s}-{d}.png")
        results[str(d)] = {
            "size": [w, h],
            "query_changed_pixels": query,
            "row_text_pixels": row_ink,
        }
    return results


if __name__ == "__main__":
    import argparse
    import json
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("frames", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--display", action="store_true", help="check the 120/192 DPI display capture")
    args = parser.parse_args()
    print(json.dumps(inspect(args.frames, args.out,(120,192) if args.display else (96,144)), indent=2))
