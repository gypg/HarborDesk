"""Offline frozen-source/raw-CSV audit. Does not launch any EXE or observer."""
from __future__ import annotations

import csv
import hashlib
import io
import json
import math
from pathlib import Path
import subprocess


COMMIT = "876345d1ad51e91e0d53dcca6eb12c2ecc3acede"
FROZEN_SHA = "07fa40edcd113f214abf629a59fd6ee797e5c3a273b6a902331c91e9a13bd40c"
R2_SHA = "c713c6c25cef2c0d3eb0638bf72de3076b08fde19e7d62d693a3603d9605903a"
DRIVER_SHA = "8e2deee018d20290989bde1fc1c110051f02c01d38ef896a4e1aee8289eb9a91"
OBSERVER_SHA = "992f54f8a584144cef010678c861d9c6d8d468e842e1b278a1102ede24b4641b"


def need(ok, code):
    if not ok:
        raise ValueError(code)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def csv_rows(data, columns):
    reader = csv.DictReader(io.StringIO(data.decode("utf-8-sig")))
    need(reader.fieldnames == columns, "csv_schema_mismatch")
    rows = list(reader)
    need(rows and len(rows) <= 200_000 and all(None not in r and all(value is not None for value in r.values())
                                            for r in rows), "invalid_csv_rows")
    return rows


def moving(raw, marks):
    """Retain the original discontinuity rule; never invent a cadence for <30."""
    frequency = marks["frequency"]
    start, end, idle = (marks[key] for key in ("start", "end", "idle"))
    need(type(frequency) is int and frequency > 0 and start < end <= idle, "invalid_phase_marks")
    rows = raw.decode("ascii").splitlines()
    need(rows[0] == f"READY {frequency}" and len(rows) <= 200_000, "observer_header_mismatch")
    previous, changed_at, gap = None, None, False
    count = changes = clean = coalesced = 0
    for line in rows[1:]:
        values = line.split(",")
        need(len(values) == 3, "invalid_observer_columns")
        stamp, accumulated, changed = map(int, values)
        need((previous is None or stamp > previous) and accumulated >= 0 and changed in (-1, 0, 1),
             "invalid_observer_sequence")
        previous = stamp
        if not start <= stamp < end:
            continue
        count += 1
        gap |= accumulated != 1
        if changed == 1:
            changes += 1
            if changed_at is not None:
                if gap:
                    coalesced += 1
                else:
                    clean += 1
            gap, changed_at = False, stamp
    return {"moving_dwm_frames": count, "moving_changes": changes, "clean_intervals": clean,
            "coalesced_intervals": coalesced, "original_minimum_clean_intervals": 30,
            "adequate_clean_sample": clean >= 30,
            "cadence_p95": "not_requalified", "composition_roi_provenance": "not_recorded"}


def source_evidence(data, needles):
    lines = data.decode("utf-8-sig").splitlines()
    result = {"sha256": sha(data), "line_count": len(lines), "sites": []}
    for needle in needles:
        hits = [i for i, text in enumerate(lines, 1) if needle in text]
        need(hits, "reviewed_source_site_missing")
        result["sites"].append({"needle": needle, "lines": hits})
    return result


def audit(frozen: Path, lume: Path, glass: Path, repo: Path):
    inputs = {}

    def read(label, path, limit=32_000_000):
        need(path.is_file() and path.stat().st_size <= limit, "audit_input_missing_or_oversized")
        data = path.read_bytes()
        inputs[label] = (path, sha(data))
        return data

    def obj(label, path):
        return json.loads(read(label, path))

    freeze = obj("frozen/freeze.json", frozen / "freeze.json")
    need(freeze.get("source_commit") == COMMIT and freeze.get("version") == "HarborDesk Dock 0.6.0-preview.26"
         and freeze.get("binary_sha256") == FROZEN_SHA, "wrong_frozen_identity")
    need(sha(read("frozen/HarborDock.exe", frozen / "HarborDock.exe", 200_000_000)) == FROZEN_SHA,
         "frozen_binary_hash_mismatch")
    source = frozen / "source"
    sites = {
        "crates/dock-preview/src/window/edge_host.rs": ["fn bounds", "fn parts", "v.rect(", "SetWindowRgn(h, region", "fn reshape"],
        "crates/dock-preview/src/chrome.rs": ["pub const EDGE_H", "pub fn strip", "oy: if edge", "pub fn pos", "pub fn rect"],
        "crates/dock-preview/src/window.rs": ["unsafe fn view", "View::strip", "edge_host::reshape(h)"],
        "crates/dock-preview/src/live/paint.rs": ["self.ctx.SetDpi", "self.ctx.SetTransform", "M32: v.oy"],
        "crates/dock-preview/src/live/mod.rs": ["self.swap.Present(0"],
        "crates/dock-core/src/surface.rs": ["pub const HEADROOM"],
        "tools/p7_visible/run.py": ["to_screen(h,", "area = [", "for dx in (0, area[2] - 1)", "marks = drive("],
        "tools/p7_visible/probe.cpp": ["static bool owned", "MapWindowPoints", "EnumWindows(visit", "D3D11_BOX box", "CopySubresourceRegion"],
        "tools/p7_visible/metrics.py": ["discontinuity |= accumulated != 1", "if len(clean) < 30"],
    }
    reviewed = {}
    for name, needles in sites.items():
        raw = read("frozen/source/" + name, source / name)
        # git show reads the pinned object, never current uncommitted product code.
        blob = subprocess.run(["git", "show", f"{COMMIT}:{name}"], cwd=repo, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, timeout=12, check=True).stdout
        need(raw == blob, "frozen_source_differs_from_pinned_commit")
        reviewed["frozen/source/" + name] = source_evidence(raw, needles)
    need(reviewed["frozen/source/tools/p7_visible/run.py"]["sha256"] == DRIVER_SHA, "wrong_driver_source")
    reference_sites = [
        ("01/tests/unit/launchpad_screen_capture.h", lume / "tests/unit/launchpad_screen_capture.h",
         ["bool Start(RECT area)", "OffsetRect(&rect", "CopyResource(staging", "LastPresentTime"]),
        ("01/platform/windows/dock/dock_window.cpp", lume / "platform/windows/dock/dock_window.cpp",
         ["RECT ScreenRect(", "bool Position()", "overlayOrigin", "const auto barRect = ScreenRect(body)", "iconSurface.Present"]),
        ("02/DockWindow.cs", glass / "DockWindow.cs",
         ["Items.Measure(", "Width = Math.Min(rect.Width", "CompositionTarget.Rendering +=", "n.BaseCenter =",
          "CompositionTarget.Rendering -=", "LocatePreviewSlot(", "TransformToDevice"]),
        ("02/GlassWindow.cs", glass / "GlassWindow.cs",
         ["AllowsTransparency = true", "Background = System.Windows.Media.Brushes.Transparent", "BackdropKeyOf(out",
          "Native.GetWindowRect(hwnd, out rect)", "protected Geometry BackdropClip()", "mat.Clip = BackdropClip()"]),
        ("02/GlassCapture.cs", glass / "GlassCapture.cs",
         ["private static Bitmap CaptureRegion(", "snapshotWinRect.Left == wr.Left", "private static Bitmap CropFromSnapshot(",
          "rect.Left - wr.Left"]),
    ]
    for label, path, needles in reference_sites:
        reviewed[label] = source_evidence(read(label, path), needles)
    live = frozen / "latency-slot-live-1"
    plan = obj("r2/plan.json", live / "plan.json")
    need(plan.get("exe_sha256") == R2_SHA and plan.get("driver_sha256") == DRIVER_SHA
         and plan.get("observer_sha256") == OBSERVER_SHA
         and plan.get("ordered") == [["control", 100], ["slot", 100], ["slot", 150], ["control", 150]],
         "wrong_r2_plan")
    slot = obj("r2/slot-build.json", frozen / "latency-slot-build-r2/slot-build.json")
    need(slot.get("product_source") == COMMIT and slot.get("frozen_sha256") == FROZEN_SHA
         and slot.get("exe_sha256") == R2_SHA, "wrong_r2_build_receipt")
    diagnostic_source = frozen / "latency-slot-build-r2/r2/source"
    for name in ("crates/dock-preview/src/window/edge_host.rs", "crates/dock-preview/src/chrome.rs",
                 "crates/dock-core/src/surface.rs"):
        raw = read("r2/source/" + name, diagnostic_source / name)
        need(sha(raw) == reviewed["frozen/source/" + name]["sha256"], "r2_geometry_differs_from_frozen")
    for name, expected in slot.get("files", {}).items():
        need(name.startswith("crates/dock-preview/") and ".." not in Path(name).parts,
             "invalid_r2_receipt_source_path")
        need(sha(read("r2/source/" + name, diagnostic_source / name)) == expected, "r2_source_receipt_mismatch")
    need(sha(read("r2/diagnostic.exe", frozen / "latency-slot-build-r2/HarborDock-latency-slot-experiment.exe", 200_000_000)) == R2_SHA,
         "r2_binary_hash_mismatch")
    observer = frozen / "matched-lume-26-v1/helpers/HarborPresentProbe.exe"
    need(sha(read("observer/HarborPresentProbe.exe", observer)) == OBSERVER_SHA, "observer_binary_hash_mismatch")
    rounds = []
    for index, (mode, percent) in enumerate(plan["ordered"], 1):
        label = f"{index}-{mode}-{percent}"
        folder = live / label
        marks = obj(f"r2/{label}/marks.json", folder / "1-rust/marks.json")
        row = moving(read(f"r2/{label}/composed.csv", folder / "1-rust/composed.csv"), marks)
        submits = csv_rows(read(f"r2/{label}/submit.csv", folder / "1-rust/submit.csv"),
                           ["phase", "end_us", "step_to_submit_us", "backend", "width_dip", "hot"])
        presents = csv_rows(read(f"r2/{label}/present.csv", folder / "1-rust/present.csv"),
                            ["epoch", "phase", "query_us", "present_hr", "last_submit", "stats_hr", "present",
                             "refresh", "sync_refresh", "sync_qpc", "omitted"])
        active = [r for r in submits if r["phase"] == "1"]
        success = [r for r in presents if r["phase"] == "1" and r["present_hr"] == "00000000"]
        need(active and success, "missing_motion_telemetry")
        widths = [float(r["width_dip"]) for r in active]
        need(all(math.isfinite(value) and value > 0 for value in widths), "invalid_width_telemetry")
        row.update(round=label, application_phase1_s_ok=len(success),
                   application_phase1_poses=len(active), hot_slots=sorted({int(r["hot"]) for r in active if int(r["hot"]) >= 0}),
                   width_dip_min=min(widths), width_dip_max=max(widths),
                   qpc_origins_correlated=False, attribution="unresolved")
        rounds.append(row)
    last = rounds[-1]
    need((last["moving_dwm_frames"], last["moving_changes"], last["clean_intervals"], last["application_phase1_s_ok"])
         == (227, 4, 3, 281), "reported_anomaly_does_not_match_raw_inputs")
    outcome = obj("r2/4-control-150/outcome.json", live / "4-control-150/outcome.json")
    need(outcome.get("measured") is False, "original_missing_measurement_changed")
    failure = read("r2/4-control-150/failure.log", live / "4-control-150/failure.log")
    need(b"not enough independently observed moving images (3 intervals)" in failure, "unexpected_original_failure")
    # Check inputs after analysis. No source/log/CSV is rewritten or normalized.
    for path, expected in inputs.values():
        need(sha(path.read_bytes()) == expected, "audit_input_changed_during_read")
    return {"schema": 1, "result": "offline_audit_complete", "source_commit": COMMIT,
            "frozen_exe_sha256": FROZEN_SHA, "r2_exe_sha256": R2_SHA,
            "reviewed_source": reviewed, "input_sha256": {name: value[1] for name, value in inputs.items()},
            "inputs_unchanged": True, "rounds": rounds, "r2_attribution": "unresolved",
            "original_round4_measured": False, "physical_screen_capture": False,
            "missing_per_frame_evidence": ["mapped_client_to_screen_roi", "explicit_window_region",
                                           "full_roi_point_ownership", "same_frame_content_marker"],
            "findings": [
                "01 fixed screen rectangle is output-relative; layered bar and icon windows use overlayOrigin plus scaled DIPs.",
                "02 measures WPF content, reserves transparent zoom margins, and re-evaluates BaseCenter while animating; native previews use device transforms, while backdrop capture keys use physical GetWindowRect plus DPI and invalidate on geometry changes.",
                "02 GlassWindow enables transparency and clips material/backdrop layers to Root.Margin-derived content; a window bounding rectangle alone does not describe all visible pixels.",
                ".26 cropped View::strip uses client size-derived DPI and oy; painting and region parts both apply that mapping.",
                "Driver pins a client-origin-derived screen ROI once, with four corner WindowFromPoint checks at startup only.",
                "Observer rechecks client bounding containment and upper windows, but neither target HRGN nor every point is checked per frame.",
                "Application S_OK, hot slots and width changes do not establish which composed pixels the fixed ROI sampled.",
                "The raw fourth round has inadequate clean changes and no contemporaneous ROI provenance; both proposed causes remain unresolved.",
            ]}
