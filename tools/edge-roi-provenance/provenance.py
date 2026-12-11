"""Bounded ROI geometry checks. No desktop pixel, title, or foreign identity reads."""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import time
from typing import Callable, Protocol


MAX_PIXELS = 262_144


@dataclass(frozen=True)
class Rect:
    left: int
    top: int
    right: int
    bottom: int

    def __post_init__(self):
        if any(type(v) is not int or not -(2**30) <= v < 2**30 for v in self.values()):
            raise ValueError("invalid_rectangle_coordinates")

    def values(self):
        return [self.left, self.top, self.right, self.bottom]

    @property
    def width(self):
        return self.right - self.left

    @property
    def height(self):
        return self.bottom - self.top

    def contains(self, other):
        return (other.width > 0 and other.height > 0 and self.left <= other.left
                and self.top <= other.top and self.right >= other.right and self.bottom >= other.bottom)

    def offset(self, x, y):
        return Rect(self.left + x, self.top + y, self.right + x, self.bottom + y)


@dataclass(frozen=True)
class Geometry:
    window: Rect
    client: Rect
    client_screen: Rect
    dpi: int
    region_sha256: str
    visible: bool = True

    def screen(self, roi):
        return roi.offset(self.client_screen.left - self.client.left,
                          self.client_screen.top - self.client.top)


class Backend(Protocol):
    def snapshot(self) -> Geometry: ...
    def region_covers(self, geometry: Geometry, screen: Rect) -> bool: ...
    def point_is_target(self, x: int, y: int) -> bool: ...


def check_geometry(backend: Backend, client_roi: Rect, *, expected_screen: Rect | None = None,
                   _checkpoint: Callable[[], None] | None = None) -> dict:
    """Check every integer pixel, then recheck geometry. Not an atomic DWM proof.

    On the first non-target hit no further USER32 queries are made. Only that
    boolean and the count of already checked points are retained, never HWNDs.
    _checkpoint is a deterministic fixture hook for an in-flight geometry change.
    """
    started = time.perf_counter_ns()
    result = {"schema": 1, "status": "rejected", "reason": "invalid_roi",
              "geometry_verified_at_checks": False, "non_target_hit": False,
              "points_checked": 0, "desktop_pixels_read": 0,
              "composition_provenance": "not_tested", "atomic_composition_check": False,
              "clock": "python_perf_counter_ns", "check_begin_ns": started}

    def finished(**updates):
        result.update(updates)
        result["check_end_ns"] = time.perf_counter_ns()
        result["check_duration_ns"] = result["check_end_ns"] - started
        return result

    if (client_roi.width < 1 or client_roi.height < 1
            or client_roi.width * client_roi.height > MAX_PIXELS):
        return finished()
    try:
        before = backend.snapshot()
        if not before.visible:
            return finished(reason="target_not_visible")
        if not before.client.contains(client_roi):
            return finished(reason="outside_client")
        if (before.client.width, before.client.height) != (before.client_screen.width, before.client_screen.height):
            return finished(reason="nonphysical_coordinate_mapping")
        screen = before.screen(client_roi)
        result.update(client_roi=client_roi.values(), screen_roi=screen.values(),
                      client_screen=before.client_screen.values(), window_rect=before.window.values(),
                      dpi=before.dpi, region_sha256=before.region_sha256)
        if expected_screen is not None and screen != expected_screen:
            return finished(reason="screen_roi_mismatch")
        if not before.region_sha256:
            return finished(reason="region_unknown_or_absent")
        if not backend.region_covers(before, screen):
            return finished(reason="window_region_excludes_roi")
        for y in range(screen.top, screen.bottom):
            for x in range(screen.left, screen.right):
                result["points_checked"] += 1
                if not backend.point_is_target(x, y):
                    return finished(reason="non_target_hit", non_target_hit=True)
        if _checkpoint:
            _checkpoint()
        after = backend.snapshot()
        if before != after:
            return finished(reason="geometry_changed_during_check")
        return finished(status="checked", reason="geometry_verified_at_checks", geometry_verified_at_checks=True)
    except TargetError as exc:
        return finished(reason=exc.code)


class TargetError(RuntimeError):
    """Only a closed diagnostic code is exported, never a Win32 exception string."""
    def __init__(self, code):
        self.code = code
        super().__init__(code)


def sample_own_paint(backend: Backend, roi: Rect, render_own: Callable[[Rect], bytes],
                     *, expected_screen=None, _checkpoint=None) -> dict:
    """Hash WM_PRINTCLIENT output of our opaque fixture, never visible pixels.

    Geometry failure prevents rendering; changes during rendering discard its
    digest. This API must not be used to authorize a desktop capture.
    """
    checked = check_geometry(backend, roi, expected_screen=expected_screen)
    result = {"geometry": checked, "source": "owned_wm_printclient_dib",
              "usable": False, "sha256": None, "composition_provenance": "not_tested"}
    if not checked["geometry_verified_at_checks"]:
        return result
    pixels = render_own(roi)
    if len(pixels) != roi.width * roi.height * 4:
        raise ValueError("owned_paint_size_mismatch")
    if _checkpoint:
        _checkpoint()
    post = check_geometry(backend, roi, expected_screen=Rect(*checked["screen_roi"]))
    result["after_geometry"] = post
    # Detect changed region/window/DPI even if the requested ROI didn't move.
    keys = ("screen_roi", "client_screen", "window_rect", "dpi", "region_sha256")
    if not post["geometry_verified_at_checks"] or any(checked.get(k) != post.get(k) for k in keys):
        result["reason"] = "geometry_changed_during_owned_render"
        return result
    result.update(usable=True, sha256=hashlib.sha256(pixels).hexdigest())
    return result


def compare_owned(samples: list[dict]) -> dict:
    if len(samples) < 2 or any(s.get("source") != "owned_wm_printclient_dib"
                               or not s.get("usable") or not s.get("sha256") for s in samples):
        raise ValueError("complete_owned_samples_required")
    return {"samples": len(samples),
            "changes": sum(a["sha256"] != b["sha256"] for a, b in zip(samples, samples[1:])),
            "source": "owned_wm_printclient_dib", "composition_provenance": "not_tested"}
