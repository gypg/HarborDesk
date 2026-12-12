"""Run the sealed media cases against the future cumulative Dock, outside source."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

PASS = "PASS media47: cumulative Dock route, 45 owned loopback contracts and 5 native lifecycles; source and inputs preserved"


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, value):
    with path.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def main(exe):
    exe = exe.resolve(strict=True)
    source = Path(__file__).resolve().parents[2]
    stage = Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]).resolve(strict=True)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    require(not stage.is_relative_to(source) and not target.is_relative_to(source), "External QA/target required")
    probe = target / "debug/media47-probe.exe"
    carrier = source / "tools/media47-qa/contract_ui.py"
    inputs = {str(path): sha(path) for path in (exe, probe, carrier)}
    environment = dict(os.environ, HARBOR_MEDIA47_PRODUCT_EXE=str(exe))
    process = subprocess.Popen([sys.executable, "-B", "-X", "utf8", str(carrier), "cumulative47"],
        cwd=stage, env=environment, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)
    forced = False
    try:
        stdout, stderr = process.communicate(timeout=480)
    except subprocess.TimeoutExpired:
        forced = True
        process.kill()
        stdout, stderr = process.communicate(timeout=30)
    (stage / "media47.stdout.log").write_bytes(stdout)
    (stage / "media47.stderr.log").write_bytes(stderr)
    execution = dict(pid=process.pid, exit_code=process.returncode, natural_exit=not forced, forced_cleanup=forced)
    save(stage / "media47-process.json", execution)
    require(not forced and process.returncode == 0 and not stderr, "Cumulative media QA failed; logs retained")
    folder = stage / "media47"
    records = json.loads((folder / "results.json").read_bytes())
    native = [row for row in records if "natural" in row]
    require(len(records) == 50 and len(native) == 5 and all(row["passed"] is True for row in records)
            and all(row["natural"] is True and row["exit"] == 0 and row["desktop_closed"] is True for row in native),
            "Cumulative media did not complete all 45 loopback/5 native cases")
    qualification = json.loads((folder / "qualifications.json").read_bytes())
    require(qualification["owned_loopback"]["registered"] is True
            and qualification["owned_loopback"]["tests"] == qualification["owned_loopback"]["passed"] == 50,
            "Owned loopback user/results changed")
    require(all(sha(Path(name)) == digest for name, digest in inputs.items()), "Cumulative media input bytes changed")
    summary = json.loads(stdout.decode("utf8"))
    require(summary["total"] == summary["passed"] == 50
            and Path(summary["folder"]).resolve(strict=True) == folder, "Media stdout/receipt mismatch")
    save(stage / "media47-cumulative-native.json", dict(schema=1, passed=True,
        kind="actual_cumulative_dock_online_music", route="--music-online", input_sha256=inputs,
        execution=execution, owned_loopback_contracts=45, native_ui_lifecycles=5,
        results_sha256=sha(folder / "results.json"), qualifications=qualification,
        public_platform_qualification="pending", streaming="separate_media50_task"))
    print(PASS, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    main(parser.parse_args().exe)
