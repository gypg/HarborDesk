"""Verify real Moments image/video rendering on a private Win32 desktop.

Run with the frozen Dock executable. The harness creates private profile data,
copies the checked-in synthetic media to a temporary directory, launches the
public ``--moments <paths...>`` command, samples pixels from the actual native
render region, then verifies that closing the widget releases every media file.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import ctypes as c
import hashlib
import json
import shutil
import sys
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from PIL import Image, ImageGrab

from field_weather_restart import caption, message
from native_widget_probe import SET_DESK, control, digest, run_dock
from p1_window_smoke import K, U, bind, release
from p2_actions_smoke import until
from widget_profile_isolation import direct, visible_pid

CLASS = "HarborDesk.Moments.v1"
CLI = "--moments"

# Public IDs from harbor_moments_widget::control_ids.
ADD_FILES, PREVIOUS, NEXT, PLAY_PAUSE, REMOVE, MEDIA_LIST, STATUS = range(5601, 5608)
WM_COMMAND = 0x0111
WM_CLOSE = 0x0010
BM_CLICK = 0x00F5
LB_SETCURSEL = 0x0186
LBN_SELCHANGE = 1

BASE = (900, 640)
PANEL = (256, 64, 632, 520)
RGB_RED = "red"
RGB_BLUE = "blue"
RGB_GREEN = "green"

FIXTURES = Path(__file__).resolve().parents[1] / "crates/moments-media/tests/fixtures"

_GET_WINDOW_RECT = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
_GET_CLIENT_RECT = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
_CLIENT_TO_SCREEN = bind(U, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))
_REDRAW = bind(U, "RedrawWindow", w.BOOL, w.HWND, c.c_void_p, w.HANDLE, w.UINT)
_POST_THREAD_MESSAGE = bind(U, "PostThreadMessageW", w.BOOL, w.DWORD, w.UINT, w.WPARAM, w.LPARAM)
_CREATE_FILE = bind(
    K,
    "CreateFileW",
    w.HANDLE,
    w.LPCWSTR,
    w.DWORD,
    w.DWORD,
    c.c_void_p,
    w.DWORD,
    w.DWORD,
    w.HANDLE,
)


def wait_for(predicate, label: str, timeout: float = 8.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = predicate()
        if result:
            return result
        time.sleep(0.04)
    raise AssertionError(f"Timed out waiting for {label}")


def press(hwnd, control_id: int) -> None:
    button = control(hwnd, control_id)
    message(button, BM_CLICK)


def select_row(hwnd, index: int) -> None:
    listbox = control(hwnd, MEDIA_LIST)
    selected = message(listbox, LB_SETCURSEL, index)
    assert selected == index, f"list selection returned {selected}, expected {index}"
    message(hwnd, WM_COMMAND, (LBN_SELCHANGE << 16) | MEDIA_LIST, listbox)


def grab_native_window(desktop, hwnd):
    """Capture the real window from its private desktop without switching input."""

    def grab():
        assert SET_DESK(desktop), c.WinError(c.get_last_error())
        assert _REDRAW(hwnd, None, None, 0x0181), c.WinError(c.get_last_error())
        return ImageGrab.grab(window=hwnd).convert("RGB")

    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        return pool.submit(grab).result(timeout=12)


def panel_pixel(image, hwnd, x_fraction: float, y_fraction: float) -> tuple[int, int, int]:
    """Read one pixel in the widget's actual aspect-fill media viewport."""
    window_rect = w.RECT()
    client_rect = w.RECT()
    origin = w.POINT(0, 0)
    assert _GET_WINDOW_RECT(hwnd, c.byref(window_rect))
    assert _GET_CLIENT_RECT(hwnd, c.byref(client_rect))
    assert _CLIENT_TO_SCREEN(hwnd, c.byref(origin))

    scale = min(client_rect.right / BASE[0], client_rect.bottom / BASE[1])
    left, top, width, height = PANEL
    screen_x = origin.x + round((left + width * x_fraction) * scale)
    screen_y = origin.y + round((top + height * y_fraction) * scale)
    window_width = window_rect.right - window_rect.left
    window_height = window_rect.bottom - window_rect.top
    ix = round((screen_x - window_rect.left) * image.width / window_width)
    iy = round((screen_y - window_rect.top) * image.height / window_height)
    assert 0 <= ix < image.width and 0 <= iy < image.height, (
        "media viewport sample falls outside the captured window"
    )
    return image.getpixel((ix, iy))


def color_name(rgb: tuple[int, int, int]) -> str | None:
    red, green, blue = rgb
    if red > 145 and red > green * 1.55 and red > blue * 1.45:
        return RGB_RED
    if blue > 140 and blue > red * 1.45 and blue > green * 1.35:
        return RGB_BLUE
    if green > 125 and green > red * 1.35 and green > blue * 1.20:
        return RGB_GREEN
    return None


def take_samples(desktop, hwnd, points, snapshot: Path | None = None):
    image = grab_native_window(desktop, hwnd)
    if snapshot is not None:
        snapshot.parent.mkdir(parents=True, exist_ok=True)
        with snapshot.open("xb") as output:
            image.save(output, format="PNG")
    return {
        label: list(panel_pixel(image, hwnd, x, y))
        for label, x, y in points
    }


def require_color(samples, label: str, expected: str) -> None:
    actual = color_name(tuple(samples[label]))
    assert actual == expected, f"{label} should render {expected}, got {samples[label]} ({actual})"


def sample_video(desktop, hwnd) -> tuple[int, int, int]:
    return panel_pixel(grab_native_window(desktop, hwnd), hwnd, 0.5, 0.5)


def wait_video_color(desktop, hwnd, expected: str, timeout: float = 4.0):
    end = time.monotonic() + timeout
    latest = None
    while time.monotonic() < end:
        latest = sample_video(desktop, hwnd)
        if color_name(latest) == expected:
            return latest
        time.sleep(0.06)
    raise AssertionError(f"Video did not render {expected}; last center pixel was {latest}")


def wait_video_cycle(desktop, hwnd, timeout: float = 5.0) -> list[str]:
    """Observe all three real AVI frames and a repeated color after wraparound."""
    expected_next = {RGB_RED: RGB_BLUE, RGB_BLUE: RGB_GREEN, RGB_GREEN: RGB_RED}
    order: list[str] = []
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        name = color_name(sample_video(desktop, hwnd))
        if name is not None and (not order or name != order[-1]):
            if order and name == expected_next[order[-1]]:
                order.append(name)
                if len(order) == 4 and order[3] == order[0]:
                    return order
            else:
                order = [name]
        time.sleep(0.055)
    raise AssertionError(f"AVI did not naturally cycle red/blue/green: {order}")


def create_crop_probe(path: Path) -> None:
    """Make a center-blue / red-edges image; aspect-fill must crop red edges."""
    image = Image.new("RGB", (160, 80))
    pixels = image.load()
    for y in range(80):
        for x in range(160):
            pixels[x, y] = (238, 22, 28) if x < 40 or x >= 120 else (20, 40, 232)
    image.save(path, format="PNG")


def copy_media_inputs(root: Path):
    media = root / "media"
    media.mkdir()
    result = {}
    for name in ("quadrants.png", "oriented.jpg", "color-bars.avi"):
        source = FIXTURES / name
        assert source.is_file(), f"Missing Moments media fixture: {name}"
        target = media / name
        shutil.copyfile(source, target)
        result[name] = {"path": target, "sha256": digest(source)}

    crop = media / "crop-probe.png"
    create_crop_probe(crop)
    broken = media / "unreadable.png"
    broken.write_bytes(b"not a decodable PNG\r\n")
    result["crop-probe.png"] = {"path": crop, "sha256": digest(crop)}
    result["unreadable.png"] = {"path": broken, "sha256": digest(broken)}
    return result


def assert_file_released(path: Path) -> None:
    invalid = c.c_void_p(-1).value
    handle = _CREATE_FILE(
        str(path),
        0x80000000,  # GENERIC_READ
        0,  # exclusive share mode: no decoder handle may remain open
        None,
        3,  # OPEN_EXISTING
        0x80,  # FILE_ATTRIBUTE_NORMAL
        None,
    )
    assert handle != invalid, f"media file remained locked after widget exit: {path.name}"
    assert release(handle), c.WinError(c.get_last_error())


def close_widget(process, hwnd) -> None:
    """Close the HWND, then end its otherwise idle native message loop."""
    message(hwnd, WM_CLOSE)
    assert _POST_THREAD_MESSAGE(process.tid, 0x0012, 0, 0), c.WinError(c.get_last_error())


def find_widget(desktop, pid: int):
    return visible_pid(desktop, pid, cls=CLASS)


def check_photo_window(exe: Path, desktop, root: Path, media, snapshots: Path | None):
    profile = root / "photo-profile"
    args = (CLI, str(media["quadrants.png"]["path"]),
            str(media["oriented.jpg"]["path"]), str(media["crop-probe.png"]["path"]),
            str(media["unreadable.png"]["path"]))
    proof = {}
    with direct(exe, desktop, profile, args=args, cls=CLASS) as process:
        hwnd = wait_for(lambda: find_widget(desktop, process.pid), "Moments window from --moments")
        assert control(hwnd, ADD_FILES) and control(hwnd, PREVIOUS) and control(hwnd, NEXT)
        assert control(hwnd, PLAY_PAUSE) and control(hwnd, REMOVE) and control(hwnd, STATUS)
        wait_for(
            lambda: "quadrants.png" in caption(control(hwnd, STATUS)),
            "initial PNG selection",
        )

        wait_for(
            lambda: (image := grab_native_window(desktop, hwnd))
            and color_name(panel_pixel(image, hwnd, 0.2, 0.5)) == RGB_RED,
            "initial red/blue PNG frame",
        )
        png = take_samples(
            desktop,
            hwnd,
            [("left", 0.2, 0.5), ("right", 0.8, 0.5)],
            snapshots / "01-red-blue-png.png" if snapshots else None,
        )
        require_color(png, "left", RGB_RED)
        require_color(png, "right", RGB_BLUE)
        proof["red_blue_png_pixels"] = png

        select_row(hwnd, 1)
        wait_for(
            lambda: "oriented.jpg" in caption(control(hwnd, STATUS))
            and (image := grab_native_window(desktop, hwnd))
            and color_name(panel_pixel(image, hwnd, 0.25, 0.2)) == RGB_RED
            and color_name(panel_pixel(image, hwnd, 0.25, 0.8)) == RGB_BLUE,
            "EXIF-oriented JPEG top red region",
        )
        jpeg = take_samples(
            desktop,
            hwnd,
            [("upright_top", 0.25, 0.2), ("upright_bottom", 0.25, 0.8)],
            snapshots / "02-exif-upright-jpeg.png" if snapshots else None,
        )
        require_color(jpeg, "upright_top", RGB_RED)
        require_color(jpeg, "upright_bottom", RGB_BLUE)
        proof["exif_jpeg_upright_pixels"] = jpeg

        select_row(hwnd, 2)
        wait_for(
            lambda: "crop-probe.png" in caption(control(hwnd, STATUS))
            and (image := grab_native_window(desktop, hwnd))
            and color_name(panel_pixel(image, hwnd, 0.2, 0.5)) == RGB_BLUE,
            "aspect-fill center crop",
        )
        crop = take_samples(
            desktop,
            hwnd,
            [("left_after_crop", 0.2, 0.5), ("right_after_crop", 0.8, 0.5)],
            snapshots / "03-center-crop.png" if snapshots else None,
        )
        require_color(crop, "left_after_crop", RGB_BLUE)
        require_color(crop, "right_after_crop", RGB_BLUE)
        proof["aspect_fill_cropped_red_edges"] = crop

        select_row(hwnd, 3)
        wait_for(
            lambda: "媒体打开失败" in caption(control(hwnd, STATUS)),
            "unreadable media error on status control",
        )
        proof["unreadable_item_reported"] = True
        press(hwnd, NEXT)
        wait_for(
            lambda: "quadrants.png" in caption(control(hwnd, STATUS))
            and (image := grab_native_window(desktop, hwnd))
            and color_name(panel_pixel(image, hwnd, 0.2, 0.5)) == RGB_RED,
            "switch from unreadable item to next readable photo",
        )
        proof["next_item_played_after_unreadable"] = True

        if snapshots:
            take_samples(desktop, hwnd, [("center", 0.5, 0.5)], snapshots / "04-after-error-skip.png")
        close_widget(process, hwnd)
    return proof


def check_video_window(exe: Path, desktop, root: Path, video: Path, snapshots: Path | None):
    profile = root / "video-profile"
    proof = {}
    with direct(exe, desktop, profile, args=(CLI, str(video)), cls=CLASS) as process:
        hwnd = wait_for(lambda: find_widget(desktop, process.pid), "Moments video-only window")
        wait_for(
            lambda: "color-bars.avi" in caption(control(hwnd, STATUS)),
            "initial AVI selection",
        )
        wait_for_video = wait_video_cycle(desktop, hwnd)
        proof["natural_frame_cycle"] = wait_for_video
        if snapshots:
            take_samples(desktop, hwnd, [("center", 0.5, 0.5)], snapshots / "05-video-playing.png")

        press(hwnd, PLAY_PAUSE)
        wait_for(lambda: caption(control(hwnd, PLAY_PAUSE)) == "播放", "video pause button state")
        time.sleep(0.25)  # let any frame already queued before pause settle
        paused = sample_video(desktop, hwnd)
        paused_name = color_name(paused)
        assert paused_name in {RGB_RED, RGB_BLUE, RGB_GREEN}, f"unexpected paused pixel: {paused}"
        paused_samples = []
        deadline = time.monotonic() + 1.25
        while time.monotonic() < deadline:
            pixel = sample_video(desktop, hwnd)
            paused_samples.append(pixel)
            assert pixel == paused, f"paused video changed from {paused} to {pixel}"
            time.sleep(0.08)
        proof["paused_center_pixel_held"] = {
            "color": paused_name,
            "rgb": list(paused),
            "samples": len(paused_samples),
        }
        if snapshots:
            take_samples(desktop, hwnd, [("center", 0.5, 0.5)], snapshots / "06-video-paused.png")

        press(hwnd, PLAY_PAUSE)
        wait_for(lambda: caption(control(hwnd, PLAY_PAUSE)) == "暂停", "video resume button state")
        proof["resumed_frame_cycle"] = wait_video_cycle(desktop, hwnd)
        if snapshots:
            take_samples(desktop, hwnd, [("center", 0.5, 0.5)], snapshots / "07-video-resumed.png")
        close_widget(process, hwnd)
    return proof


def check(exe: Path, snapshots: Path | None = None) -> dict:
    exe = exe.resolve(strict=True)
    if not __debug__:
        raise RuntimeError("Run without Python -O")
    if not FIXTURES.is_dir():
        raise FileNotFoundError("Moments synthetic media fixture directory is missing")

    with tempfile.TemporaryDirectory(prefix="HarborMomentsVisual-") as temporary:
        root = Path(temporary)
        media = copy_media_inputs(root)
        proof = {
            "schema": "harbordesk.moments.visual-smoke.v1",
            "exe_sha256": digest(exe),
            "fixture_sha256": {
                name: record["sha256"]
                for name, record in media.items()
                if name in {"quadrants.png", "oriented.jpg", "color-bars.avi"}
            },
            "snapshot_files": [],
        }
        if snapshots is not None:
            snapshots = snapshots.resolve()
            snapshots.mkdir(parents=True, exist_ok=True)

        def exercise(_dock, desktop):
            proof["photo_checks"] = check_photo_window(exe, desktop, root, media, snapshots)
            for name in ("quadrants.png", "oriented.jpg", "crop-probe.png", "unreadable.png"):
                assert_file_released(media[name]["path"])
            proof["photo_files_released_after_exit"] = True

            proof["video_checks"] = check_video_window(
                exe, desktop, root, media["color-bars.avi"]["path"], snapshots
            )
            assert_file_released(media["color-bars.avi"]["path"])
            proof["video_file_released_after_exit"] = True

            if snapshots is not None:
                proof["snapshot_files"] = sorted(path.name for path in snapshots.glob("*.png"))

        run_dock(exe, root / "dock-profile", exercise)
        return proof


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="frozen HarborDesk Dock executable")
    parser.add_argument(
        "--report",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "qa-night9" / "moments_visual_smoke.json",
        help="sanitized JSON report path (default: <workspace>/qa-night9/moments_visual_smoke.json)",
    )
    parser.add_argument("--screenshots", type=Path, help="optional new screenshots output directory")
    args = parser.parse_args()

    report = check(args.exe, args.screenshots)
    args.report.parent.mkdir(parents=True, exist_ok=True)
    with args.report.open("x", encoding="utf8", newline="\n") as output:
        json.dump(report, output, ensure_ascii=False, indent=2)
        output.write("\n")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    print(f"report: {args.report.resolve()}", file=sys.stderr)


if __name__ == "__main__":
    main()
