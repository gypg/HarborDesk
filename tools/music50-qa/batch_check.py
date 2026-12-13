"""Run the frozen original music checks against the current cumulative target."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import subprocess
import sys

MODES = ["mineradio", "classic", "cadenza", "partita", "fume", "tilt", "monet", "sonnet",
         "cappella", "diorama", "pendolo", "tempera", "nebbia", "hanabi", "machi"]
SCRIPTS = {
    "provider": ("music50_qa.py", 48),
    "cache": ("cache50_qa.py", 40),
    "media47": ("regression47.py", 50),
    "ui": ("ui50_qa.py", 13),
    "product-ui": ("ui50_product_qa.py", 13),
    "visual": ("visual50_qa.py", 15),
}


def require(condition, text):
    if not condition:
        raise ValueError(text)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--kind", choices=SCRIPTS, required=True)
    parser.add_argument("--product", type=Path)
    args = parser.parse_args()
    source = Path(__file__).resolve().parents[2]
    stage = Path(os.environ["HARBOR_BATCH_STAGE_DIRECTORY"]).resolve(strict=True)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    require(not stage.is_relative_to(source) and not target.is_relative_to(source), "External QA/target required")
    os.environ.update(HARBOR_MUSIC50_QA_ROOT=str(stage), HARBOR_MUSIC50_TARGET_DIR=str(target),
                      HARBOR_MUSIC50_BIN=str(target / "debug"), HARBOR_MEDIA47_TEST_ROOT=str(stage / "unit-data"),
                      PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1")
    if args.product is not None:
        product = args.product.resolve(strict=True)
        os.environ["HARBOR_MUSIC50_PRODUCT"] = str(product)
    else:
        product = None
    require(args.kind != "product-ui" or product is not None, "Current product required")
    binaries = ["harbor-music50.exe", "music50-stream-probe.exe", "music50-cache-probe.exe", "music50-session.exe", "music50-visual-probe.exe", "media47-probe.exe"]
    before = {name: sha(target / "debug" / name) for name in binaries}
    product_before = sha(product) if product else None
    script, expected = SCRIPTS[args.kind]
    label = "current-" + args.kind
    command = [sys.executable, "-B", "-X", "utf8", str(Path(__file__).with_name(script)), label]
    if args.kind == "visual":
        command += MODES
    print("Running exact current music script " + script, flush=True)
    with (stage / 'original.stdout.log').open('xb') as stdout, (stage / 'original.stderr.log').open('xb') as stderr:
        execution = subprocess.run(command, cwd=source, creationflags=subprocess.CREATE_NO_WINDOW, stdout=stdout, stderr=stderr)
    result_path = stage / "runs" / label / "results.json"
    results = json.loads(result_path.read_bytes()) if result_path.is_file() else []
    result = {"schema": 1, "passed": False, "kind": args.kind, "command": command,
              "exit_code": execution.returncode, "source": str(source), "target": str(target),
              "current_binaries": before, "product_sha256": product_before,
              "records": len(results), "expected_records": expected, "results": str(result_path),
              "original_logs": {name: sha(stage / name) for name in ("original.stdout.log", "original.stderr.log")}}
    with (stage / "music50-gate.json").open("x", encoding="utf8", newline="\n") as out:
        json.dump(result, out, ensure_ascii=False, indent=2)
        out.write("\n")
    require(execution.returncode == 0, "Current original music problem failed: " + args.kind)
    require(len(results) == expected and all(row["passed"] for row in results), "Current original music assertions incomplete")
    for row in results:
        native = row.get("isolation")
        if native:
            require(native["natural"] and native["job_active_processes"] == 0 and native["desktop_closed"], "Music child isolation/exit failed")
    if args.kind == "visual":
        require([row["mode"] for row in results] == MODES, "Exact fifteen visual modes required")
        require(all(row["folia_disposed_ack"] and row["audio_worker_joined"] and row["browser_job_natural_exit"] for row in results), "Current audio join/Folia ACK/Job failed")
    require(before == {name: sha(target / "debug" / name) for name in binaries}, "Current target binaries changed")
    require(product is None or sha(product) == product_before, "Current product changed")
    result["passed"] = True
    result["results_sha256"] = sha(result_path)
    with (stage / "music50-current-verified.json").open("x", encoding="utf8", newline="\n") as out:
        json.dump(result, out, ensure_ascii=False, indent=2)
        out.write("\n")
    print(f"PASS music50 {args.kind}: {expected} current-input checks; exact target binaries and closed private Desktop/Job", flush=True)


if __name__ == "__main__":
    main()
