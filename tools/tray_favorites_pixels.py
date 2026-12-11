"""Check the native tray favorites BMP states and export their PNG copies.

Run after the private-desktop ``--tray-frames`` capture. The folder may also
contain the older six tray-page states; this tool reads only saved, missing,
and contrast frames.
"""

from __future__ import annotations

import argparse
import ctypes
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image


STATES = ("saved", "missing", "contrast")
COLORS = {
    "window": 5,
    "windowtext": 8,
    "highlight": 13,
    "highlighttext": 14,
}
SPI_GETHIGHCONTRAST = 0x0042
HCF_HIGHCONTRASTON = 0x00000001


class _HighContrast(ctypes.Structure):
    _fields_ = (
        ("cbSize", ctypes.c_uint32),
        ("dwFlags", ctypes.c_uint32),
        ("lpszDefaultScheme", ctypes.c_wchar_p),
    )


def _windows_palette() -> tuple[dict[str, tuple[int, int, int]], bool]:
    if sys.platform != "win32":
        raise RuntimeError("系统色检查需在生成 BMP 的 Windows 环境运行")
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    get_sys_color = user32.GetSysColor
    get_sys_color.argtypes = (ctypes.c_int,)
    get_sys_color.restype = ctypes.c_uint32
    palette = {}
    for name, index in COLORS.items():
        colorref = int(get_sys_color(index))
        palette[name] = (
            colorref & 0xFF,
            (colorref >> 8) & 0xFF,
            (colorref >> 16) & 0xFF,
        )

    hc = _HighContrast(ctypes.sizeof(_HighContrast), 0, None)
    get_hc = user32.SystemParametersInfoW
    get_hc.argtypes = (ctypes.c_uint, ctypes.c_uint, ctypes.c_void_p, ctypes.c_uint)
    get_hc.restype = ctypes.c_int
    if not get_hc(SPI_GETHIGHCONTRAST, hc.cbSize, ctypes.byref(hc), 0):
        raise ctypes.WinError(ctypes.get_last_error())
    return palette, bool(hc.dwFlags & HCF_HIGHCONTRASTON)


def _scale(value: int, dpi: int) -> int:
    return round(value * dpi / 96)


def _crop(image: np.ndarray, box: tuple[int, int, int, int], dpi: int) -> np.ndarray:
    x0, y0, x1, y1 = (_scale(v, dpi) for v in box)
    return image[y0:y1, x0:x1]


def _near_count(
    pixels: np.ndarray, color: tuple[int, int, int], tolerance: int = 8
) -> int:
    if pixels.size == 0:
        return 0
    distance = np.abs(pixels.astype(np.int16) - np.asarray(color, dtype=np.int16))
    return int(np.all(distance <= tolerance, axis=2).sum())


def _badge_color(name: str) -> tuple[int, int, int]:
    """Match shortlist::badge's FNV-1a swatch and paint.rs's COLORREF conversion."""
    value = 2166136261
    for byte in name.encode("utf-8"):
        value = ((value ^ byte) * 16777619) & 0xFFFFFFFF
    rgb = (0x315B79, 0x63477D, 0x81494D, 0x326A55, 0x79552F)[value % 5]
    return ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF)


def _ink_count(pixels: np.ndarray) -> int:
    # The row face may be selected. Estimate its own fill from this state so
    # the selection color is the reference, never counted as foreground ink.
    background = np.median(pixels.reshape(-1, 3), axis=0).astype(np.int16)
    delta = np.abs(pixels.astype(np.int16) - background)
    return int((delta.max(axis=2) > 28).sum())


def inspect(src: Path, out: Path, dpis: tuple[int, int] = (96, 144)) -> dict:
    palette, os_high_contrast = _windows_palette()
    source = src.resolve(strict=True)
    output = out.resolve() if out.exists() else out.absolute()
    output.mkdir(parents=True, exist_ok=True)
    report: dict[str, object] = {
        "source": str(source),
        "output": str(output),
        "os_high_contrast_at_capture_check": os_high_contrast,
        "dpi": {},
    }

    for dpi in dpis:
        images: dict[str, Image.Image] = {}
        arrays: dict[str, np.ndarray] = {}
        for state in STATES:
            path = source / f"tray-favorites-{state}-{dpi}.bmp"
            if not path.is_file():
                raise FileNotFoundError(f"缺少验收帧：{path}")
            with Image.open(path) as loaded:
                if loaded.format != "BMP":
                    raise ValueError(f"帧不是 BMP：{path}")
                images[state] = loaded.convert("RGB")
            arrays[state] = np.asarray(images[state], dtype=np.uint8)

        sizes = {image.size for image in images.values()}
        if len(sizes) != 1:
            raise AssertionError(f"{dpi} DPI 三状态尺寸不一致：{sorted(sizes)}")
        width, height = next(iter(sizes))
        if width < _scale(490, dpi) or height < _scale(390, dpi):
            raise AssertionError(f"{dpi} DPI 窗口帧尺寸过小：{width}x{height}")

        # The saved and missing captures contain the same Repeated/ordinal-2
        # favorite in row zero. Its badge swatch and favorite star stay fixed.
        row_badge = (29, 155, 55, 181)
        swatch = _badge_color("Repeated")
        if os_high_contrast:
            badge_hit = max(
                _near_count(_crop(arrays[state], row_badge, dpi), palette["window"], 10)
                for state in ("saved", "missing")
            )
            if badge_hit < 80:
                raise AssertionError(
                    (dpi, "saved/missing system-color badge absent", badge_hit)
                )
        else:
            badge_hits = {
                state: _near_count(_crop(arrays[state], row_badge, dpi), swatch, 12)
                for state in ("saved", "missing")
            }
            if min(badge_hits.values()) < 40:
                raise AssertionError(
                    (dpi, "favorite initial badge swatch absent", badge_hits)
                )

        star = _crop(arrays["saved"], (445, 153, 470, 183), dpi)
        gold_hits = _near_count(star, (240, 184, 75), 48)
        if not os_high_contrast and gold_hits < 2:
            raise AssertionError((dpi, "favorite star pixels absent", gold_hits))

        # In the missing capture the stale marker occupies the otherwise blank
        # label tail. Estimate background separately inside each state so row
        # selection, focus, and palette changes cannot be counted as text.
        tag_box = (380, 156, 442, 182)
        saved_tag = _crop(arrays["saved"], tag_box, dpi)
        missing_tag = _crop(arrays["missing"], tag_box, dpi)
        saved_tag_ink = _ink_count(saved_tag)
        missing_tag_ink = _ink_count(missing_tag)
        marker_delta = int(
            (
                np.max(
                    np.abs(saved_tag.astype(np.int16) - missing_tag.astype(np.int16)),
                    axis=2,
                )
                > 12
            ).sum()
        )
        if (
            marker_delta < 80
            or missing_tag_ink < 12
            or missing_tag_ink <= saved_tag_ink + 8
        ):
            raise AssertionError(
                (
                    dpi,
                    "missing-item marker is not visible in the missing state",
                    marker_delta,
                    saved_tag_ink,
                    missing_tag_ink,
                )
            )

        # contrast is captured after the QA window sets App.high_contrast=true.
        # The rows use COLOR_WINDOW/COLOR_HIGHLIGHT, and favorite stars use the
        # cached high-contrast highlight color, regardless of the OS toggle.
        system_badge_hits = 0
        system_star_hits = 0
        for row in range(7):
            y0 = 151 + row * 34
            badge = _crop(arrays["contrast"], (29, y0 + 4, 55, y0 + 30), dpi)
            system_badge_hits += max(
                _near_count(badge, palette["window"], 10),
                _near_count(badge, palette["highlight"], 10),
            )
            star_pixels = _crop(arrays["contrast"], (445, y0 + 2, 470, y0 + 32), dpi)
            system_star_hits += _near_count(star_pixels, palette["highlight"], 45)
        if system_badge_hits < 120:
            raise AssertionError(
                (
                    dpi,
                    "contrast badges do not use system window/highlight colors",
                    system_badge_hits,
                )
            )
        if system_star_hits < 2:
            raise AssertionError(
                (
                    dpi,
                    "contrast favorite stars do not use COLOR_HIGHLIGHT",
                    system_star_hits,
                )
            )

        for state, image in images.items():
            image.save(output / f"tray-favorites-{state}-{dpi}.png")
        report["dpi"][str(dpi)] = {
            "size": [width, height],
            "stale_marker_control_state": f"tray-favorites-saved-{dpi}.bmp",
            "stale_marker_expected_state": f"tray-favorites-missing-{dpi}.bmp",
            "normal_badge_color": list(
                palette["window"] if os_high_contrast else swatch
            ),
            "saved_favorite_star_pixels": gold_hits,
            "saved_stale_zone_pixels": saved_tag_ink,
            "missing_stale_zone_pixels": missing_tag_ink,
            "saved_to_missing_marker_delta_pixels": marker_delta,
            "contrast_system_badge_pixels": system_badge_hits,
            "contrast_highlight_star_pixels": system_star_hits,
            "pngs": [f"tray-favorites-{state}-{dpi}.png" for state in STATES],
        }
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "frames", type=Path, help="contains saved/missing/contrast BMPs at both DPIs"
    )
    parser.add_argument("out", type=Path, help="directory for the six verified PNGs")
    parser.add_argument(
        "--display", action="store_true", help="use the 120/192 DPI captures"
    )
    args = parser.parse_args()
    dpis = (120, 192) if args.display else (96, 144)
    print(
        json.dumps(inspect(args.frames, args.out, dpis), ensure_ascii=False, indent=2)
    )


if __name__ == "__main__":
    main()
