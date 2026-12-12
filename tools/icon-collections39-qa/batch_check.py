"""Run the organizer's actual Rust file/native checks in the external batch stage."""
import argparse
import os
from pathlib import Path

from run import run


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    args = parser.parse_args()
    stage = Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]).resolve(strict=True)
    report = run(args.exe, stage / "owned-native-qa", 90)
    if not report["passed"]:
        raise RuntimeError("Organizer real native/file QA failed; inspect owned-native-qa/runner.json")
    print("PASS organizer39: 50 model/file/storage/crash/native checks; natural exit and owned fixture preserved")
