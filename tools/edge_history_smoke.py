"""Verify Edge history launch argv using an owned recorder on a private desktop.

The test compiles a disposable recorder named ``msedge.exe`` and launches only
that executable. It uses a temporary LOCALAPPDATA and never starts the user's
browser or reads browser data.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import tempfile
import uuid
from datetime import datetime, timezone
from pathlib import Path

from p1_window_smoke import Startup, close as close_desktop, create as create_desktop

ROOT = Path(__file__).resolve().parents[1]


def source_literal(path: Path) -> str:
    # Both Rust #[path] and a TOML basic string accept literal Unicode. JSON's
    # ASCII-mode \uXXXX escapes are NOT Rust escapes (Rust uses \u{XXXX}).
    return json.dumps(path.as_posix(), ensure_ascii=False)
SPEC_TEST_NAME = "edge::tests::history_spec_supports_default_and_preserves_bound_profile_argv"
LAUNCH_TEST_NAME = (
    "edge::tests::edge_history_smoke_launches_default_and_bound_profile_to_owned_recorder"
)
DESTINATION_TEST_NAME = (
    "tests::synthetic_recent_and_frequent_items_keep_names_targets_and_category"
)
AUMID_TEST_NAME = "tests::windows_test_aumid_read_only_probe_reports_observed_state"
PROFILE = "QA Edge Profile"
EXPECTED_DEFAULT = ["--new-window", "edge://history/"]
EXPECTED_BOUND = [
    f"--profile-directory={PROFILE}",
    "--new-window",
    "edge://history/",
]

RECORDER_SOURCE = r'''#![windows_subsystem = "windows"]
use std::{env, fs, path::PathBuf};

fn main() {
    let image = env::current_exe().expect("current_exe");
    let receipt = PathBuf::from(env::var_os("HARBOR_EDGE_HISTORY_QA_RECEIPT").expect("receipt"));
    let mut text = format!("image\t{}\n", image.display());
    for arg in env::args_os().skip(1) {
        text.push_str("argv\t");
        text.push_str(&arg.to_string_lossy());
        text.push('\n');
    }
    let temporary = receipt.with_extension("tmp");
    fs::write(&temporary, text).expect("write temporary argv receipt");
    fs::rename(&temporary, &receipt).expect("publish argv receipt");
}
'''


def run(target_dir: Path, report_path: Path) -> dict[str, object]:
    if os.name != "nt":
        raise RuntimeError("Edge history smoke requires Windows")
    target_dir = target_dir.resolve()
    report_path = report_path.resolve()
    if report_path.exists():
        raise FileExistsError(f"report already exists: {report_path}")
    if not report_path.parent.is_dir():
        raise FileNotFoundError(f"report directory does not exist: {report_path.parent}")

    with tempfile.TemporaryDirectory(prefix="HarborEdgeHistory-") as temporary:
        root = Path(temporary).resolve()
        local = root / "isolated-localappdata"
        local.mkdir()
        recorder_dir = root / "recorder"
        recorder_dir.mkdir()
        recorder_source = recorder_dir / "edge_history_recorder.rs"
        recorder_exe = recorder_dir / "msedge.exe"
        recorder_source.write_text(RECORDER_SOURCE, encoding="utf-8")
        subprocess.run(
            [
                "rustc",
                "--edition=2021",
                "--crate-name=edge_history_recorder",
                str(recorder_source),
                "-o",
                str(recorder_exe),
            ],
            check=True,
            timeout=120,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )

        harness = root / "edge-history-harness"
        (harness / "src").mkdir(parents=True)
        browser_pin_manifest = ROOT / "crates" / "browser-pin" / "Cargo.toml"
        harness_manifest = f'''[package]
name = "harbor-edge-history-smoke-harness"
version = "0.1.0"
edition = "2021"

[dependencies]
harbor-browser-pin = {{ path = {source_literal(browser_pin_manifest.parent)} }}
harbor-edge-destinations = {{ path = {source_literal(ROOT / "crates" / "edge-destinations")} }}
windows-sys = {{ version = "=0.52.0", features = ["Win32_System_Registry"] }}

[workspace]
'''
        (harness / "Cargo.toml").write_text(harness_manifest, encoding="utf-8")
        module_path = source_literal(ROOT / "crates" / "dock-preview" / "src" / "edge.rs")
        harness_source = f'''#![allow(dead_code)]
mod chrome {{
    pub fn wide(text: &str) -> Vec<u16> {{
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }}
}}

#[path = {module_path}]
mod edge;
'''
        (harness / "src" / "lib.rs").write_text(harness_source, encoding="utf-8")

        desktop_name = "HarborEdgeHistoryQA-" + uuid.uuid4().hex
        desktop = create_desktop(desktop_name, None, None, 0, 0x10000000, None)
        if not desktop:
            raise OSError("CreateDesktopW failed for the private QA desktop")
        processes = []
        outputs: dict[str, str] = {}
        try:
            env = {
                **os.environ,
                "LOCALAPPDATA": str(local),
                "HARBOR_EDGE_HISTORY_QA_ROOT": str(root),
                "HARBOR_EDGE_HISTORY_QA_LOCAL": str(local),
                "HARBOR_EDGE_HISTORY_QA_EXE": str(recorder_exe),
            }
            startup = subprocess.STARTUPINFO()
            startup.lpDesktop = desktop_name
            tests = (
                (
                    "destinations",
                    ROOT / "crates" / "edge-destinations" / "Cargo.toml",
                    ROOT,
                    True,
                    DESTINATION_TEST_NAME,
                ),
                (
                    "test_aumid",
                    ROOT / "crates" / "edge-destinations" / "Cargo.toml",
                    ROOT,
                    True,
                    AUMID_TEST_NAME,
                ),
                (
                    "edge_module",
                    harness / "Cargo.toml",
                    harness,
                    False,
                    "edge::tests::",
                ),
            )
            for label, manifest, cwd, exact, test_name in tests:
                command = [
                    "cargo",
                    "test",
                    *(["--locked"] if label != "edge_module" else []),
                    "--offline",
                    "--manifest-path",
                    str(manifest),
                    "--target-dir",
                    str(target_dir),
                    "--",
                    *(["--exact"] if exact else ["--include-ignored"]),
                    test_name,
                    "--nocapture",
                    "--test-threads=1",
                ]
                process = subprocess.Popen(
                    command,
                    cwd=cwd,
                    env=env,
                    startupinfo=startup,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    creationflags=subprocess.CREATE_NO_WINDOW,
                )
                processes.append(process)
                output, _ = process.communicate(timeout=900)
                outputs[label] = output
                if process.returncode != 0:
                    raise RuntimeError(
                        f"isolated Rust Edge-history {label} test failed "
                        f"(exit {process.returncode}):\n{output[-12000:]}"
                    )

            default_receipt = root / "default.argv"
            bound_receipt = root / "bound.argv"
            default_argv, default_image = _read_receipt(default_receipt)
            bound_argv, bound_image = _read_receipt(bound_receipt)
            expected_image = str(recorder_exe.resolve())
            if default_image.casefold() != expected_image.casefold():
                raise AssertionError(f"default launch image mismatch: {default_image}")
            if bound_image.casefold() != expected_image.casefold():
                raise AssertionError(f"bound launch image mismatch: {bound_image}")
            if default_argv != EXPECTED_DEFAULT:
                raise AssertionError(f"default argv mismatch: {default_argv!r}")
            if bound_argv != EXPECTED_BOUND:
                raise AssertionError(f"bound argv mismatch: {bound_argv!r}")

            report: dict[str, object] = {
                "status": "passed",
                "report_file": str(report_path),
                "edge_source": str(ROOT / "crates/dock-preview/src/edge.rs"),
                "edge_source_sha256": hashlib.sha256(
                    (ROOT / "crates/dock-preview/src/edge.rs").read_bytes()
                ).hexdigest(),
                "tests": {
                    "shell_list_separation": DESTINATION_TEST_NAME,
                    "test_aumid_read_only_probe": AUMID_TEST_NAME,
                    "edge_module_regression": (
                        "edge::tests::* including "
                        f"{SPEC_TEST_NAME} and {LAUNCH_TEST_NAME}"
                    ),
                },
                "desktop": desktop_name,
                "localappdata": str(local),
                "recorder_image": expected_image,
                "recorder_sha256": hashlib.sha256(recorder_exe.read_bytes()).hexdigest(),
                "launches": [
                    {"profile": "default", "image": default_image, "argv": default_argv},
                    {"profile": PROFILE, "image": bound_image, "argv": bound_argv},
                ],
                "destination_semantics": {
                    "windows_shell_lists": ["Recent", "Frequent"],
                    "edge_closed_tabs": "not exposed by IApplicationDocumentLists",
                    "fallback": "user-triggered edge://history/ in selected Edge profile",
                },
                "personal_edge_started": False,
                "browser_history_or_cookies_read": False,
                "rust_test_output": {name: value[-3000:] for name, value in outputs.items()},
            }
        finally:
            for process in processes:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=10)
            close_desktop(desktop)

    report_path.write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return report


def _read_receipt(path: Path) -> tuple[list[str], str]:
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines or not lines[0].startswith("image\t"):
        raise AssertionError(f"missing recorder image in receipt: {path}")
    image = lines[0].partition("\t")[2]
    argv = []
    for line in lines[1:]:
        key, separator, value = line.partition("\t")
        if not separator or key != "argv":
            raise AssertionError(f"malformed argv receipt {path}: {line!r}")
        argv.append(value)
    return argv, image


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="new JSON evidence file")
    parser.add_argument(
        "--target-dir",
        type=Path,
        default=ROOT / "target" / "edge-history-smoke",
        help="isolated Cargo target directory",
    )
    args = parser.parse_args()
    report = args.report or (
        Path(tempfile.gettempdir())
        / (
            f"HarborEdgeHistory-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}-"
            f"{uuid.uuid4().hex[:8]}.json"
        )
    )
    result = run(report_path=report, target_dir=args.target_dir)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
