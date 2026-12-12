"""Register exact reviewed capture files and observed test counts before building."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path

from config import VERSION, CAPTURE_CHECK, COUNTDOWN_CHECK, TASKBAR_CHECK

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("harbor37_batch_manifest", HERE.parent / "cumulative-batch/build.py")
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)
BASE_TREE = "e0a16c9fdc6a5a7fc75985d6d51f0273d8028419977a55015d210d82ef1597a0"
BASE_CAPTURE_TESTS = 57
QA_FILES = ["clipboard_private_desktop.py", "test_clipboard_private_desktop.py", "README.md"]


def station_gap(capabilities, attempt):
    diagnostic = json.loads(capabilities.read_bytes())
    BATCH.require(diagnostic["diagnostic_completed"]
                  and diagnostic["can_create_owned_noninteractive_station"] is False
                  and diagnostic["existing_station_or_job_modified"] is False
                  and diagnostic["clipboard_apis_called"] == 0,
                  "Observed private Station capability gap required")
    observed = diagnostic["station_attempts"]
    BATCH.require(observed and all(row["created"] is False and row["create_error"] == 5 for row in observed),
                  "Actual Station creation error 5 required")
    BATCH.require("CreateWindowStationW failed: 5" in attempt.read_text("utf8"),
                  "Original failed clipboard runner attempt required")
    return dict(id="clipboard-native", status="pending_execution_conditions",
        condition="An execution environment that can create an owned noninteractive Window Station is required "
                  "for native EDIT selection/image clipboard isolation; this host returned error 5 before clipboard access.",
        evidence=[dict(label="own-process Station capabilities: three creation modes returned error 5",
                       sha256=BATCH.sha(capabilities)),
                  dict(label="original independent-Station clipboard attempt", sha256=BATCH.sha(attempt))])


def register(base, candidate, editor_tests, panel_tests, qa_tests, receipt, destination, capabilities, attempt):
    before = BATCH.inventory(base)
    BATCH.require(len(before) == 885 and BATCH.tree_digest(before) == BASE_TREE, "Frozen preview36 source required")
    proof = json.loads(receipt.read_bytes())
    BATCH.require(proof["passed"] and proof["editor_all_targets"] == editor_tests
                  and proof["panel_all_targets"] == panel_tests and proof["python_qa_tests"] == qa_tests,
                  "Observed component test receipt required")
    names = set()
    for prefix in ("crates/capture-editor", "crates/capture-panel"):
        names.update(name for name in before if name.startswith(prefix + "/"))
        names.update(path.relative_to(candidate).as_posix() for path in (candidate / prefix).rglob("*") if path.is_file())
    names.update("tools/capture-editor36-qa/" + name for name in QA_FILES)
    overlay = []
    for name in sorted(names):
        path = candidate / name
        BATCH.require(path.is_file() and not path.is_symlink() and not getattr(path.lstat(), "st_file_attributes", 0) & 0x400,
                      "Feature file missing or linked: " + name)
        new = BATCH.sha(path)
        if before.get(name) != new:
            BATCH.require(proof["source_hashes"].get(name) == new, "Worker receipt/source mismatch: " + name)
            overlay.append(dict(path=name, before_sha256=before.get(name), after_sha256=new))
    BATCH.require(overlay and editor_tests > 0 and panel_tests > 0 and qa_tests > 0, "Nonempty verified feature required")
    captured = editor_tests + panel_tests
    stages = [
        dict(name="capture", program="cargo", args=["test", "-p", "harbor-capture-editor", "-p", "harbor-capture-panel",
             "--all-targets"], timeout_seconds=600, tests=dict(passed=captured, ignored=0, targets=7)),
        dict(name="workspace", program="cargo", args=["test", "--workspace", "--all-targets", "--no-fail-fast"],
             timeout_seconds=1200, tests=dict(passed=1072 - BASE_CAPTURE_TESTS + captured, ignored=5, targets=92)),
        dict(name="doctests", program="cargo", args=["test", "--workspace", "--doc"], timeout_seconds=300,
             tests=dict(passed=3, ignored=0, targets=54)),
        dict(name="build", program="cargo", args=["build", "-p", "harbor-dock-preview", "--bin", "HarborDock"],
             timeout_seconds=900),
        dict(name="build-fixture", program="cargo", args=["build", "-p", "harbor-capture-panel", "--bin", "capture-panel-self-check"],
             timeout_seconds=600),
        dict(name="version", program="product", args=["--version"], timeout_seconds=60, stdout=["$VERSION"]),
        dict(name="capture-check", program="product", args=["--capture-check"], timeout_seconds=90, stdout=[CAPTURE_CHECK]),
        dict(name="countdown-check", program="product", args=["--countdown-days-check"], timeout_seconds=60, stdout=[COUNTDOWN_CHECK]),
        dict(name="taskbar-check", program="product", args=["--taskbar-check"], timeout_seconds=60, stdout=[TASKBAR_CHECK]),
        dict(name="clipboard-python", program="python", args=["$SOURCE/tools/capture-editor36-qa/test_clipboard_private_desktop.py"],
             timeout_seconds=90, stderr_contains=["Ran " + str(qa_tests) + " tests", "OK"]),
        dict(name="clipboard-guard", program="fixture", args=["--clipboard-isolated"], timeout_seconds=60,
             exit_code=1, stderr_contains=["Window Station"]),
    ]
    plan = dict(schema=1, version=VERSION, base_version="0.6.0-preview.36", base_files=885,
        base_tree_sha256=BASE_TREE, allowed_prefixes=["crates/capture-editor/", "crates/capture-panel/", "tools/capture-editor36-qa/"],
        checked_feature_prefixes=["crates/capture-editor", "crates/capture-panel"], overlay=overlay, stages=stages,
        component_tests={"harbor-capture-editor": editor_tests, "harbor-capture-panel": panel_tests},
        worker_verification_sha256=hashlib.sha256(receipt.read_bytes()).hexdigest(),
        baseline_capture_all_targets=BASE_CAPTURE_TESTS,
        verification_scope="core_development", pending_qualifications=[station_gap(capabilities, attempt)],
        references=["01 Lume platform/windows/screenshot/screenshot_render.cpp:170-217,251-278",
                    "02 GlassBoard src/GlassBoard/BoardWindow.cs:1535-1558; no screenshot annotation editor"])
    BATCH.validate(plan)
    BATCH.check_inputs(base, candidate, plan)
    BATCH.json_new(destination, plan)
    print(json.dumps(dict(version=VERSION, overlay_files=len(overlay), capture_tests=captured,
                         workspace_tests=stages[1]["tests"]["passed"], workspace_targets=92), ensure_ascii=False), flush=True)
    return plan


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base", "candidate", "receipt", "new_manifest"):
        parser.add_argument(name, type=Path)
    for name in ("editor-tests", "panel-tests", "python-qa-tests"):
        parser.add_argument("--" + name, type=int, required=True)
    parser.add_argument("--station-capabilities", type=Path, required=True)
    parser.add_argument("--clipboard-attempt", type=Path, required=True)
    options = parser.parse_args()
    register(options.base.resolve(strict=True), options.candidate.resolve(strict=True), options.editor_tests,
             options.panel_tests, options.python_qa_tests, options.receipt.resolve(strict=True), options.new_manifest.resolve(),
             options.station_capabilities.resolve(strict=True), options.clipboard_attempt.resolve(strict=True))
