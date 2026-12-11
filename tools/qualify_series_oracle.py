"""Export the real task-series store from supplied source and compare all four occurrence fields independently."""

import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path


def check(source, out, target):
    source = source.resolve(strict=True)
    out = out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    exported = out / "export.jsonl"
    compared = out / "comparison.jsonl"
    env = dict(
        os.environ,
        PYTHONUTF8="1",
        PYTHONOPTIMIZE="",
        CARGO_TARGET_DIR=str(target.resolve()),
    )
    with exported.open("xb") as stream, (out / "export.err").open("xb") as err:
        subprocess.run(
            [
                "cargo",
                "run",
                "--locked",
                "--offline",
                "-q",
                "-p",
                "harbor-task-series",
                "--example",
                "series_projection_dump",
                "--",
                str(out / "profiles"),
            ],
            cwd=source,
            env=env,
            check=True,
            stdout=stream,
            stderr=err,
            timeout=600,
        )
    oracle = source / "tools/series_recurrence_oracle.py"
    command = [sys.executable, "-B", "-X", "utf8", str(oracle)]
    result = subprocess.run(
        [
            *command,
            "--input",
            str(exported),
            "--output",
            str(compared),
            "--fail-on-mismatch",
        ],
        env=env,
        timeout=150,
    )
    sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    rows = 0
    matches = 0
    occurrences = 0
    freq = set()
    markers = set()
    states = set()
    with (
        compared.open("r", encoding="utf8") as comparisons,
        exported.open("r", encoding="utf8") as exports,
    ):
        for raw, ref in zip(exports, comparisons, strict=True):
            actual = json.loads(raw)
            want = json.loads(ref)
            assert actual["case"] == want["case"]
            rows += 1
            matches += want.get("match") is True
            if want.get("match") is True:
                assert want["oracle"] == actual["actual"]
            occurrences += len(actual["actual"])
            f = actual["rule"]["frequency"]
            freq.add(f["kind"] if isinstance(f, dict) else f)
            for r in actual["actual"]:
                assert set(r) == {"date", "occurrence_id", "is_anchor", "state"}
                states.add(r["state"])
                markers.add(r["is_anchor"])
    assert (
        rows >= 1000
        and occurrences >= 5000
        and len(freq) == 4
        and states == {"done", "pending"}
        and markers == {True, False}
    )
    audit = json.loads(subprocess.check_output([*command, "--source-audit"], env=env))
    proof = dict(
        passed=result.returncode == 0 and rows == matches,
        date_windows=rows,
        matched_windows=matches,
        occurrences=occurrences,
        fields_compared_per_row=4,
        fields_compared=4 * occurrences,
        export_sha256=sha(exported),
        oracle_sha256=sha(oracle),
        exporter_sha256=sha(
            source / "crates/task-series/examples/series_projection_dump.rs"
        ),
        case_frequencies=sorted(freq),
        upstream_comparison=audit,
    )
    (out / "summary.json").write_text(
        json.dumps(proof, indent=2, ensure_ascii=False) + "\n", encoding="utf8"
    )
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "out", "target"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    proof = check(a.source, a.out, a.target)
    print(
        json.dumps(
            {k: v for k, v in proof.items() if k != "upstream_comparison"}, indent=2
        )
    )
    raise SystemExit(0 if proof["passed"] else 1)
