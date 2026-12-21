"""Pure validation and raster analysis; no native/device access."""
from __future__ import annotations

import hashlib
import math
from dataclasses import dataclass


class Failure(RuntimeError):
    pass


class Pending(Failure):
    pass


def require(condition, reason):
    if not condition:
        raise Failure(reason)


def fingerprint(value: str) -> str:
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


@dataclass(frozen=True)
class Endpoint:
    identity: str
    state: int


def preflight(endpoints, default, selected=None, dedicated=False):
    """Run before any client activation or product launch. Never choose a device."""
    if selected is None:
        raise Pending("dedicated_endpoint_not_explicitly_selected")
    if not dedicated:
        raise Pending("dedicated_test_endpoint_confirmation_required")
    require(isinstance(selected, str) and 0 < len(selected) <= 2048 and "\0" not in selected, "invalid_explicit_endpoint_identity")
    match = [e for e in endpoints if e.identity == selected]
    if not match:
        raise Pending("selected_endpoint_not_a_present_render_endpoint")
    if len(match) != 1 or match[0].state != 1:
        raise Pending("selected_render_endpoint_not_active")
    if default != selected:
        raise Pending("selected_endpoint_is_not_default_render_console")
    return fingerprint(selected)


def expected_bands(rate: int, tones) -> list[int]:
    """Core's documented 4096-bin, 24-band default plan, for test frequencies."""
    require(8000 <= rate <= 192000, "unexpected_fixture_sample_rate")
    step = rate / 4096
    low, high = 50.0, min(16000.0, rate / 2)
    first, end = math.ceil(low / step), min(2049, math.floor(high / step) + 1)
    edges, start = [first], first
    for i in range(24):
        nxt = end if i == 23 else max(start + 1, min(end - (23 - i), math.ceil(low * (high / low) ** ((i + 1) / 24) / step)))
        edges.append(nxt)
        start = nxt
    result = []
    for hz in tones:
        bin_ = math.floor(hz / step + 0.5)
        matches = [i for i in range(24) if edges[i] <= bin_ < edges[i + 1]]
        require(len(matches) == 1, "fixture_frequency_outside_band_plan")
        result.append(matches[0])
    return result


def response_matches(levels, rate, tones):
    require(len(levels) == 24 and all(math.isfinite(v) and 0 <= v <= 1 for v in levels), "invalid_raster_levels")
    targets = expected_bands(rate, tones)
    require(all(max(levels[max(0, i - 1):min(24, i + 2)]) >= .35 for i in targets), "expected_frequency_band_missing")
    if len(tones) == 1:
        peak = max(range(24), key=levels.__getitem__)
        require(abs(peak - targets[0]) <= 1, "single_tone_peak_in_wrong_band")
    return targets


DARK_PULSE_BASE = 0x201A18


def _dark_pulse_levels(width, height, pixel):
    """Read D11 32-column Pulse spectrum raster (dark base, 70% baseline) back to 24 bands."""
    if sum(pixel(x, 0) == DARK_PULSE_BASE for x in range(width)) < width * .5:
        return None
    inset = max(width // 35, 6)
    usable = max(width - 2 * inset, 32)
    pitch = usable / 32.0
    baseline = max(4, min(height * 7 // 10, max(4, height - 2)))
    bar = max(1, round(pitch * 0.78))
    row_gap = max(1, bar // 5)
    top_pad = 6
    max_rise = max(1, baseline - top_pad)
    centers = [inset + round((i + 0.5) * pitch) for i in range(32)]
    lit_baseline = sum(
        1 for cx in centers if 0 <= cx < width and pixel(cx, baseline - 1) != DARK_PULSE_BASE
    )
    if lit_baseline < 24:
        return None
    bins32 = []
    scan_bottom = max(0, baseline - 1 - row_gap)
    for cx in centers:
        if not (0 <= cx < width):
            bins32.append(0.0)
            continue
        highest_lit = None
        for y in range(top_pad, scan_bottom):
            if pixel(cx, y) != DARK_PULSE_BASE:
                highest_lit = y
                break
        if highest_lit is None:
            bins32.append(0.0)
        else:
            rise = max(0, scan_bottom - highest_lit)
            bins32.append(min(1.0, rise / max_rise))
    # Map 32 evenly spaced visual bins back to the 24 core display bands.
    levels24 = []
    for band in range(24):
        pos = band * 31.0 / 23.0
        lo = int(math.floor(pos))
        hi = min(31, lo + 1)
        frac = pos - lo
        levels24.append(bins32[lo] * (1.0 - frac) + bins32[hi] * frac)
    return levels24


def raster_levels(width, height, bgra, background, highlight, baseline):
    """Only pixels from an owned graph; no physical desktop capture.

    Colors are COLORREF integers. Reject blank/failed captures rather than
    treating them as silence. Supports both D11 32-column dark Pulse graphs
    and legacy 24-bar system-color graphs (baseline at h-4).
    """
    require(48 <= width <= 4096 and 16 <= height <= 4096, "invalid_graph_dimensions")
    require(len(bgra) == width * height * 4, "invalid_graph_raster_size")
    def pixel(x, y):
        at = (y * width + x) * 4
        b, g, r = bgra[at:at + 3]
        return r | g << 8 | b << 16
    dark = _dark_pulse_levels(width, height, pixel)
    if dark is not None:
        return dark
    bottom = height - 4
    require(background != highlight and background != baseline, "system_colors_not_observable")
    require(sum(pixel(x, bottom) == baseline for x in range(width)) >= width * .8, "private_graph_raster_has_no_baseline")
    require(sum(pixel(x, 0) == background for x in range(width)) >= width * .5, "private_graph_raster_has_no_background")
    available = bottom - 8
    levels = []
    for i in range(24):
        x0, x1 = width * i // 24 + 1, max(width * (i + 1) // 24 - 1, width * i // 24 + 2)
        x = (x0 + x1 - 1) // 2
        count = sum(pixel(x, y) == highlight for y in range(max(0, bottom - available), bottom))
        levels.append(min(1.0, count / available))
    return levels
